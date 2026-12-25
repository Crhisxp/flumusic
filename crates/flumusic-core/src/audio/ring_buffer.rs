use std::mem::size_of;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use crate::domain::PlaybackError;

/// Default audio output sample rate in Hertz.
pub const DEFAULT_SAMPLE_RATE_HZ: u32 = 48_000;

/// Default interleaved channel count (stereo).
pub const DEFAULT_CHANNELS: u16 = 2;

/// Default ring buffer duration in seconds.
pub const DEFAULT_BUFFER_DURATION_SECS: usize = 2;

/// Default ring buffer capacity in `f32` samples (2.0 s @ 48 kHz * 2 ch = 192,000 samples / 768,000 bytes).
pub const DEFAULT_RING_CAPACITY_SAMPLES: usize = 192_000;

/// Ducking gain (~ -14 dB).
pub const DUCKING_GAIN: f32 = 0.20;

/// Unity gain.
pub const FULL_GAIN: f32 = 1.0;

/// Mute / silence gain.
pub const SILENCE_GAIN: f32 = 0.0;

/// Linear gain ramp duration in milliseconds.
pub const FADE_DURATION_MS: u32 = 10;

struct RingShared {
    slots: Box<[AtomicU32]>,
    capacity: usize,
    sample_rate_hz: u32,
    write_pos: AtomicU64,
    read_pos: AtomicU64,
    discard_until: AtomicU64,
    generation: AtomicU64,
    underrun_count: AtomicU64,
    target_gain_bits: AtomicU32,
}

/// Lock-free single-producer handle for writing decoded PCM samples into the ring buffer.
pub struct RingProducer {
    shared: Arc<RingShared>,
}

/// Lock-free single-consumer handle for reading PCM samples in the audio output callback.
pub struct RingConsumer {
    shared: Arc<RingShared>,
    seen_generation: u64,
    current_gain: f32,
}

fn new_ring_pair(capacity_samples: usize, sample_rate_hz: u32) -> (RingProducer, RingConsumer) {
    let slots: Box<[AtomicU32]> = (0..capacity_samples)
        .map(|_| AtomicU32::new(0))
        .collect::<Vec<_>>()
        .into_boxed_slice();

    let shared = Arc::new(RingShared {
        slots,
        capacity: capacity_samples,
        sample_rate_hz,
        write_pos: AtomicU64::new(0),
        read_pos: AtomicU64::new(0),
        discard_until: AtomicU64::new(0),
        generation: AtomicU64::new(0),
        underrun_count: AtomicU64::new(0),
        target_gain_bits: AtomicU32::new(FULL_GAIN.to_bits()),
    });

    let producer = RingProducer {
        shared: Arc::clone(&shared),
    };
    let consumer = RingConsumer {
        shared,
        seen_generation: 0,
        current_gain: FULL_GAIN,
    };

    (producer, consumer)
}

/// Creates a lock-free SPSC PCM ring buffer with the given sample capacity and sample rate.
pub fn create_ring_buffer(
    capacity_samples: usize,
    sample_rate_hz: u32,
) -> Result<(RingProducer, RingConsumer), PlaybackError> {
    if capacity_samples == 0 || sample_rate_hz == 0 {
        return Err(PlaybackError::InternalInvariantViolation {
            detail: format!(
                "invalid ring buffer parameters: capacity_samples={capacity_samples}, sample_rate_hz={sample_rate_hz}"
            ),
            recoverable: false,
        });
    }

    Ok(new_ring_pair(capacity_samples, sample_rate_hz))
}

/// Creates a lock-free SPSC PCM ring buffer with the default capacity (192,000 samples @ 48 kHz).
pub fn create_default_ring_buffer() -> (RingProducer, RingConsumer) {
    new_ring_pair(DEFAULT_RING_CAPACITY_SAMPLES, DEFAULT_SAMPLE_RATE_HZ)
}

impl RingProducer {
    /// Pushes as many samples as fit into the ring buffer without blocking.
    ///
    /// Returns the number of samples written.
    pub fn push_samples(&mut self, samples: &[f32]) -> usize {
        let writable = self.available_write();
        let to_write = samples.len().min(writable);
        if to_write == 0 {
            return 0;
        }

        let wp = self.shared.write_pos.load(Ordering::Relaxed);
        let cap = self.shared.capacity as u64;

        for (offset, &sample) in samples.iter().take(to_write).enumerate() {
            let idx = ((wp + offset as u64) % cap) as usize;
            if let Some(slot) = self.shared.slots.get(idx) {
                slot.store(sample.to_bits(), Ordering::Relaxed);
            }
        }

        self.shared
            .write_pos
            .store(wp + to_write as u64, Ordering::Release);
        to_write
    }

    /// Discards all buffered pre-seek samples and advances the generation counter.
    ///
    /// Allows immediate writing of up to `capacity` post-seek samples without waiting for the consumer.
    pub fn flush_for_seek(&mut self) -> u64 {
        let wp = self.shared.write_pos.load(Ordering::Relaxed);
        self.shared.discard_until.store(wp, Ordering::Release);
        self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Sets the target output gain, clamped to `0.0..=1.0`.
    pub fn set_target_gain(&self, gain: f32) {
        let clamped = gain.clamp(SILENCE_GAIN, FULL_GAIN);
        self.shared
            .target_gain_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    /// Returns the current target output gain.
    pub fn target_gain(&self) -> f32 {
        f32::from_bits(self.shared.target_gain_bits.load(Ordering::Acquire))
    }

    /// Returns the current seek generation counter.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// Returns the cumulative number of callback underruns.
    pub fn underrun_count(&self) -> u64 {
        self.shared.underrun_count.load(Ordering::Relaxed)
    }

    /// Returns the number of unread samples currently available to the consumer.
    pub fn available_read(&self) -> usize {
        let wp = self.shared.write_pos.load(Ordering::Acquire);
        let rp = self.shared.read_pos.load(Ordering::Acquire);
        let discard = self.shared.discard_until.load(Ordering::Acquire);
        let effective_rp = rp.max(discard);
        (wp.saturating_sub(effective_rp) as usize).min(self.shared.capacity)
    }

    /// Returns the number of samples that can currently be written without overwriting unread data.
    pub fn available_write(&self) -> usize {
        let wp = self.shared.write_pos.load(Ordering::Relaxed);
        let rp = self.shared.read_pos.load(Ordering::Acquire);
        let discard = self.shared.discard_until.load(Ordering::Acquire);
        let effective_rp = rp.max(discard);
        let used = (wp.saturating_sub(effective_rp) as usize).min(self.shared.capacity);
        self.shared.capacity.saturating_sub(used)
    }

    /// Returns the total sample capacity of the ring buffer.
    pub fn capacity(&self) -> usize {
        self.shared.capacity
    }

    /// Returns the backing sample buffer memory footprint in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.shared.capacity * size_of::<f32>()
    }
}

impl RingConsumer {
    /// Clones the underlying shared ring handle for an Android AAudio real-time callback.
    ///
    /// SPSC safety: the caller must ensure only the AAudio callback invokes
    /// `read_into_callback` on the returned handle while the original `RingConsumer`
    /// is not concurrently reading.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn share_for_realtime_callback(&self) -> RingConsumer {
        RingConsumer {
            shared: Arc::clone(&self.shared),
            seen_generation: self.seen_generation,
            current_gain: self.current_gain,
        }
    }

    /// Reads interleaved PCM samples into `out` in a lock-free, allocation-free callback path.
    ///
    /// Applies a smooth 10 ms linear gain ramp per frame. If fewer than `out.len()` samples
    /// are available, the remainder of `out` is zero-filled and `underrun_count` is incremented.
    /// Returns the number of valid samples read from the ring buffer.
    pub fn read_into_callback(&mut self, out: &mut [f32], channels: u16) -> usize {
        if out.is_empty() {
            return 0;
        }

        let gen = self.shared.generation.load(Ordering::Acquire);
        let mut rp = self.shared.read_pos.load(Ordering::Relaxed);
        if gen != self.seen_generation {
            let discard = self.shared.discard_until.load(Ordering::Acquire);
            rp = rp.max(discard);
            self.shared.read_pos.store(rp, Ordering::Release);
            self.seen_generation = gen;
        }

        let wp = self.shared.write_pos.load(Ordering::Acquire);
        let available = (wp.saturating_sub(rp) as usize).min(self.shared.capacity);
        let to_read = out.len().min(available);

        let target_gain = f32::from_bits(self.shared.target_gain_bits.load(Ordering::Acquire))
            .clamp(SILENCE_GAIN, FULL_GAIN);
        let fade_frames =
            ((u64::from(self.shared.sample_rate_hz) * u64::from(FADE_DURATION_MS)) / 1000).max(1);
        let step = 1.0_f32 / (fade_frames as f32);
        let ch_count = usize::from(channels.max(1));
        let cap = self.shared.capacity as u64;

        for (i, out_sample) in out.iter_mut().take(to_read).enumerate() {
            if i % ch_count == 0 {
                let diff = target_gain - self.current_gain;
                if diff.abs() <= step {
                    self.current_gain = target_gain;
                } else if diff > 0.0 {
                    self.current_gain = (self.current_gain + step).min(target_gain);
                } else {
                    self.current_gain = (self.current_gain - step).max(target_gain);
                }
            }

            let idx = ((rp + i as u64) % cap) as usize;
            let raw = self
                .shared
                .slots
                .get(idx)
                .map_or(0.0_f32, |slot| f32::from_bits(slot.load(Ordering::Relaxed)));
            *out_sample = raw * self.current_gain;
        }

        if to_read > 0 {
            self.shared
                .read_pos
                .store(rp + to_read as u64, Ordering::Release);
        }

        if to_read < out.len() {
            if let Some(tail) = out.get_mut(to_read..) {
                for sample in tail.iter_mut() {
                    *sample = 0.0_f32;
                }
            }
            self.shared.underrun_count.fetch_add(1, Ordering::Relaxed);
        }

        to_read
    }

    /// Returns the consumer's current ramped gain value.
    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }

    /// Returns the current seek generation counter.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// Returns the cumulative number of callback underruns.
    pub fn underrun_count(&self) -> u64 {
        self.shared.underrun_count.load(Ordering::Relaxed)
    }

    /// Returns the number of unread samples currently available.
    pub fn available_read(&self) -> usize {
        let wp = self.shared.write_pos.load(Ordering::Acquire);
        let rp = self.shared.read_pos.load(Ordering::Acquire);
        let discard = self.shared.discard_until.load(Ordering::Acquire);
        let effective_rp = rp.max(discard);
        (wp.saturating_sub(effective_rp) as usize).min(self.shared.capacity)
    }

    /// Returns the total sample capacity of the ring buffer.
    pub fn capacity(&self) -> usize {
        self.shared.capacity
    }

    /// Immediately sets the consumer's current gain (clamped to `0.0..=1.0`) without ramping.
    pub fn set_current_gain_immediate(&mut self, gain: f32) {
        self.current_gain = gain.clamp(SILENCE_GAIN, FULL_GAIN);
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn default_ring_buffer_capacity_and_memory_bounds() {
        let (producer, consumer) = create_default_ring_buffer();
        assert_eq!(producer.capacity(), 192_000);
        assert_eq!(consumer.capacity(), 192_000);
        assert_eq!(producer.memory_bytes(), 768_000);
        assert_eq!(producer.available_read(), 0);
        assert_eq!(producer.available_write(), 192_000);
    }

    #[test]
    fn invalid_ring_buffer_parameters_return_error() {
        assert!(matches!(
            create_ring_buffer(0, 48_000),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));
        assert!(matches!(
            create_ring_buffer(1024, 0),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));
    }

    #[test]
    fn wrap_around_push_and_read_preserves_order() {
        let (mut producer, mut consumer) = create_ring_buffer(8, 48_000).unwrap();

        let first = [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(producer.push_samples(&first), 6);
        assert_eq!(producer.available_write(), 2);

        let mut out = [0.0_f32; 4];
        assert_eq!(consumer.read_into_callback(&mut out, 2), 4);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);

        // Now write 6 more samples, wrapping past capacity 8.
        let second = [7.0_f32, 8.0, 9.0, 10.0, 11.0, 12.0];
        assert_eq!(producer.push_samples(&second), 6);
        assert_eq!(producer.available_read(), 8);

        let mut full_out = [0.0_f32; 8];
        assert_eq!(consumer.read_into_callback(&mut full_out, 2), 8);
        assert_eq!(full_out, [5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0]);
        assert_eq!(consumer.underrun_count(), 0);
    }

    #[test]
    fn seek_flush_discards_pre_seek_samples_and_reads_post_seek_cleanly() {
        let (mut producer, mut consumer) = create_ring_buffer(16, 48_000).unwrap();

        let pre_seek = [1.0_f32; 12];
        assert_eq!(producer.push_samples(&pre_seek), 12);
        assert_eq!(producer.available_read(), 12);

        let gen = producer.flush_for_seek();
        assert_eq!(gen, 1);
        assert_eq!(producer.generation(), 1);
        assert_eq!(consumer.generation(), 1);
        assert_eq!(producer.available_read(), 0);
        assert_eq!(producer.available_write(), 16);

        // Immediately write full capacity of post-seek samples without waiting for consumer.
        let post_seek: Vec<f32> = (100..116).map(|v| v as f32).collect();
        assert_eq!(producer.push_samples(&post_seek), 16);

        let mut out = [0.0_f32; 16];
        assert_eq!(consumer.read_into_callback(&mut out, 2), 16);
        assert_eq!(out, post_seek.as_slice());
        assert_eq!(consumer.underrun_count(), 0);
    }

    #[test]
    fn underrun_fills_silence_and_increments_counter() {
        let (mut producer, mut consumer) = create_ring_buffer(16, 48_000).unwrap();
        assert_eq!(producer.push_samples(&[0.5_f32, -0.5]), 2);

        let mut out = [9.0_f32; 6];
        let read = consumer.read_into_callback(&mut out, 2);
        assert_eq!(read, 2);
        assert_eq!(out, [0.5, -0.5, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(consumer.underrun_count(), 1);
        assert_eq!(producer.underrun_count(), 1);
    }

    #[test]
    fn smooth_10ms_gain_ramp_for_ducking_and_fade_out() {
        // 48,000 Hz * 10 ms / 1000 = 480 frames = 960 stereo samples.
        let (mut producer, mut consumer) = create_ring_buffer(4096, 48_000).unwrap();
        let input = vec![1.0_f32; 960];
        assert_eq!(producer.push_samples(&input), 960);

        producer.set_target_gain(DUCKING_GAIN);
        let mut out = vec![0.0_f32; 960];
        assert_eq!(consumer.read_into_callback(&mut out, 2), 960);

        // First frame should step down by 1/480 from 1.0, and both channels in a frame match.
        let step = 1.0_f32 / 480.0_f32;
        assert!((out[0] - (1.0 - step)).abs() < 1e-5);
        assert_eq!(out[0], out[1]);

        // Verify monotonic non-increasing ramp without abrupt jumps.
        let (frames, _) = out.as_chunks::<2>();
        for pair in frames.windows(2) {
            let prev = pair[0][0];
            let next = pair[1][0];
            assert!(next <= prev);
            assert!((prev - next) <= step + 1e-6);
        }
        assert!((consumer.current_gain() - DUCKING_GAIN).abs() < 1e-5);

        // Now ramp down to silence (0.0).
        assert_eq!(producer.push_samples(&input), 960);
        producer.set_target_gain(SILENCE_GAIN);
        assert_eq!(consumer.read_into_callback(&mut out, 2), 960);
        assert!((consumer.current_gain() - SILENCE_GAIN).abs() < 1e-6);
        assert!((out[958]).abs() < 1e-6);
        assert!((out[959]).abs() < 1e-6);
    }

    #[test]
    fn multithreaded_spsc_stress_test() {
        let total_samples = 200_000usize;
        let (mut producer, mut consumer) = create_ring_buffer(4096, 48_000).unwrap();

        let producer_handle = thread::spawn(move || {
            let mut next = 0usize;
            while next < total_samples {
                let end = (next + 256).min(total_samples);
                let chunk: Vec<f32> = (next..end).map(|i| i as f32).collect();
                let pushed = producer.push_samples(&chunk);
                next += pushed;
                if pushed == 0 {
                    thread::yield_now();
                }
            }
        });

        let consumer_handle = thread::spawn(move || {
            let mut collected = Vec::with_capacity(total_samples);
            let mut buf = [0.0_f32; 128];
            while collected.len() < total_samples {
                let remaining = total_samples - collected.len();
                let slice_len = buf.len().min(remaining);
                let read = consumer.read_into_callback(&mut buf[..slice_len], 2);
                if read > 0 {
                    collected.extend_from_slice(&buf[..read]);
                } else {
                    thread::yield_now();
                }
            }
            collected
        });

        producer_handle.join().unwrap();
        let collected = consumer_handle.join().unwrap();
        assert_eq!(collected.len(), total_samples);
        for (i, &val) in collected.iter().enumerate() {
            assert_eq!(val, i as f32);
        }
    }
}
