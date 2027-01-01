#[cfg(target_os = "android")]
pub mod android_backend;
pub mod autoeq;
pub mod backend;
#[cfg(feature = "audio-decoder")]
pub mod decoder;
pub mod dsp;
pub mod engine;
pub mod resampler;
pub mod ring_buffer;
#[cfg(feature = "audio-decoder")]
pub mod stream_reader;

#[cfg(target_os = "android")]
pub use android_backend::AndroidAAudioBackend;
pub use autoeq::{builtin_eq_presets, parse_autoeq_text};
pub use backend::{AudioOutputBackend, AudioStreamConfig, SimulatedAudioOutput};
#[cfg(feature = "audio-decoder")]
pub use decoder::{convert_to_stereo_48k, AudioDecoder, SymphoniaAudioDecoder};
pub use dsp::{
    evaluate_response_db, soft_limit, DspProcessor, EqBand, EqFilterType, EqProfile,
    NoOpDspProcessor, ParametricEqDsp, ParametricEqHandle, EQ_MAX_FREQ_HZ, EQ_MAX_GAIN_DB,
    EQ_MAX_PREAMP_DB, EQ_MAX_Q, EQ_MIN_FREQ_HZ, EQ_MIN_GAIN_DB, EQ_MIN_PREAMP_DB, EQ_MIN_Q,
    LIMITER_THRESHOLD_DB, MAX_EQ_BANDS,
};
pub use engine::{
    AudioEngine, AudioFocusEvent, GAPLESS_PRELOAD_REMAINING_MS,
    GAPLESS_SHORT_TRACK_PROGRESS_PERCENT, GAPLESS_SHORT_TRACK_THRESHOLD_MS,
    STATE_EMIT_MIN_INTERVAL_MS,
};
pub use resampler::LinearResamplerState;
pub use ring_buffer::{
    create_default_ring_buffer, create_ring_buffer, RingConsumer, RingProducer,
    DEFAULT_BUFFER_DURATION_SECS, DEFAULT_CHANNELS, DEFAULT_RING_CAPACITY_SAMPLES,
    DEFAULT_SAMPLE_RATE_HZ, DUCKING_GAIN, FADE_DURATION_MS, FULL_GAIN, SILENCE_GAIN,
};
#[cfg(feature = "audio-decoder")]
pub use stream_reader::{RangeHttpStreamReader, DEFAULT_RANGE_CHUNK_BYTES};
