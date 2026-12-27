use crate::domain::PlaybackError;

use super::ring_buffer::{RingConsumer, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE_HZ};

/// Configuration for an audio output stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioStreamConfig {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub frames_per_callback: usize,
}

impl Default for AudioStreamConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: DEFAULT_SAMPLE_RATE_HZ,
            channels: DEFAULT_CHANNELS,
            frames_per_callback: 480, // 10 ms @ 48 kHz
        }
    }
}

impl AudioStreamConfig {
    /// Returns the total number of interleaved samples per audio callback.
    pub fn callback_sample_count(&self) -> usize {
        self.frames_per_callback
            .saturating_mul(usize::from(self.channels))
    }
}

/// Platform-agnostic audio output device/stream abstraction.
pub trait AudioOutputBackend: Send {
    /// Opens and configures the audio output stream.
    fn open(&mut self, config: AudioStreamConfig) -> Result<(), PlaybackError>;

    /// Starts audio callback rendering.
    fn start(&mut self) -> Result<(), PlaybackError>;

    /// Pauses/stops audio callback rendering without closing the stream.
    fn stop(&mut self) -> Result<(), PlaybackError>;

    /// Returns whether the stream is currently open.
    fn is_open(&self) -> bool;

    /// Returns whether the stream is currently running.
    fn is_running(&self) -> bool;

    /// Returns the estimated output pipeline latency in milliseconds.
    fn output_latency_ms(&self) -> u32;

    /// Updates the reported output pipeline latency in milliseconds.
    fn set_output_latency_ms(&mut self, latency_ms: u32);

    /// Attaches the ring buffer consumer for backends that pull samples from an OS audio callback.
    fn attach_consumer(&mut self, _consumer: &RingConsumer) {}

    /// Resets accumulated rendered-sample counters and resampler state on track start or seek.
    fn reset_playback_counters(&mut self) {}

    /// Pulls a callback buffer from `consumer` and renders it to the output backend.
    fn render_callback(&mut self, consumer: &mut RingConsumer) -> Result<usize, PlaybackError>;

    /// Closes the audio output stream and releases resources.
    fn close(&mut self);
}

/// Deterministic in-memory audio output backend for Linux CI and unit tests.
#[derive(Debug, Default)]
pub struct SimulatedAudioOutput {
    config: AudioStreamConfig,
    open: bool,
    running: bool,
    latency_ms: u32,
    open_count: u64,
    callback_count: u64,
    callback_buf: Vec<f32>,
    captured_pcm: Vec<f32>,
    fail_on_open: bool,
    fail_on_start: bool,
    fail_on_render: bool,
}

impl SimulatedAudioOutput {
    /// Creates a new [`SimulatedAudioOutput`] in the closed state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures fault injection for [`AudioOutputBackend::open`].
    pub fn set_fail_on_open(&mut self, fail: bool) {
        self.fail_on_open = fail;
    }

    /// Configures fault injection for [`AudioOutputBackend::start`].
    pub fn set_fail_on_start(&mut self, fail: bool) {
        self.fail_on_start = fail;
    }

    /// Configures fault injection for [`AudioOutputBackend::render_callback`].
    pub fn set_fail_on_render(&mut self, fail: bool) {
        self.fail_on_render = fail;
    }

    /// Returns all PCM samples captured across callbacks.
    pub fn captured_pcm(&self) -> &[f32] {
        &self.captured_pcm
    }

    /// Clears the captured PCM buffer.
    pub fn clear_captured_pcm(&mut self) {
        self.captured_pcm.clear();
    }

    /// Returns how many times [`AudioOutputBackend::open`] succeeded.
    pub fn open_count(&self) -> u64 {
        self.open_count
    }

    /// Returns how many times [`AudioOutputBackend::render_callback`] succeeded.
    pub fn callback_count(&self) -> u64 {
        self.callback_count
    }

    /// Returns the active [`AudioStreamConfig`].
    pub fn config(&self) -> AudioStreamConfig {
        self.config
    }
}

impl AudioOutputBackend for SimulatedAudioOutput {
    fn open(&mut self, config: AudioStreamConfig) -> Result<(), PlaybackError> {
        if self.fail_on_open {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "simulated audio output open failure".to_string(),
                recoverable: true,
            });
        }

        self.config = config;
        self.open = true;
        self.open_count += 1;
        self.callback_buf
            .resize(config.callback_sample_count(), 0.0_f32);
        Ok(())
    }

    fn start(&mut self) -> Result<(), PlaybackError> {
        if self.fail_on_start {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "simulated audio output start failure".to_string(),
                recoverable: true,
            });
        }
        if !self.open {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "cannot start closed audio output".to_string(),
                recoverable: true,
            });
        }
        self.running = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), PlaybackError> {
        self.running = false;
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.open
    }

    fn is_running(&self) -> bool {
        self.running
    }

    fn output_latency_ms(&self) -> u32 {
        self.latency_ms
    }

    fn set_output_latency_ms(&mut self, latency_ms: u32) {
        self.latency_ms = latency_ms;
    }

    fn render_callback(&mut self, consumer: &mut RingConsumer) -> Result<usize, PlaybackError> {
        if self.fail_on_render {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "simulated audio output render failure".to_string(),
                recoverable: true,
            });
        }
        if !self.open || !self.running {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "audio output is not open and running".to_string(),
                recoverable: true,
            });
        }

        let read = consumer.read_into_callback(&mut self.callback_buf, self.config.channels);
        self.captured_pcm.extend_from_slice(&self.callback_buf);
        self.callback_count += 1;
        Ok(read)
    }

    fn close(&mut self) {
        self.running = false;
        self.open = false;
        self.callback_buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::ring_buffer::create_ring_buffer;

    #[test]
    fn simulated_backend_lifecycle_and_render_callback() {
        let mut backend = SimulatedAudioOutput::new();
        assert!(!backend.is_open());
        assert!(!backend.is_running());

        let config = AudioStreamConfig {
            sample_rate_hz: 48_000,
            channels: 2,
            frames_per_callback: 4,
        };
        assert_eq!(config.callback_sample_count(), 8);

        backend.open(config).unwrap();
        assert!(backend.is_open());
        assert_eq!(backend.open_count(), 1);
        assert_eq!(backend.config(), config);

        backend.set_output_latency_ms(24);
        assert_eq!(backend.output_latency_ms(), 24);

        backend.start().unwrap();
        assert!(backend.is_running());

        let (mut producer, mut consumer) = create_ring_buffer(64, 48_000).unwrap();
        let samples = [0.1_f32, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        assert_eq!(producer.push_samples(&samples), 8);

        let read = backend.render_callback(&mut consumer).unwrap();
        assert_eq!(read, 8);
        assert_eq!(backend.callback_count(), 1);
        assert_eq!(backend.captured_pcm(), &samples);

        backend.clear_captured_pcm();
        assert!(backend.captured_pcm().is_empty());
        backend.reset_playback_counters();

        backend.stop().unwrap();
        assert!(!backend.is_running());
        assert!(backend.is_open());

        backend.close();
        assert!(!backend.is_open());
        assert!(!backend.is_running());
    }

    #[test]
    fn simulated_backend_fault_injection_errors() {
        let (mut _producer, mut consumer) = create_ring_buffer(64, 48_000).unwrap();
        let mut backend = SimulatedAudioOutput::new();

        // Starting before open fails.
        assert!(matches!(
            backend.start(),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));

        // Fail on open.
        backend.set_fail_on_open(true);
        assert!(matches!(
            backend.open(AudioStreamConfig::default()),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));
        backend.set_fail_on_open(false);

        backend.open(AudioStreamConfig::default()).unwrap();

        // Fail on start.
        backend.set_fail_on_start(true);
        assert!(matches!(
            backend.start(),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));
        backend.set_fail_on_start(false);

        // Render before start fails.
        assert!(matches!(
            backend.render_callback(&mut consumer),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));

        backend.start().unwrap();
        backend.set_fail_on_render(true);
        assert!(matches!(
            backend.render_callback(&mut consumer),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));
    }
}
