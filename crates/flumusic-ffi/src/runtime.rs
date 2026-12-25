use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use flumusic_core::audio::{
    AudioEngine, AudioFocusEvent, NoOpDspProcessor, SimulatedAudioOutput, DEFAULT_CHANNELS,
    DEFAULT_SAMPLE_RATE_HZ, STATE_EMIT_MIN_INTERVAL_MS,
};
use flumusic_core::domain::{
    AudioCodec, AudioQuality, AudioQueue, PlaybackError, PlaybackState, PlaybackStatus, RepeatMode,
    StreamSource, Track,
};

use crate::frb_generated::StreamSink;

/// Error returned when acquiring the global [`FfiRuntime`] lock fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeLockError {
    Poisoned,
}

impl From<RuntimeLockError> for PlaybackError {
    fn from(_: RuntimeLockError) -> Self {
        PlaybackError::InternalInvariantViolation {
            detail: "ffi runtime mutex poisoned".to_string(),
            recoverable: false,
        }
    }
}

/// Sink abstraction for broadcasting [`PlaybackState`] updates without requiring a Dart isolate.
pub trait StateSink: Send {
    /// Sends a state snapshot to the subscriber; returns `false` when disconnected.
    fn emit(&mut self, state: PlaybackState) -> bool;
}

/// Adapter bridging Flutter Rust Bridge's [`StreamSink`] into [`StateSink`].
pub struct FrbStateSink {
    inner: StreamSink<PlaybackState>,
}

impl FrbStateSink {
    pub fn new(inner: StreamSink<PlaybackState>) -> Self {
        Self { inner }
    }
}

impl StateSink for FrbStateSink {
    fn emit(&mut self, state: PlaybackState) -> bool {
        self.inner.add(state).is_ok()
    }
}

/// Shared FFI playback runtime owning the [`AudioEngine`] and throttled state subscribers.
///
/// Uses [`SimulatedAudioOutput`] and [`NoOpDspProcessor`] for M3-A until the Android Oboe
/// backend is wired.
pub struct FfiRuntime {
    engine: AudioEngine<SimulatedAudioOutput, NoOpDspProcessor>,
    subscribers: Vec<Box<dyn StateSink>>,
    start_instant: Instant,
    last_emit_timestamp_ms: Option<u64>,
    last_emitted_status: PlaybackStatus,
}

impl Default for FfiRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl FfiRuntime {
    /// Creates a new runtime in the [`PlaybackStatus::Idle`] state.
    pub fn new() -> Self {
        let engine =
            AudioEngine::with_default_config(SimulatedAudioOutput::new(), NoOpDspProcessor {});
        let initial_status = engine.state().status;
        Self {
            engine,
            subscribers: Vec::new(),
            start_instant: Instant::now(),
            last_emit_timestamp_ms: None,
            last_emitted_status: initial_status,
        }
    }

    /// Returns monotonic elapsed milliseconds since this runtime was created.
    pub fn now_ms(&self) -> u64 {
        u64::try_from(self.start_instant.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Registers a subscriber sink that will receive throttled [`PlaybackState`] updates.
    pub fn add_subscriber(&mut self, sink: Box<dyn StateSink>) {
        self.subscribers.push(sink);
    }

    /// Returns the number of currently active subscribers.
    pub fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }

    /// Returns a cloned snapshot of the current [`PlaybackState`].
    pub fn current_state(&self) -> PlaybackState {
        self.engine.state().clone()
    }

    /// Returns a cloned snapshot of the current [`AudioQueue`].
    pub fn current_queue(&self) -> AudioQueue {
        self.engine.queue().clone()
    }

    /// Validates and loads a new [`AudioQueue`], emitting immediately.
    pub fn load_queue(
        &mut self,
        queue: AudioQueue,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        self.engine.load_queue(queue, now_ms)?;
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Starts or resumes playback of the current track.
    ///
    /// Returns [`PlaybackError::InvalidQueueIndex`] if the queue is empty or has no current track.
    pub fn play(&mut self, now_ms: u64) -> Result<PlaybackState, PlaybackError> {
        let Some(current_track) = self.engine.queue().current_track().cloned() else {
            return Err(PlaybackError::InvalidQueueIndex {
                requested: self.engine.queue().current_index.unwrap_or(0),
                queue_len: self.engine.queue().len(),
                recoverable: true,
            });
        };

        let status = self.engine.state().status;
        let result = match status {
            PlaybackStatus::Paused | PlaybackStatus::Playing | PlaybackStatus::Buffering => {
                self.engine.resume(now_ms)
            }
            PlaybackStatus::Idle
            | PlaybackStatus::Loading
            | PlaybackStatus::Ended
            | PlaybackStatus::Error => {
                let source = placeholder_stream_source(&current_track);
                self.engine.start_playback(source, now_ms)
            }
        };

        let _ = self.engine.take_emitted_states();
        if let Err(err) = result {
            self.emit_current(now_ms, true);
            return Err(err);
        }

        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Pauses playback and emits immediately.
    pub fn pause(&mut self, now_ms: u64) -> Result<PlaybackState, PlaybackError> {
        self.engine.pause(now_ms)?;
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Advances the queue to the next track and emits immediately.
    pub fn next(&mut self, now_ms: u64) -> Result<PlaybackState, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        let was_playing = self.engine.state().status == PlaybackStatus::Playing;
        let advanced = queue.next().is_some();

        if advanced {
            self.engine.load_queue(queue, now_ms)?;
            if was_playing {
                if let Some(track) = self.engine.queue().current_track().cloned() {
                    let source = placeholder_stream_source(&track);
                    self.engine.start_playback(source, now_ms)?;
                }
            }
        }

        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Moves the queue to the previous track and emits immediately.
    pub fn previous(&mut self, now_ms: u64) -> Result<PlaybackState, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        let was_playing = self.engine.state().status == PlaybackStatus::Playing;
        let moved = queue.previous().is_some();

        if moved {
            self.engine.load_queue(queue, now_ms)?;
            if was_playing {
                if let Some(track) = self.engine.queue().current_track().cloned() {
                    let source = placeholder_stream_source(&track);
                    self.engine.start_playback(source, now_ms)?;
                }
            }
        }

        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Seeks to `position_ms` (clamped to track duration), emitting with `10 Hz` throttling.
    pub fn seek(&mut self, position_ms: u64, now_ms: u64) -> Result<PlaybackState, PlaybackError> {
        self.engine.seek(position_ms, now_ms)?;
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, false);
        Ok(self.current_state())
    }

    /// Updates the queue's [`RepeatMode`] while preserving active playback status and position.
    pub fn set_repeat_mode(
        &mut self,
        mode: RepeatMode,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        queue.set_repeat_mode(mode);
        self.apply_updated_queue_preserving_transport(queue, now_ms)
    }

    /// Updates the queue's shuffle setting using `seed` while preserving active playback status and position.
    pub fn set_shuffle(
        &mut self,
        enabled: bool,
        seed: u64,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        queue.set_shuffle(enabled, seed);
        self.apply_updated_queue_preserving_transport(queue, now_ms)
    }

    /// Handles `AUDIO_BECOMING_NOISY` by pausing without auto-resume and emitting immediately.
    pub fn handle_becoming_noisy(&mut self, now_ms: u64) -> Result<PlaybackState, PlaybackError> {
        self.engine.handle_becoming_noisy(now_ms)?;
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Handles an [`AudioFocusEvent`] and emits immediately.
    pub fn handle_audio_focus(
        &mut self,
        event: AudioFocusEvent,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        self.engine.handle_audio_focus(event, now_ms)?;
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    /// Pushes interleaved PCM samples into the underlying engine buffer.
    pub fn push_decoded_pcm(&mut self, interleaved_pcm: &mut [f32]) -> usize {
        self.engine.push_decoded_pcm(interleaved_pcm)
    }

    /// Pumps one backend output callback and forwards any emitted states with throttling.
    pub fn pump_output(&mut self, now_ms: u64) -> Result<usize, PlaybackError> {
        let result = self.engine.pump_output(now_ms);
        let emitted = self.engine.take_emitted_states();
        for state in emitted {
            self.emit_snapshot(state, now_ms, false);
        }
        result
    }

    fn apply_updated_queue_preserving_transport(
        &mut self,
        queue: AudioQueue,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        let prev_status = self.engine.state().status;
        let prev_position_ms = self.engine.state().position_ms;
        let has_current = queue.current_track().is_some();

        self.engine.load_queue(queue, now_ms)?;

        if has_current {
            match prev_status {
                PlaybackStatus::Playing => {
                    if let Some(track) = self.engine.queue().current_track().cloned() {
                        let source = placeholder_stream_source(&track);
                        self.engine.start_playback(source, now_ms)?;
                    }
                    if prev_position_ms > 0 {
                        self.engine.seek(prev_position_ms, now_ms)?;
                    }
                }
                PlaybackStatus::Paused => {
                    self.engine.pause(now_ms)?;
                    if prev_position_ms > 0 {
                        self.engine.seek(prev_position_ms, now_ms)?;
                    }
                }
                PlaybackStatus::Idle
                | PlaybackStatus::Loading
                | PlaybackStatus::Buffering
                | PlaybackStatus::Ended
                | PlaybackStatus::Error => {}
            }
        }

        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        Ok(self.current_state())
    }

    fn emit_current(&mut self, now_ms: u64, force: bool) {
        let snapshot = self.engine.state().clone();
        self.emit_snapshot(snapshot, now_ms, force);
    }

    fn emit_snapshot(&mut self, snapshot: PlaybackState, now_ms: u64, force: bool) {
        let status_changed = snapshot.status != self.last_emitted_status;
        let interval_elapsed = match self.last_emit_timestamp_ms {
            None => true,
            Some(last_ms) => now_ms.saturating_sub(last_ms) >= STATE_EMIT_MIN_INTERVAL_MS,
        };

        if !force && !status_changed && !interval_elapsed {
            return;
        }

        self.last_emit_timestamp_ms = Some(now_ms);
        self.last_emitted_status = snapshot.status;
        self.subscribers
            .retain_mut(|sink| sink.emit(snapshot.clone()));
    }
}

fn placeholder_stream_source(track: &Track) -> StreamSource {
    StreamSource {
        track_id: track.id.clone(),
        uri: format!(
            "simulated://{:?}/{}",
            track.id.provider, track.id.external_id
        ),
        codec: AudioCodec::Pcm,
        quality: AudioQuality::Lossless,
        bitrate_kbps: 1536,
        sample_rate_hz: DEFAULT_SAMPLE_RATE_HZ,
        channels: DEFAULT_CHANNELS,
        headers: Vec::new(),
        expires_at_epoch_ms: None,
        is_local: false,
    }
}

fn global_runtime() -> &'static Mutex<FfiRuntime> {
    static RUNTIME: OnceLock<Mutex<FfiRuntime>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(FfiRuntime::new()))
}

/// Runs `f` with exclusive access to the global [`FfiRuntime`].
pub fn with_runtime<R, F>(f: F) -> Result<R, RuntimeLockError>
where
    F: FnOnce(&mut FfiRuntime) -> R,
{
    let mut guard = global_runtime()
        .lock()
        .map_err(|_| RuntimeLockError::Poisoned)?;
    Ok(f(&mut guard))
}

/// Runs a fallible operation `f` against the global [`FfiRuntime`].
pub fn with_runtime_result<R, F>(f: F) -> Result<R, PlaybackError>
where
    F: FnOnce(&mut FfiRuntime) -> Result<R, PlaybackError>,
{
    with_runtime(f).map_err(PlaybackError::from)?
}
