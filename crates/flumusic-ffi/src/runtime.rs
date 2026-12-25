use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use flumusic_core::audio::{
    AudioEngine, AudioFocusEvent, NoOpDspProcessor, SimulatedAudioOutput, DEFAULT_CHANNELS,
    DEFAULT_SAMPLE_RATE_HZ, STATE_EMIT_MIN_INTERVAL_MS,
};
use flumusic_core::domain::{
    AudioCodec, AudioQuality, AudioQueue, LyricsLine, LyricsSource, PlaybackError, PlaybackState,
    PlaybackStatus, Playlist, RepeatMode, SearchResult, StreamSource, Track, TrackId,
};
use flumusic_core::providers::{
    AudioSourceProvider, CompositeLyricsProvider, LrclibProvider, LyricsProvider,
    ResolutionLimiter, RustlsHttpClient, YouTubeAudioSourceProvider,
};
use flumusic_core::storage::{MetadataSyncProvider, SqliteMetadataStore};

use crate::frb_generated::StreamSink;

/// Maximum concurrent search requests allowed across the FFI boundary.
pub const MAX_CONCURRENT_SEARCHES: usize = 2;

/// Maximum concurrent lyrics fetch requests allowed across the FFI boundary.
pub const MAX_CONCURRENT_LYRICS: usize = 2;

/// Returns the current wall-clock time as milliseconds since the Unix epoch without panicking.
pub fn wall_clock_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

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

/// Shared FFI playback runtime owning the [`AudioEngine`], storage/provider handles,
/// concurrency limiters, and throttled state subscribers.
///
/// Uses [`SimulatedAudioOutput`] and [`NoOpDspProcessor`] for M3-A until the Android Oboe
/// backend is wired.
pub struct FfiRuntime {
    engine: AudioEngine<SimulatedAudioOutput, NoOpDspProcessor>,
    subscribers: Vec<Box<dyn StateSink>>,
    start_instant: Instant,
    last_emit_timestamp_ms: Option<u64>,
    last_emitted_status: PlaybackStatus,
    store: Option<Arc<dyn MetadataSyncProvider>>,
    audio_source: Option<Arc<dyn AudioSourceProvider>>,
    lyrics_provider: Option<Arc<dyn LyricsProvider>>,
    search_limiter: Arc<ResolutionLimiter>,
    lyrics_limiter: Arc<ResolutionLimiter>,
    playlist_seq: AtomicU64,
}

impl Default for FfiRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl FfiRuntime {
    /// Creates a new runtime in the [`PlaybackStatus::Idle`] state.
    ///
    /// Storage and providers are initialized lazily in-memory on first access unless
    /// [`Self::init_runtime`] or [`Self::configure_providers`] is called first.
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
            store: None,
            audio_source: None,
            lyrics_provider: None,
            search_limiter: Arc::new(ResolutionLimiter::new(MAX_CONCURRENT_SEARCHES)),
            lyrics_limiter: Arc::new(ResolutionLimiter::new(MAX_CONCURRENT_LYRICS)),
            playlist_seq: AtomicU64::new(1),
        }
    }

    /// Initializes the runtime with an on-disk SQLite metadata store and default HTTP providers.
    pub fn init_runtime(&mut self, db_path: &str) -> Result<(), PlaybackError> {
        let trimmed = db_path.trim();
        if trimmed.is_empty() {
            return Err(PlaybackError::StorageFailure {
                operation: "init_runtime".to_string(),
                detail: "database path must not be empty".to_string(),
                recoverable: true,
            });
        }

        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_file(trimmed)?);
        let http = Arc::new(RustlsHttpClient::new());
        let lrclib: Arc<dyn LyricsProvider> = Arc::new(LrclibProvider::new(http.clone()));
        let lyrics_provider: Arc<dyn LyricsProvider> =
            Arc::new(CompositeLyricsProvider::new(vec![lrclib], store.clone()));
        let audio_source: Arc<dyn AudioSourceProvider> =
            Arc::new(YouTubeAudioSourceProvider::new(http));

        self.store = Some(store);
        self.audio_source = Some(audio_source);
        self.lyrics_provider = Some(lyrics_provider);
        Ok(())
    }

    /// Replaces the active metadata store and network providers (used by tests and custom hosts).
    pub fn configure_providers(
        &mut self,
        store: Arc<dyn MetadataSyncProvider>,
        audio_source: Arc<dyn AudioSourceProvider>,
        lyrics_provider: Arc<dyn LyricsProvider>,
    ) {
        self.store = Some(store);
        self.audio_source = Some(audio_source);
        self.lyrics_provider = Some(lyrics_provider);
    }

    fn ensure_store(&mut self) -> Result<Arc<dyn MetadataSyncProvider>, PlaybackError> {
        if let Some(ref store) = self.store {
            return Ok(store.clone());
        }
        let store: Arc<dyn MetadataSyncProvider> = Arc::new(SqliteMetadataStore::open_in_memory()?);
        self.store = Some(store.clone());
        Ok(store)
    }

    fn ensure_audio_source(&mut self) -> Result<Arc<dyn AudioSourceProvider>, PlaybackError> {
        if let Some(ref provider) = self.audio_source {
            return Ok(provider.clone());
        }
        let http = Arc::new(RustlsHttpClient::new());
        let provider: Arc<dyn AudioSourceProvider> =
            Arc::new(YouTubeAudioSourceProvider::new(http));
        self.audio_source = Some(provider.clone());
        Ok(provider)
    }

    fn ensure_lyrics_provider(&mut self) -> Result<Arc<dyn LyricsProvider>, PlaybackError> {
        if let Some(ref provider) = self.lyrics_provider {
            return Ok(provider.clone());
        }
        let store = self.ensure_store()?;
        let http = Arc::new(RustlsHttpClient::new());
        let lrclib: Arc<dyn LyricsProvider> = Arc::new(LrclibProvider::new(http));
        let provider: Arc<dyn LyricsProvider> =
            Arc::new(CompositeLyricsProvider::new(vec![lrclib], store));
        self.lyrics_provider = Some(provider.clone());
        Ok(provider)
    }

    /// Returns cloned handles for performing a rate-limited search outside the runtime lock.
    pub fn search_handle(
        &mut self,
    ) -> Result<(Arc<dyn AudioSourceProvider>, Arc<ResolutionLimiter>), PlaybackError> {
        let provider = self.ensure_audio_source()?;
        Ok((provider, self.search_limiter.clone()))
    }

    /// Returns cloned handles for performing a rate-limited lyrics fetch outside the runtime lock.
    pub fn lyrics_handle(
        &mut self,
    ) -> Result<(Arc<dyn LyricsProvider>, Arc<ResolutionLimiter>), PlaybackError> {
        let provider = self.ensure_lyrics_provider()?;
        Ok((provider, self.lyrics_limiter.clone()))
    }

    /// Searches for tracks using the configured [`AudioSourceProvider`] under the search limiter.
    pub fn search(&mut self, query: &str) -> Result<SearchResult, PlaybackError> {
        let (provider, limiter) = self.search_handle()?;
        let _permit = limiter.acquire();
        provider.search(query)
    }

    /// Fetches synchronized lyrics using the configured [`LyricsProvider`] under the lyrics limiter.
    pub fn get_lyrics(
        &mut self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let (provider, limiter) = self.lyrics_handle()?;
        let _permit = limiter.acquire();
        provider.fetch_lyrics(track)
    }

    /// Adds or updates a track in the user's favorites.
    pub fn add_favorite(
        &mut self,
        track: &Track,
        added_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let store = self.ensure_store()?;
        store.add_favorite(track, added_at_epoch_ms)
    }

    /// Removes a track from the user's favorites; returns `true` if it was present.
    pub fn remove_favorite(&mut self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let store = self.ensure_store()?;
        store.remove_favorite(track_id)
    }

    /// Lists all favorited tracks ordered by recency.
    pub fn list_favorites(&mut self) -> Result<Vec<Track>, PlaybackError> {
        let store = self.ensure_store()?;
        store.list_favorites()
    }

    /// Returns `true` if `track_id` is currently favorited.
    pub fn is_favorite(&mut self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let store = self.ensure_store()?;
        store.is_favorite(track_id)
    }

    /// Creates a new local playlist with a generated unique identifier.
    pub fn create_playlist(
        &mut self,
        name: &str,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let store = self.ensure_store()?;
        let seq = self.playlist_seq.fetch_add(1, Ordering::Relaxed);
        let id = format!("pl-{now_epoch_ms}-{seq}");
        store.create_playlist(&id, name, now_epoch_ms)
    }

    /// Renames an existing local playlist.
    pub fn rename_playlist(
        &mut self,
        playlist_id: &str,
        name: &str,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let store = self.ensure_store()?;
        store.rename_playlist(playlist_id, name, now_epoch_ms)
    }

    /// Deletes a local playlist by identifier; returns `true` if it existed.
    pub fn delete_playlist(&mut self, playlist_id: &str) -> Result<bool, PlaybackError> {
        let store = self.ensure_store()?;
        store.delete_playlist(playlist_id)
    }

    /// Appends a track to a local playlist.
    pub fn add_track_to_playlist(
        &mut self,
        playlist_id: &str,
        track: &Track,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let store = self.ensure_store()?;
        store.add_track_to_playlist(playlist_id, track, now_epoch_ms)
    }

    /// Removes a track from a local playlist.
    pub fn remove_track_from_playlist(
        &mut self,
        playlist_id: &str,
        track_id: &TrackId,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let store = self.ensure_store()?;
        store.remove_track_from_playlist(playlist_id, track_id, now_epoch_ms)
    }

    /// Reorders all tracks in a local playlist to match `ordered_track_ids`.
    pub fn reorder_playlist_tracks(
        &mut self,
        playlist_id: &str,
        ordered_track_ids: &[TrackId],
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let store = self.ensure_store()?;
        store.reorder_playlist_tracks(playlist_id, ordered_track_ids, now_epoch_ms)
    }

    /// Lists all local playlists.
    pub fn list_playlists(&mut self) -> Result<Vec<Playlist>, PlaybackError> {
        let store = self.ensure_store()?;
        store.list_playlists()
    }

    /// Records a playback history entry for `track`.
    pub fn record_play(
        &mut self,
        track: &Track,
        played_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let store = self.ensure_store()?;
        store.record_playback(track, played_at_epoch_ms)
    }

    /// Lists up to `limit` most recently played tracks.
    pub fn list_recent_history(&mut self, limit: u32) -> Result<Vec<Track>, PlaybackError> {
        let store = self.ensure_store()?;
        let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
        let entries = store.list_recent_history(limit_usize)?;
        Ok(entries.into_iter().map(|(track, _)| track).collect())
    }

    /// Deletes cached lyrics entries older than the 30-day TTL relative to `now_epoch_ms`.
    pub fn clear_expired_lyrics_cache(&mut self, now_epoch_ms: u64) -> Result<u64, PlaybackError> {
        let store = self.ensure_store()?;
        store.clear_expired_lyrics_cache(now_epoch_ms)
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
