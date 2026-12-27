use super::ring_buffer::RingConsumer;

/// Allocation-free linear audio resampler for real-time output callbacks.
///
/// Maintains fractional source `phase` (`0.0 <= phase < 1.0`) across callbacks
/// and pre-allocates single-frame scratch storage at construction time so
/// callbacks perform zero heap allocations and stay drift-free (`<= 1` frame).
pub struct LinearResamplerState {
    channels: usize,
    ratio: f64,
    phase: f64,
    primed: bool,
    prev_frame: Vec<f32>,
    curr_frame: Vec<f32>,
}

impl LinearResamplerState {
    /// Creates a new [`LinearResamplerState`] with pre-allocated single-frame buffers.
    pub fn new(channels: u16, src_sample_rate_hz: u32, dst_sample_rate_hz: u32) -> Self {
        let ch = usize::from(channels.max(1));
        let ratio = if src_sample_rate_hz > 0 && dst_sample_rate_hz > 0 {
            f64::from(src_sample_rate_hz) / f64::from(dst_sample_rate_hz)
        } else {
            1.0
        };
        Self {
            channels: ch,
            ratio,
            phase: 0.0,
            primed: false,
            prev_frame: vec![0.0_f32; ch],
            curr_frame: vec![0.0_f32; ch],
        }
    }

    /// Resets phase and frame history without reallocating buffers.
    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.primed = false;
        self.prev_frame.fill(0.0);
        self.curr_frame.fill(0.0);
    }

    /// Returns the current fractional phase (`0.0 <= phase < 1.0`).
    pub fn phase(&self) -> f64 {
        self.phase
    }

    /// Returns whether initial source frames have been primed.
    pub fn is_primed(&self) -> bool {
        self.primed
    }

    /// Resamples interleaved PCM from `consumer` into `out` with zero heap allocations.
    ///
    /// Returns the total number of source samples consumed from `consumer`.
    pub fn resample_from_consumer(
        &mut self,
        consumer: &mut RingConsumer,
        out: &mut [f32],
    ) -> usize {
        let ch = self.channels;
        let out_frames = out.len() / ch;
        if out_frames == 0 {
            out.fill(0.0);
            return 0;
        }

        let ch_u16 = u16::try_from(ch).unwrap_or(u16::MAX);
        let mut total_read = 0usize;

        for dst_frame in 0..out_frames {
            if !self.primed {
                if consumer.available_read() < ch {
                    total_read = total_read
                        .saturating_add(consumer.read_into_callback(&mut self.curr_frame, ch_u16));
                    if let Some(rest) = out.get_mut(dst_frame.saturating_mul(ch)..) {
                        rest.fill(0.0);
                    }
                    self.phase = 0.0;
                    self.primed = false;
                    return total_read;
                }
                total_read = total_read
                    .saturating_add(consumer.read_into_callback(&mut self.prev_frame, ch_u16));
                if consumer.available_read() >= ch {
                    total_read = total_read
                        .saturating_add(consumer.read_into_callback(&mut self.curr_frame, ch_u16));
                } else {
                    self.curr_frame.copy_from_slice(&self.prev_frame);
                }
                self.phase = 0.0;
                self.primed = true;
            } else {
                self.phase += self.ratio;
                while self.phase >= 1.0 {
                    if consumer.available_read() < ch {
                        total_read = total_read.saturating_add(
                            consumer.read_into_callback(&mut self.curr_frame, ch_u16),
                        );
                        if let Some(rest) = out.get_mut(dst_frame.saturating_mul(ch)..) {
                            rest.fill(0.0);
                        }
                        self.phase = 0.0;
                        self.primed = false;
                        return total_read;
                    }
                    std::mem::swap(&mut self.prev_frame, &mut self.curr_frame);
                    total_read = total_read
                        .saturating_add(consumer.read_into_callback(&mut self.curr_frame, ch_u16));
                    self.phase -= 1.0;
                }
            }

            let frac = self.phase as f32;
            let base = dst_frame.saturating_mul(ch);
            for c in 0..ch {
                let prev = self.prev_frame.get(c).copied().unwrap_or(0.0);
                let curr = self.curr_frame.get(c).copied().unwrap_or(prev);
                if let Some(dst_slot) = out.get_mut(base.saturating_add(c)) {
                    *dst_slot = prev + (curr - prev) * frac;
                }
            }
        }

        total_read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::ring_buffer::create_ring_buffer;

    #[test]
    fn downsampling_48k_to_44k1_has_zero_progressive_drift_over_minutes() {
        // 5 minutes @ 44.1 kHz = 13,230,000 output frames (30,000 callbacks of 441 frames).
        let frames_per_callback = 441usize;
        let callbacks = 30_000usize;
        let total_out_frames = frames_per_callback * callbacks;
        let ch = 2usize;

        let (mut producer, mut consumer) = create_ring_buffer(4096, 48_000).unwrap();
        let mut resampler = LinearResamplerState::new(2, 48_000, 44_100);
        let mut out_buf = vec![0.0_f32; frames_per_callback * ch];
        let mut src_chunk = vec![0.0_f32; 1024 * ch];

        let mut total_src_samples_pushed = 0usize;
        let mut total_src_samples_consumed = 0usize;
        let mut next_frame_val = 0usize;

        for _ in 0..callbacks {
            while producer.available_read() < 2048 {
                for frame in 0..1024 {
                    let v = (next_frame_val % 10_000) as f32 * 0.0001;
                    src_chunk[frame * 2] = v;
                    src_chunk[frame * 2 + 1] = -v;
                    next_frame_val += 1;
                }
                let pushed = producer.push_samples(&src_chunk);
                total_src_samples_pushed += pushed;
                if pushed < src_chunk.len() {
                    break;
                }
            }

            let read = resampler.resample_from_consumer(&mut consumer, &mut out_buf);
            total_src_samples_consumed += read;
            assert!(resampler.phase() >= 0.0 && resampler.phase() < 1.0);
        }

        assert!(total_src_samples_pushed >= total_src_samples_consumed);
        assert_eq!(consumer.underrun_count(), 0);

        let consumed_frames = total_src_samples_consumed / ch;
        let expected_frames = (total_out_frames as u64 * 48_000) / 44_100;
        let diff = (consumed_frames as i64 - expected_frames as i64).abs();
        assert!(
            diff <= 1,
            "expected ~{expected_frames} frames consumed for {total_out_frames} output frames, got {consumed_frames} (diff={diff})"
        );
    }

    #[test]
    fn upsampling_44k1_to_48k_linear_interpolation_and_reset() {
        let (mut producer, mut consumer) = create_ring_buffer(1024, 44_100).unwrap();
        let mut resampler = LinearResamplerState::new(2, 44_100, 48_000);
        assert!(!resampler.is_primed());

        // Linear ramp: frame k has value k as f32.
        let src: Vec<f32> = (0..100).flat_map(|k| [k as f32, -(k as f32)]).collect();
        producer.push_samples(&src);

        let mut out = vec![0.0_f32; 20 * 2];
        let read = resampler.resample_from_consumer(&mut consumer, &mut out);
        assert!(read > 0);
        assert!(resampler.is_primed());
        assert!(resampler.phase() >= 0.0 && resampler.phase() < 1.0);

        // Verify linear ramp interpolation accuracy.
        let ratio = 44_100.0_f64 / 48_000.0_f64;
        for frame in 0..20 {
            let expected = (frame as f64 * ratio) as f32;
            assert!(
                (out[frame * 2] - expected).abs() < 1e-4,
                "frame {frame}: got {}, expected {expected}",
                out[frame * 2]
            );
            assert!(
                (out[frame * 2 + 1] + expected).abs() < 1e-4,
                "frame {frame} right ch: got {}, expected {}",
                out[frame * 2 + 1],
                -expected
            );
        }

        resampler.reset();
        assert!(!resampler.is_primed());
        assert_eq!(resampler.phase(), 0.0);
    }

    #[test]
    fn resampler_handles_edge_cases_and_underruns_cleanly() {
        let (mut producer, mut consumer) = create_ring_buffer(64, 48_000).unwrap();
        let mut resampler = LinearResamplerState::new(2, 0, 0);

        // Too-small output slice (< 1 frame).
        let mut tiny = [1.0_f32; 1];
        assert_eq!(
            resampler.resample_from_consumer(&mut consumer, &mut tiny),
            0
        );
        assert_eq!(tiny, [0.0]);

        // Empty ring buffer triggers underrun once and zeroes output.
        let mut out = [1.0_f32; 8];
        assert_eq!(resampler.resample_from_consumer(&mut consumer, &mut out), 0);
        assert_eq!(out, [0.0; 8]);
        assert_eq!(consumer.underrun_count(), 1);
        assert!(!resampler.is_primed());

        // Single-frame prime followed by mid-callback underrun.
        producer.push_samples(&[0.5, -0.5]);
        let read = resampler.resample_from_consumer(&mut consumer, &mut out);
        assert_eq!(read, 2);
        assert_eq!(out[0], 0.5);
        assert_eq!(out[1], -0.5);
        assert_eq!(&out[2..], &[0.0; 6]);
        assert!(!resampler.is_primed());
        assert_eq!(resampler.phase(), 0.0);
    }
}
