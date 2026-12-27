use crate::domain::{
    AudioQueue, PlaybackError, PlaybackState, PlaybackStatus, StreamSource, Track, TrackId,
};
use crate::logging;

use super::backend::{AudioOutputBackend, AudioStreamConfig};
use super::dsp::DspProcessor;
use super::ring_buffer::{
    create_default_ring_buffer, create_ring_buffer, RingConsumer, RingProducer,
    DEFAULT_RING_CAPACITY_SAMPLES, DUCKING_GAIN, FULL_GAIN, SILENCE_GAIN,
};

/// Trigger gapless preload when remaining time is `<= 15 s` for tracks `>= 20 s`.
pub const GAPLESS_PRELOAD_REMAINING_MS: u64 = 15_000;

/// Threshold separating short tracks from standard tracks for gapless preload timing.
pub const GAPLESS_SHORT_TRACK_THRESHOLD_MS: u64 = 20_000;

/// Trigger gapless preload at `>= 70%` progress for short tracks (`< 20 s`).
pub const GAPLESS_SHORT_TRACK_PROGRESS_PERCENT: u64 = 70;

/// Minimum interval between continuous `PlaybackState` emissions (max 10 Hz).
pub const STATE_EMIT_MIN_INTERVAL_MS: u64 = 100;

/// Android audio focus lifecycle events handled by [`AudioEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFocusEvent {
    /// Permanent loss of audio focus: pause and do not auto-resume on later gain.
    Loss,
    /// Transient loss of audio focus: pause and auto-resume when focus is regained.
    LossTransient,
    /// Transient loss allowing ducking: reduce gain to [`DUCKING_GAIN`] (`-14 dB`).
    LossTransientCanDuck,
    /// Audio focus regained: restore unity gain and resume if paused transiently.
    Gain,
}

struct PreloadedTrack {
    _track_id: TrackId,
    source: StreamSource,
    pcm: Vec<f32>,
    write_offset: usize,
}

/// Core playback engine owning queue state, DSP hook, lock-free ring buffer, and output backend.
pub struct AudioEngine<B: AudioOutputBackend, D: DspProcessor> {
    queue: AudioQueue,
    state: PlaybackState,
    backend: B,
    dsp: D,
    producer: RingProducer,
    consumer: RingConsumer,
    config: AudioStreamConfig,
    resume_on_focus_gain: bool,
    preloaded: Option<PreloadedTrack>,
    samples_until_gapless_boundary: Option<u64>,
    rendered_frames: u64,
    last_emit_timestamp_ms: Option<u64>,
    last_emitted_status: PlaybackStatus,
    emitted_states: Vec<PlaybackState>,
}

impl<B: AudioOutputBackend, D: DspProcessor> AudioEngine<B, D> {
    /// Creates a new [`AudioEngine`] with the provided output config and default ring buffer capacity.
    pub fn new(backend: B, dsp: D, config: AudioStreamConfig) -> Result<Self, PlaybackError> {
        if config.sample_rate_hz == 0 || config.channels == 0 || config.frames_per_callback == 0 {
            return Err(PlaybackError::InternalInvariantViolation {
                detail: format!(
                    "invalid audio stream config: sample_rate_hz={}, channels={}, frames_per_callback={}",
                    config.sample_rate_hz, config.channels, config.frames_per_callback
                ),
                recoverable: false,
            });
        }

        let (producer, consumer) =
            create_ring_buffer(DEFAULT_RING_CAPACITY_SAMPLES, config.sample_rate_hz)?;

        Ok(Self::from_parts(backend, dsp, config, producer, consumer))
    }

    /// Creates a new [`AudioEngine`] with [`AudioStreamConfig::default()`] and default ring buffer.
    pub fn with_default_config(backend: B, dsp: D) -> Self {
        let (producer, consumer) = create_default_ring_buffer();
        Self::from_parts(
            backend,
            dsp,
            AudioStreamConfig::default(),
            producer,
            consumer,
        )
    }

    fn from_parts(
        backend: B,
        dsp: D,
        config: AudioStreamConfig,
        producer: RingProducer,
        consumer: RingConsumer,
    ) -> Self {
        let state = PlaybackState::default();
        let last_emitted_status = state.status;
        Self {
            queue: AudioQueue::new(),
            state,
            backend,
            dsp,
            producer,
            consumer,
            config,
            resume_on_focus_gain: false,
            preloaded: None,
            samples_until_gapless_boundary: None,
            rendered_frames: 0,
            last_emit_timestamp_ms: None,
            last_emitted_status,
            emitted_states: Vec::new(),
        }
    }

    /// Validates and loads a new [`AudioQueue`], syncing playback metadata and emitting on status change.
    pub fn load_queue(&mut self, queue: AudioQueue, now_ms: u64) -> Result<(), PlaybackError> {
        queue.validate_invariants()?;

        self.queue = queue;
        self.preloaded = None;
        self.samples_until_gapless_boundary = None;
        self.rendered_frames = 0;

        let current_track = self.queue.current_track().cloned();
        let next_status = if current_track.is_some() {
            PlaybackStatus::Loading
        } else {
            PlaybackStatus::Idle
        };

        self.state.status = next_status;
        self.state.duration_ms = current_track.as_ref().map_or(0, |t| t.duration_ms);
        self.state.current_track = current_track;
        self.state.queue_index = self.queue.current_index;
        self.state.repeat_mode = self.queue.repeat_mode;
        self.state.shuffle_enabled = self.queue.shuffle_enabled;
        self.state.position_ms = 0;
        self.state.buffered_ms = 0;
        self.state.last_error = None;

        self.emit_state(now_ms, false);
        Ok(())
    }

    /// Transitions playback to [`PlaybackStatus::Buffering`] while keeping `position_ms` unchanged
    /// and emitting immediately.
    pub fn set_buffering(&mut self, now_ms: u64) {
        self.state.status = PlaybackStatus::Buffering;
        self.emit_state(now_ms, true);
    }

    /// Starts playback of the current queue track using `source`.
    ///
    /// Opens the backend only when it is not already open and starts it only when not running.
    pub fn start_playback(
        &mut self,
        source: StreamSource,
        now_ms: u64,
    ) -> Result<(), PlaybackError> {
        self.start_playback_with_prebuffer(source, &mut [], 0, now_ms)
            .map(|_| ())
    }

    /// Flushes stale PCM, resets playback counters and DSP, pushes `prebuffer_pcm` before starting
    /// the backend if needed, and transitions immediately to [`PlaybackStatus::Playing`].
    ///
    /// Returns the number of samples pushed from `prebuffer_pcm`.
    pub fn start_playback_with_prebuffer(
        &mut self,
        source: StreamSource,
        prebuffer_pcm: &mut [f32],
        start_position_ms: u64,
        now_ms: u64,
    ) -> Result<usize, PlaybackError> {
        let current_track = self.queue.current_track().cloned().ok_or_else(|| {
            PlaybackError::InvalidQueueIndex {
                requested: self.queue.current_index.unwrap_or(0),
                queue_len: self.queue.len(),
                recoverable: true,
            }
        })?;

        self.backend.attach_consumer(&self.consumer);

        if !self.backend.is_open() {
            if let Err(err) = self.backend.open(self.config) {
                self.transition_to_error(err.clone(), now_ms);
                return Err(err);
            }
        }

        let _ = self.producer.flush_for_seek();
        self.backend.reset_playback_counters();
        self.dsp.reset();

        let target_gain = self.active_target_gain();
        self.producer.set_target_gain(target_gain);
        self.consumer.set_current_gain_immediate(target_gain);

        let writable = self.producer.available_write();
        let to_push = prebuffer_pcm.len().min(writable);
        let pushed = match prebuffer_pcm.get_mut(..to_push) {
            Some(slice) if !slice.is_empty() => {
                self.dsp
                    .process(slice, self.config.sample_rate_hz, self.config.channels);
                self.producer.push_samples(slice)
            }
            _ => 0,
        };

        if !self.backend.is_running() {
            if let Err(err) = self.backend.start() {
                self.transition_to_error(err.clone(), now_ms);
                return Err(err);
            }
        }

        self.preloaded = None;
        self.samples_until_gapless_boundary = None;
        self.rendered_frames = self.ms_to_frames(start_position_ms);

        self.state.status = PlaybackStatus::Playing;
        self.state.duration_ms = current_track.duration_ms;
        self.state.current_track = Some(current_track);
        self.state.queue_index = self.queue.current_index;
        self.state.position_ms = start_position_ms;
        self.state.buffered_ms = self.samples_to_ms(self.producer.available_read() as u64);
        self.state.active_codec = Some(source.codec);
        self.state.active_quality = Some(source.quality);
        self.state.output_latency_ms = self.backend.output_latency_ms();
        self.state.last_error = None;

        self.emit_state(now_ms, true);
        Ok(pushed)
    }

    /// Runs DSP processing on decoded interleaved PCM and pushes it into the ring buffer.
    pub fn push_decoded_pcm(&mut self, interleaved_pcm: &mut [f32]) -> usize {
        self.dsp.process(
            interleaved_pcm,
            self.config.sample_rate_hz,
            self.config.channels,
        );
        let pushed = self.producer.push_samples(interleaved_pcm);
        self.state.buffered_ms = self.samples_to_ms(self.producer.available_read() as u64);
        pushed
    }

    /// Returns the next track if gapless preload should be triggered at the current position.
    pub fn should_trigger_gapless_preload(&self) -> Option<&Track> {
        if self.state.status != PlaybackStatus::Playing
            || self.preloaded.is_some()
            || self.samples_until_gapless_boundary.is_some()
        {
            return None;
        }

        let duration_ms = self.state.duration_ms;
        if duration_ms == 0 {
            return None;
        }

        let position_ms = self.state.position_ms;
        let should_preload = if duration_ms < GAPLESS_SHORT_TRACK_THRESHOLD_MS {
            u128::from(position_ms).saturating_mul(100)
                >= u128::from(duration_ms)
                    .saturating_mul(u128::from(GAPLESS_SHORT_TRACK_PROGRESS_PERCENT))
        } else {
            duration_ms.saturating_sub(position_ms) <= GAPLESS_PRELOAD_REMAINING_MS
        };

        if should_preload {
            self.queue.peek_next()
        } else {
            None
        }
    }

    /// Stages the next track's PCM for gapless concatenation into the same ring buffer stream.
    pub fn stage_gapless_next(
        &mut self,
        source: StreamSource,
        mut pcm: Vec<f32>,
    ) -> Result<(), PlaybackError> {
        let next_track =
            self.queue
                .peek_next()
                .ok_or_else(|| PlaybackError::InternalInvariantViolation {
                    detail: "cannot stage gapless next track when queue has no next item"
                        .to_string(),
                    recoverable: true,
                })?;

        if next_track.id != source.track_id {
            return Err(PlaybackError::InternalInvariantViolation {
                detail: format!(
                    "gapless stream track_id {:?} does not match next queued track {:?}",
                    source.track_id, next_track.id
                ),
                recoverable: true,
            });
        }

        self.dsp
            .process(&mut pcm, self.config.sample_rate_hz, self.config.channels);

        let samples_before_boundary = self.producer.available_read() as u64;
        self.samples_until_gapless_boundary = Some(samples_before_boundary);

        let pushed = self.producer.push_samples(&pcm);
        self.preloaded = Some(PreloadedTrack {
            _track_id: source.track_id.clone(),
            source,
            pcm,
            write_offset: pushed,
        });
        self.state.buffered_ms = self.samples_to_ms(self.producer.available_read() as u64);

        Ok(())
    }

    /// Tops up any remaining staged gapless PCM, executes one backend render callback,
    /// tracks exact gapless boundaries, and emits [`PlaybackState`] with 10 Hz throttling.
    pub fn pump_output(&mut self, now_ms: u64) -> Result<usize, PlaybackError> {
        self.top_up_preloaded();

        let samples_read = match self.backend.render_callback(&mut self.consumer) {
            Ok(read) => read,
            Err(err) => {
                self.transition_to_error(err.clone(), now_ms);
                return Err(err);
            }
        };

        self.top_up_preloaded();
        self.state.buffered_ms = self.samples_to_ms(self.producer.available_read() as u64);

        let read_u64 = samples_read as u64;
        let channels = u64::from(self.config.channels.max(1));

        if let Some(remaining_before_boundary) = self.samples_until_gapless_boundary {
            if read_u64 >= remaining_before_boundary {
                let overshoot_samples = read_u64.saturating_sub(remaining_before_boundary);
                let overshoot_frames = overshoot_samples / channels;
                self.samples_until_gapless_boundary = None;

                let next_meta = self
                    .preloaded
                    .as_ref()
                    .map(|p| (p.source.codec, p.source.quality));
                let drained = self
                    .preloaded
                    .as_ref()
                    .is_some_and(|p| p.write_offset >= p.pcm.len());
                if drained {
                    self.preloaded = None;
                }

                if let Some(next_track) = self.queue.next().cloned() {
                    self.state.duration_ms = next_track.duration_ms;
                    self.state.current_track = Some(next_track);
                    self.state.queue_index = self.queue.current_index;
                }
                if let Some((codec, quality)) = next_meta {
                    self.state.active_codec = Some(codec);
                    self.state.active_quality = Some(quality);
                }

                self.rendered_frames = overshoot_frames;
                self.state.position_ms = self.frames_to_ms(overshoot_frames);
                self.emit_state(now_ms, true);
                return Ok(samples_read);
            }

            self.samples_until_gapless_boundary =
                Some(remaining_before_boundary.saturating_sub(read_u64));
        }

        let frames_read = read_u64 / channels;
        self.rendered_frames = self.rendered_frames.saturating_add(frames_read);
        self.state.position_ms = self.frames_to_ms(self.rendered_frames);

        if self.samples_until_gapless_boundary.is_none()
            && self
                .preloaded
                .as_ref()
                .is_some_and(|p| p.write_offset >= p.pcm.len())
        {
            self.preloaded = None;
        }

        if self.state.status == PlaybackStatus::Playing
            && self.state.duration_ms > 0
            && self.state.position_ms >= self.state.duration_ms
            && self.preloaded.is_none()
            && self.producer.available_read() == 0
        {
            self.state.status = PlaybackStatus::Ended;
            self.emit_state(now_ms, true);
            return Ok(samples_read);
        }

        self.emit_state(now_ms, false);
        Ok(samples_read)
    }

    /// Requests a smooth 10 ms fade-out and transitions playback to [`PlaybackStatus::Paused`].
    pub fn pause(&mut self, now_ms: u64) -> Result<(), PlaybackError> {
        self.producer.set_target_gain(SILENCE_GAIN);
        self.state.status = PlaybackStatus::Paused;
        self.emit_state(now_ms, true);
        Ok(())
    }

    /// Restores the appropriate target gain, ensures the backend is running, and resumes playback.
    pub fn resume(&mut self, now_ms: u64) -> Result<(), PlaybackError> {
        self.backend.attach_consumer(&self.consumer);

        if !self.backend.is_open() {
            if let Err(err) = self.backend.open(self.config) {
                self.transition_to_error(err.clone(), now_ms);
                return Err(err);
            }
        }
        if !self.backend.is_running() {
            if let Err(err) = self.backend.start() {
                self.transition_to_error(err.clone(), now_ms);
                return Err(err);
            }
        }

        self.producer.set_target_gain(self.active_target_gain());
        self.state.status = PlaybackStatus::Playing;
        self.emit_state(now_ms, true);
        Ok(())
    }

    /// Seeks to `position_ms` (clamped to track duration), flushing stale PCM and resetting DSP.
    ///
    /// Returns the new ring buffer generation counter.
    pub fn seek(&mut self, position_ms: u64, now_ms: u64) -> Result<u64, PlaybackError> {
        let clamped = position_ms.min(self.state.duration_ms);
        let gen = self.producer.flush_for_seek();
        self.backend.reset_playback_counters();
        self.dsp.reset();
        self.preloaded = None;
        self.samples_until_gapless_boundary = None;
        self.rendered_frames = self.ms_to_frames(clamped);
        self.state.position_ms = clamped;
        self.state.buffered_ms = 0;

        self.emit_state(now_ms, false);
        Ok(gen)
    }

    /// Handles Android audio focus events according to the ducking and pause/resume policy.
    pub fn handle_audio_focus(
        &mut self,
        event: AudioFocusEvent,
        now_ms: u64,
    ) -> Result<(), PlaybackError> {
        match event {
            AudioFocusEvent::Loss => {
                self.resume_on_focus_gain = false;
                self.state.audio_focus_ducked = false;
                self.producer.set_target_gain(SILENCE_GAIN);
                if matches!(
                    self.state.status,
                    PlaybackStatus::Playing | PlaybackStatus::Buffering | PlaybackStatus::Loading
                ) {
                    self.state.status = PlaybackStatus::Paused;
                }
                self.emit_state(now_ms, true);
            }
            AudioFocusEvent::LossTransient => {
                if self.state.status == PlaybackStatus::Playing {
                    self.resume_on_focus_gain = true;
                }
                self.producer.set_target_gain(SILENCE_GAIN);
                self.state.status = PlaybackStatus::Paused;
                self.emit_state(now_ms, true);
            }
            AudioFocusEvent::LossTransientCanDuck => {
                self.state.audio_focus_ducked = true;
                self.producer.set_target_gain(DUCKING_GAIN);
                self.emit_state(now_ms, true);
            }
            AudioFocusEvent::Gain => {
                self.state.audio_focus_ducked = false;
                self.producer.set_target_gain(FULL_GAIN);
                if self.resume_on_focus_gain {
                    self.resume_on_focus_gain = false;
                    self.resume(now_ms)?;
                } else {
                    self.emit_state(now_ms, true);
                }
            }
        }
        Ok(())
    }

    /// Handles `AUDIO_BECOMING_NOISY` (e.g. headset unplugged): fades out and pauses without auto-resume.
    pub fn handle_becoming_noisy(&mut self, now_ms: u64) -> Result<(), PlaybackError> {
        self.resume_on_focus_gain = false;
        self.producer.set_target_gain(SILENCE_GAIN);
        self.state.status = PlaybackStatus::Paused;
        self.emit_state(now_ms, true);
        Ok(())
    }

    /// Updates the reported output pipeline latency and emits an updated state immediately.
    pub fn update_output_latency(&mut self, latency_ms: u32, now_ms: u64) {
        self.backend.set_output_latency_ms(latency_ms);
        self.state.output_latency_ms = latency_ms;
        self.emit_state(now_ms, true);
    }

    /// Records a playback error, transitions to [`PlaybackStatus::Error`], and emits immediately.
    pub fn report_error(&mut self, error: PlaybackError, now_ms: u64) {
        self.transition_to_error(error, now_ms);
    }

    /// Returns a reference to the current [`PlaybackState`].
    pub fn state(&self) -> &PlaybackState {
        &self.state
    }

    /// Returns a reference to the active [`AudioQueue`].
    pub fn queue(&self) -> &AudioQueue {
        &self.queue
    }

    /// Returns a reference to the output backend.
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// Returns a mutable reference to the output backend.
    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Returns a reference to the DSP processor.
    pub fn dsp(&self) -> &D {
        &self.dsp
    }

    /// Returns a mutable reference to the DSP processor.
    pub fn dsp_mut(&mut self) -> &mut D {
        &mut self.dsp
    }

    /// Returns the cumulative number of audio callback underruns.
    pub fn underrun_count(&self) -> u64 {
        self.producer.underrun_count()
    }

    /// Returns the current ring buffer seek generation counter.
    pub fn ring_generation(&self) -> u64 {
        self.producer.generation()
    }

    /// Drains and returns all [`PlaybackState`] snapshots emitted since the last call.
    pub fn take_emitted_states(&mut self) -> Vec<PlaybackState> {
        std::mem::take(&mut self.emitted_states)
    }

    fn active_target_gain(&self) -> f32 {
        if self.state.audio_focus_ducked {
            DUCKING_GAIN
        } else {
            FULL_GAIN
        }
    }

    fn top_up_preloaded(&mut self) {
        let Some(preloaded) = self.preloaded.as_mut() else {
            return;
        };

        if let Some(remaining) = preloaded.pcm.get(preloaded.write_offset..) {
            if !remaining.is_empty() {
                let pushed = self.producer.push_samples(remaining);
                preloaded.write_offset = preloaded.write_offset.saturating_add(pushed);
            }
        }
    }

    fn transition_to_error(&mut self, error: PlaybackError, now_ms: u64) {
        logging::error(&format!(
            "engine PlaybackError variant={} detail={}",
            logging::playback_error_variant(&error),
            logging::redact_sensitive_text(&error.to_string()),
        ));
        self.state.status = PlaybackStatus::Error;
        self.state.last_error = Some(error);
        self.emit_state(now_ms, true);
    }

    fn emit_state(&mut self, now_ms: u64, force: bool) {
        let status_changed = self.state.status != self.last_emitted_status;
        let interval_elapsed = match self.last_emit_timestamp_ms {
            None => true,
            Some(last_ms) => now_ms.saturating_sub(last_ms) >= STATE_EMIT_MIN_INTERVAL_MS,
        };

        if force || status_changed || interval_elapsed {
            self.last_emit_timestamp_ms = Some(now_ms);
            self.last_emitted_status = self.state.status;
            self.emitted_states.push(self.state.clone());
        }
    }

    fn samples_to_ms(&self, samples: u64) -> u64 {
        let channels = u64::from(self.config.channels.max(1));
        self.frames_to_ms(samples / channels)
    }

    fn frames_to_ms(&self, frames: u64) -> u64 {
        let sample_rate = u64::from(self.config.sample_rate_hz.max(1));
        frames.saturating_mul(1000) / sample_rate
    }

    fn ms_to_frames(&self, ms: u64) -> u64 {
        let sample_rate = u64::from(self.config.sample_rate_hz);
        ms.saturating_mul(sample_rate) / 1000
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::audio::backend::SimulatedAudioOutput;
    use crate::audio::dsp::NoOpDspProcessor;
    use crate::domain::{AudioCodec, AudioQuality, ProviderId, RepeatMode};

    fn make_track(id: &str, duration_ms: u64) -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: id.to_string(),
            },
            title: format!("Track {id}"),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            duration_ms,
            artwork_url: None,
            explicit: false,
        }
    }

    fn make_source(track: &Track, codec: AudioCodec, quality: AudioQuality) -> StreamSource {
        StreamSource {
            track_id: track.id.clone(),
            uri: format!("https://example.com/{}", track.id.external_id),
            codec,
            quality,
            bitrate_kbps: 256,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: None,
            is_local: false,
        }
    }

    fn generate_stereo_sine(
        freq_hz: f64,
        sample_rate_hz: u32,
        start_frame: usize,
        frame_count: usize,
    ) -> Vec<f32> {
        let mut out = Vec::with_capacity(frame_count * 2);
        for i in 0..frame_count {
            let phase = 2.0 * PI * freq_hz * ((start_frame + i) as f64) / (sample_rate_hz as f64);
            let sample = phase.sin() as f32;
            out.push(sample);
            out.push(sample);
        }
        out
    }

    struct CountingGainDsp {
        gain: f32,
        process_calls: usize,
        reset_calls: usize,
    }

    impl CountingGainDsp {
        fn new(gain: f32) -> Self {
            Self {
                gain,
                process_calls: 0,
                reset_calls: 0,
            }
        }
    }

    impl DspProcessor for CountingGainDsp {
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
    fn engine_invalid_config_returns_error() {
        let bad = AudioStreamConfig {
            sample_rate_hz: 0,
            channels: 2,
            frames_per_callback: 480,
        };
        assert!(matches!(
            AudioEngine::new(SimulatedAudioOutput::new(), NoOpDspProcessor {}, bad),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));
    }

    #[test]
    fn gapless_pcm_continuity_across_track_boundary_ac_adr2_01() {
        let track_a = make_track("a", 100);
        let track_b = make_track("b", 100);
        let src_a = make_source(&track_a, AudioCodec::Flac, AudioQuality::Lossless);
        let src_b = make_source(&track_b, AudioCodec::Opus, AudioQuality::High);

        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        let queue = AudioQueue::from_tracks(vec![track_a.clone(), track_b.clone()]);
        engine.load_queue(queue, 0).unwrap();
        engine.start_playback(src_a, 0).unwrap();

        // 100 ms @ 48 kHz = 4,800 frames = 9,600 stereo samples per track.
        let mut pcm_a = generate_stereo_sine(440.0, 48_000, 0, 4_800);
        let pcm_b = generate_stereo_sine(440.0, 48_000, 4_800, 4_800);

        assert_eq!(engine.push_decoded_pcm(&mut pcm_a), 9_600);

        // Before 70% of 100 ms (70 ms), gapless preload must not trigger.
        assert!(engine.should_trigger_gapless_preload().is_none());

        // Pump 7 callbacks (70 ms).
        for step in 1..=7 {
            engine.pump_output(step * 10).unwrap();
        }
        assert_eq!(engine.state().position_ms, 70);
        assert_eq!(
            engine
                .should_trigger_gapless_preload()
                .map(|t| t.id.clone()),
            Some(track_b.id.clone())
        );

        engine.stage_gapless_next(src_b, pcm_b).unwrap();

        // Pump remaining 30 ms of Track A + all 100 ms of Track B (13 callbacks).
        for step in 8..=20 {
            engine.pump_output(step * 10).unwrap();
        }

        // Output stream was opened once and never reopened.
        assert_eq!(engine.backend().open_count(), 1);
        assert_eq!(engine.underrun_count(), 0);

        // Track transitioned to Track B with updated codec/quality.
        assert_eq!(
            engine.state().current_track.as_ref().map(|t| t.id.clone()),
            Some(track_b.id)
        );
        assert_eq!(engine.state().queue_index, Some(1));
        assert_eq!(engine.state().active_codec, Some(AudioCodec::Opus));
        assert_eq!(engine.state().active_quality, Some(AudioQuality::High));

        // Verify continuous sine wave across the boundary (frame 4,800 = sample 9,600):
        // zero silent frames and zero clicks/spikes (max theoretical |sin'(x)| <= 0.058 < 0.07).
        let captured = engine.backend().captured_pcm();
        assert_eq!(captured.len(), 19_200);

        let expected = generate_stereo_sine(440.0, 48_000, 0, 9_600);
        for (i, (&actual, &want)) in captured.iter().zip(expected.iter()).enumerate() {
            assert!(
                (actual - want).abs() < 1e-6,
                "PCM mismatch at sample {i}: actual={actual}, expected={want}"
            );
        }

        let boundary_window = &captured[9_580..9_620];
        let max_consecutive_silent_frames = boundary_window
            .as_chunks::<2>()
            .0
            .iter()
            .fold((0usize, 0usize), |(cur, best), f| {
                if f[0].abs() < 1e-6 && f[1].abs() < 1e-6 {
                    let next = cur + 1;
                    (next, best.max(next))
                } else {
                    (0, best)
                }
            })
            .1;
        assert!(max_consecutive_silent_frames <= 1);

        for i in 2..captured.len() {
            let delta = (captured[i] - captured[i - 2]).abs();
            assert!(delta <= 0.07, "discontinuity at sample {i}: delta={delta}");
        }
    }

    #[test]
    fn gapless_preload_thresholds_for_short_and_long_tracks() {
        // Long track (>= 20 s): trigger when remaining <= 15_000 ms.
        let long_a = make_track("long-a", 60_000);
        let long_b = make_track("long-b", 60_000);
        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        engine
            .load_queue(
                AudioQueue::from_tracks(vec![long_a.clone(), long_b.clone()]),
                0,
            )
            .unwrap();
        engine
            .start_playback(
                make_source(&long_a, AudioCodec::Opus, AudioQuality::High),
                0,
            )
            .unwrap();

        engine.seek(44_999, 10).unwrap();
        assert!(engine.should_trigger_gapless_preload().is_none());

        engine.seek(45_000, 20).unwrap();
        assert_eq!(
            engine
                .should_trigger_gapless_preload()
                .map(|t| t.id.clone()),
            Some(long_b.id)
        );

        // Short track (< 20 s): trigger when progress >= 70%.
        let short_a = make_track("short-a", 10_000);
        let short_b = make_track("short-b", 10_000);
        engine
            .load_queue(
                AudioQueue::from_tracks(vec![short_a.clone(), short_b.clone()]),
                30,
            )
            .unwrap();
        engine
            .start_playback(
                make_source(&short_a, AudioCodec::Opus, AudioQuality::High),
                30,
            )
            .unwrap();

        engine.seek(6_999, 40).unwrap();
        assert!(engine.should_trigger_gapless_preload().is_none());

        engine.seek(7_000, 50).unwrap();
        assert_eq!(
            engine
                .should_trigger_gapless_preload()
                .map(|t| t.id.clone()),
            Some(short_b.id)
        );

        // Zero-duration track never triggers preload.
        let zero_a = make_track("zero-a", 0);
        let zero_b = make_track("zero-b", 10_000);
        engine
            .load_queue(AudioQueue::from_tracks(vec![zero_a.clone(), zero_b]), 60)
            .unwrap();
        engine
            .start_playback(
                make_source(&zero_a, AudioCodec::Opus, AudioQuality::High),
                60,
            )
            .unwrap();
        assert!(engine.should_trigger_gapless_preload().is_none());
    }

    #[test]
    fn stage_gapless_next_validates_queue_and_track_id() {
        let track_a = make_track("a", 100);
        let track_b = make_track("b", 100);
        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        engine
            .load_queue(AudioQueue::from_tracks(vec![track_a.clone()]), 0)
            .unwrap();
        engine
            .start_playback(
                make_source(&track_a, AudioCodec::Flac, AudioQuality::Lossless),
                0,
            )
            .unwrap();

        // No next track in queue.
        let res = engine.stage_gapless_next(
            make_source(&track_b, AudioCodec::Opus, AudioQuality::High),
            vec![0.0; 10],
        );
        assert!(matches!(
            res,
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));

        // Mismatched track_id.
        let wrong = make_track("wrong", 100);
        engine
            .load_queue(AudioQueue::from_tracks(vec![track_a.clone(), track_b]), 10)
            .unwrap();
        engine
            .start_playback(
                make_source(&track_a, AudioCodec::Flac, AudioQuality::Lossless),
                10,
            )
            .unwrap();
        let mismatch = engine.stage_gapless_next(
            make_source(&wrong, AudioCodec::Opus, AudioQuality::High),
            vec![0.0; 10],
        );
        assert!(matches!(
            mismatch,
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));
    }

    #[test]
    fn seek_flushes_pre_seek_pcm_increments_generation_and_resets_dsp() {
        let track = make_track("seek-track", 10_000);
        let mut engine = AudioEngine::with_default_config(
            SimulatedAudioOutput::new(),
            CountingGainDsp::new(0.5),
        );
        engine
            .load_queue(AudioQueue::from_tracks(vec![track.clone()]), 0)
            .unwrap();
        engine
            .start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 0)
            .unwrap();
        assert_eq!(engine.dsp().reset_calls, 1);

        let mut pre_seek = vec![1.0_f32; 960];
        engine.push_decoded_pcm(&mut pre_seek);
        assert_eq!(engine.dsp().process_calls, 1);
        assert_eq!(pre_seek[0], 0.5);

        let prev_gen = engine.ring_generation();
        let new_gen = engine.seek(5_000, 100).unwrap();
        assert_eq!(new_gen, prev_gen + 1);
        assert_eq!(engine.ring_generation(), new_gen);
        assert_eq!(engine.dsp().reset_calls, 2);
        assert_eq!(engine.state().position_ms, 5_000);
        assert_eq!(engine.state().buffered_ms, 0);

        let mut post_seek = vec![0.8_f32; 960];
        engine.push_decoded_pcm(&mut post_seek);
        engine.pump_output(110).unwrap();

        let captured = engine.backend().captured_pcm();
        assert_eq!(captured.len(), 960);
        assert!((captured[0] - 0.4).abs() < 1e-6);
    }

    #[test]
    fn underrun_fills_silence_and_increments_counter() {
        let track = make_track("underrun-track", 1_000);
        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        engine
            .load_queue(AudioQueue::from_tracks(vec![track.clone()]), 0)
            .unwrap();
        engine
            .start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 0)
            .unwrap();

        let read = engine.pump_output(10).unwrap();
        assert_eq!(read, 0);
        assert_eq!(engine.underrun_count(), 1);
        assert!(engine.backend().captured_pcm().iter().all(|&s| s == 0.0));
    }

    #[test]
    fn audio_focus_ducking_transient_permanent_and_becoming_noisy_ac_adr2_05() {
        let track = make_track("focus-track", 10_000);
        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        engine
            .load_queue(AudioQueue::from_tracks(vec![track.clone()]), 0)
            .unwrap();
        engine
            .start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 0)
            .unwrap();

        // Duck to 0.20 (-14 dB).
        engine
            .handle_audio_focus(AudioFocusEvent::LossTransientCanDuck, 10)
            .unwrap();
        assert!(engine.state().audio_focus_ducked);
        let mut ones = vec![1.0_f32; 960];
        engine.push_decoded_pcm(&mut ones);
        engine.pump_output(20).unwrap();
        let last_ducked = engine
            .backend()
            .captured_pcm()
            .last()
            .copied()
            .unwrap_or(1.0);
        assert!((last_ducked - DUCKING_GAIN).abs() < 1e-5);

        // Regain restores unity gain.
        engine
            .handle_audio_focus(AudioFocusEvent::Gain, 30)
            .unwrap();
        assert!(!engine.state().audio_focus_ducked);
        engine.push_decoded_pcm(&mut vec![1.0_f32; 960]);
        engine.pump_output(40).unwrap();
        let last_restored = engine
            .backend()
            .captured_pcm()
            .last()
            .copied()
            .unwrap_or(0.0);
        assert!((last_restored - FULL_GAIN).abs() < 1e-5);

        // Transient loss pauses and auto-resumes on Gain.
        engine
            .handle_audio_focus(AudioFocusEvent::LossTransient, 50)
            .unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Paused);
        engine
            .handle_audio_focus(AudioFocusEvent::Gain, 60)
            .unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Playing);

        // Permanent loss pauses and does NOT auto-resume on Gain.
        engine
            .handle_audio_focus(AudioFocusEvent::Loss, 70)
            .unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Paused);
        engine
            .handle_audio_focus(AudioFocusEvent::Gain, 80)
            .unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Paused);

        // Resume, then BecomingNoisy pauses and fades out to 0.0 without auto-resume.
        engine.resume(90).unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Playing);
        engine.handle_becoming_noisy(100).unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Paused);
        engine.push_decoded_pcm(&mut vec![1.0_f32; 960]);
        engine.pump_output(110).unwrap();
        let last_noisy = engine
            .backend()
            .captured_pcm()
            .last()
            .copied()
            .unwrap_or(1.0);
        assert!(last_noisy.abs() < 1e-5);
        engine
            .handle_audio_focus(AudioFocusEvent::Gain, 120)
            .unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Paused);
    }

    #[test]
    fn state_emission_throttles_at_10hz_but_status_changes_emit_immediately_ac_cont_03() {
        let track = make_track("throttle-track", 60_000);
        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        engine
            .load_queue(AudioQueue::from_tracks(vec![track.clone()]), 0)
            .unwrap();
        engine
            .start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 0)
            .unwrap();
        let _ = engine.take_emitted_states();

        // Pump every 10 ms for 1,000 ms (100 callbacks).
        for step in 1..=100 {
            engine.pump_output(step * 10).unwrap();
        }
        let continuous_events = engine.take_emitted_states();
        assert!(
            continuous_events.len() <= 10,
            "expected <= 10 events/sec, got {}",
            continuous_events.len()
        );

        // Status transitions within < 100 ms must emit immediately.
        engine.pause(1_010).unwrap();
        engine.resume(1_020).unwrap();
        engine.report_error(PlaybackError::AudioFocusDenied { recoverable: true }, 1_030);
        let immediate_events = engine.take_emitted_states();
        let statuses: Vec<PlaybackStatus> = immediate_events.iter().map(|s| s.status).collect();
        assert_eq!(
            statuses,
            vec![
                PlaybackStatus::Paused,
                PlaybackStatus::Playing,
                PlaybackStatus::Error,
            ]
        );
    }

    #[test]
    fn latency_updates_end_of_track_and_backend_errors() {
        let track = make_track("misc-track", 10);
        let mut engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        engine.load_queue(AudioQueue::new(), 0).unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Idle);
        assert!(matches!(
            engine.start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 1),
            Err(PlaybackError::InvalidQueueIndex { .. })
        ));

        let mut queue = AudioQueue::from_tracks(vec![track.clone()]);
        queue.set_repeat_mode(RepeatMode::Off);
        engine.load_queue(queue, 2).unwrap();
        assert_eq!(engine.queue().len(), 1);

        // Backend open error.
        engine.backend_mut().set_fail_on_open(true);
        assert!(matches!(
            engine.start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 3),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));
        assert_eq!(engine.state().status, PlaybackStatus::Error);
        assert!(engine.state().last_error.is_some());
        engine.backend_mut().set_fail_on_open(false);

        // Backend start error.
        engine.backend_mut().set_fail_on_start(true);
        assert!(matches!(
            engine.start_playback(make_source(&track, AudioCodec::Opus, AudioQuality::High), 4),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));
        assert_eq!(engine.state().status, PlaybackStatus::Error);
        engine.backend_mut().set_fail_on_start(false);

        // Successful start, latency update, and end of track.
        engine
            .start_playback(
                make_source(&track, AudioCodec::Opus, AudioQuality::High),
                10,
            )
            .unwrap();
        engine.update_output_latency(32, 11);
        assert_eq!(engine.state().output_latency_ms, 32);
        assert_eq!(engine.backend().output_latency_ms(), 32);

        engine.push_decoded_pcm(&mut vec![0.1_f32; 960]);
        engine.pump_output(20).unwrap();
        assert_eq!(engine.state().status, PlaybackStatus::Ended);

        // Backend render error.
        engine.backend_mut().set_fail_on_render(true);
        assert!(matches!(
            engine.pump_output(30),
            Err(PlaybackError::AudioOutputUnavailable { .. })
        ));
        assert_eq!(engine.state().status, PlaybackStatus::Error);

        // Mutable DSP accessor works.
        let _ = engine.dsp_mut();
    }

    #[test]
    fn start_playback_and_seek_reset_residual_backend_counters_and_prebuffer_starts_cleanly() {
        struct ResidualCountingBackend {
            inner: SimulatedAudioOutput,
            accumulated_callback_samples: usize,
            reset_calls: usize,
        }

        impl ResidualCountingBackend {
            fn new() -> Self {
                Self {
                    inner: SimulatedAudioOutput::new(),
                    accumulated_callback_samples: 0,
                    reset_calls: 0,
                }
            }
        }

        impl AudioOutputBackend for ResidualCountingBackend {
            fn open(&mut self, config: AudioStreamConfig) -> Result<(), PlaybackError> {
                self.inner.open(config)
            }

            fn start(&mut self) -> Result<(), PlaybackError> {
                self.inner.start()
            }

            fn stop(&mut self) -> Result<(), PlaybackError> {
                self.inner.stop()
            }

            fn is_open(&self) -> bool {
                self.inner.is_open()
            }

            fn is_running(&self) -> bool {
                self.inner.is_running()
            }

            fn output_latency_ms(&self) -> u32 {
                self.inner.output_latency_ms()
            }

            fn set_output_latency_ms(&mut self, latency_ms: u32) {
                self.inner.set_output_latency_ms(latency_ms);
            }

            fn reset_playback_counters(&mut self) {
                self.accumulated_callback_samples = 0;
                self.reset_calls += 1;
            }

            fn render_callback(
                &mut self,
                consumer: &mut RingConsumer,
            ) -> Result<usize, PlaybackError> {
                let read = self.inner.render_callback(consumer)?;
                let total = self.accumulated_callback_samples.saturating_add(read);
                self.accumulated_callback_samples = 0;
                Ok(total)
            }

            fn close(&mut self) {
                self.inner.close();
            }
        }

        let track_a = make_track("res-a", 60_000);
        let track_b = make_track("res-b", 60_000);
        let mut engine = AudioEngine::with_default_config(
            ResidualCountingBackend::new(),
            CountingGainDsp::new(0.5),
        );

        engine
            .load_queue(AudioQueue::from_tracks(vec![track_a.clone()]), 0)
            .unwrap();
        let mut prebuffer = vec![0.4_f32; 9_600]; // 100 ms @ 48 kHz stereo
        let pushed = engine
            .start_playback_with_prebuffer(
                make_source(&track_a, AudioCodec::Opus, AudioQuality::High),
                &mut prebuffer,
                0,
                10,
            )
            .unwrap();
        assert_eq!(pushed, 9_600);
        assert_eq!(engine.backend().reset_calls, 1);
        assert_eq!(engine.state().status, PlaybackStatus::Playing);
        assert_eq!(engine.state().position_ms, 0);
        assert_eq!(engine.state().buffered_ms, 100);
        assert_eq!(engine.underrun_count(), 0);

        // Simulate residual callback samples accumulated from track A before seek.
        engine.backend_mut().accumulated_callback_samples = 48_000;
        engine.seek(12_000, 20).unwrap();
        assert_eq!(engine.backend().reset_calls, 2);
        assert_eq!(engine.backend().accumulated_callback_samples, 0);

        engine.set_buffering(25);
        assert_eq!(engine.state().status, PlaybackStatus::Buffering);
        assert_eq!(engine.state().position_ms, 12_000);
        assert!(engine
            .take_emitted_states()
            .iter()
            .any(|s| s.status == PlaybackStatus::Buffering && s.position_ms == 12_000));

        let mut post_seek_pcm = vec![0.6_f32; 960];
        let pushed_post = engine
            .start_playback_with_prebuffer(
                make_source(&track_a, AudioCodec::Opus, AudioQuality::High),
                &mut post_seek_pcm,
                12_000,
                30,
            )
            .unwrap();
        assert_eq!(pushed_post, 960);
        assert_eq!(engine.backend().reset_calls, 3);
        engine.pump_output(40).unwrap();
        // Only the 960 samples (10 ms) rendered after seek advance position_ms.
        assert_eq!(engine.state().position_ms, 12_010);

        // Simulate residual samples before switching to Track B via start_playback.
        engine.backend_mut().accumulated_callback_samples = 96_000;
        engine
            .load_queue(AudioQueue::from_tracks(vec![track_b.clone()]), 50)
            .unwrap();
        engine
            .start_playback(
                make_source(&track_b, AudioCodec::Flac, AudioQuality::Lossless),
                60,
            )
            .unwrap();
        assert_eq!(engine.backend().reset_calls, 4);
        assert_eq!(engine.backend().accumulated_callback_samples, 0);
        engine.pump_output(70).unwrap();
        assert_eq!(engine.state().position_ms, 0);
    }
}
