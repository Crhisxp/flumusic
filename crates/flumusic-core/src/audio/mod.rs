pub mod backend;
pub mod dsp;
pub mod engine;
pub mod ring_buffer;

pub use backend::{AudioOutputBackend, AudioStreamConfig, SimulatedAudioOutput};
pub use dsp::{DspProcessor, NoOpDspProcessor};
pub use engine::{
    AudioEngine, AudioFocusEvent, GAPLESS_PRELOAD_REMAINING_MS,
    GAPLESS_SHORT_TRACK_PROGRESS_PERCENT, GAPLESS_SHORT_TRACK_THRESHOLD_MS,
    STATE_EMIT_MIN_INTERVAL_MS,
};
pub use ring_buffer::{
    create_default_ring_buffer, create_ring_buffer, RingConsumer, RingProducer,
    DEFAULT_BUFFER_DURATION_SECS, DEFAULT_CHANNELS, DEFAULT_RING_CAPACITY_SAMPLES,
    DEFAULT_SAMPLE_RATE_HZ, DUCKING_GAIN, FADE_DURATION_MS, FULL_GAIN, SILENCE_GAIN,
};
