/// Trait for real-time PCM digital signal processing stages.
///
/// Implementations must avoid blocking or allocating on the audio thread.
pub trait DspProcessor: Send {
    /// Processes `interleaved_pcm` in place for the given stream format.
    fn process(&mut self, interleaved_pcm: &mut [f32], sample_rate_hz: u32, channels: u16);

    /// Resets any internal filter or delay-line state (for example on seek or track change).
    fn reset(&mut self);
}

/// Zero-cost pass-through [`DspProcessor`] that leaves PCM samples unmodified.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoOpDspProcessor {}

impl DspProcessor for NoOpDspProcessor {
    fn process(&mut self, _interleaved_pcm: &mut [f32], _sample_rate_hz: u32, _channels: u16) {}

    fn reset(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GainMockDsp {
        gain: f32,
        process_calls: usize,
        reset_calls: usize,
    }

    impl GainMockDsp {
        fn new(gain: f32) -> Self {
            Self {
                gain,
                process_calls: 0,
                reset_calls: 0,
            }
        }
    }

    impl DspProcessor for GainMockDsp {
        fn process(&mut self, interleaved_pcm: &mut [f32], _sample_rate_hz: u32, _channels: u16) {
            self.process_calls += 1;
            for sample in interleaved_pcm.iter_mut() {
                *sample *= self.gain;
            }
        }

        fn reset(&mut self) {
            self.reset_calls += 1;
        }
    }

    #[test]
    fn noop_dsp_leaves_pcm_unchanged() {
        let mut dsp = NoOpDspProcessor {};
        let original = [0.25_f32, -0.5, 0.75, -1.0];
        let mut buffer = original;

        dsp.process(&mut buffer, 48_000, 2);
        assert_eq!(buffer, original);

        dsp.reset();
        dsp.process(&mut buffer, 44_100, 1);
        assert_eq!(buffer, original);
    }

    #[test]
    fn mock_dsp_processes_and_resets() {
        let mut dsp = GainMockDsp::new(0.5);
        let mut buffer = [0.4_f32, -0.8, 1.0, -0.2];

        dsp.process(&mut buffer, 48_000, 2);
        assert_eq!(dsp.process_calls, 1);
        assert_eq!(buffer, [0.2_f32, -0.4, 0.5, -0.1]);

        dsp.reset();
        assert_eq!(dsp.reset_calls, 1);
    }
}
