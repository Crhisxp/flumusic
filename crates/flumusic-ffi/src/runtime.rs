use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(not(target_os = "android"))]
use flumusic_core::audio::SimulatedAudioOutput;
use flumusic_core::audio::{
    builtin_eq_presets, parse_autoeq_text, AudioDecoder, AudioEngine, AudioFocusEvent, EqProfile,
    ParametricEqDsp, ParametricEqHandle, RangeHttpStreamReader, SymphoniaAudioDecoder,
    DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE_HZ, STATE_EMIT_MIN_INTERVAL_MS,
};
use flumusic_core::domain::{
    AppPreferences, AudioCodec, AudioQuality, AudioQueue, CacheClearScope, DownloadStatus,
    DownloadedTrackInfo, LyricsLine, LyricsSource, PlaybackError, PlaybackState, PlaybackStatus,
    Playlist, QueueSnapshot, RepeatMode, SearchResult, SmartDownloadPlan, StorageStats,
    StreamSource, Track, TrackId, YouTubeAuthStatus,
};
use flumusic_core::logging;
use flumusic_core::providers::lyrics::{LyricsTranslator, ProviderCooldowns};
use flumusic_core::providers::{
    signed_out_auth_status, stream_winning_client, AlbumDetailResolver, AudioSourceProvider,
    BetterLyricsProvider, CompositeLyricsProvider, HomeFeedResolver, HttpClient,
    KuGouLyricsProvider, LrcRedProvider, LrclibProvider, LyricsPlusProvider, LyricsProvider,
    MusicGenresResolver, MusicSearchResolver, NetEaseLyricsProvider, RadioSessionState,
    ResolutionLimiter, RustlsHttpClient, UnisonLyricsProvider, YouTubeAudioSourceProvider,
    YouTubeAuthSession, YouTubeTranscriptProvider, RADIO_EARLY_SKIP_THRESHOLD_MS,
};
use flumusic_core::storage::{MetadataSyncProvider, SqliteMetadataStore};

use crate::frb_generated::StreamSink;

#[cfg(target_os = "android")]
type PlatformAudioBackend = flumusic_core::audio::AndroidAAudioBackend;
#[cfg(not(target_os = "android"))]
type PlatformAudioBackend = SimulatedAudioOutput;

/// Maximum concurrent search requests allowed across the FFI boundary.
pub const MAX_CONCURRENT_SEARCHES: usize = 2;

/// Maximum concurrent lyrics fetch requests allowed across the FFI boundary.
pub const MAX_CONCURRENT_LYRICS: usize = 2;

/// Initial PCM pre-buffer duration in milliseconds decoded before starting audio output.
pub const INITIAL_PREBUFFER_MS: u64 = 300;

/// Initial PCM pre-buffer sample count (`300 ms` stereo @ `48 kHz` = `28_800` `f32` samples).
pub const INITIAL_PREBUFFER_SAMPLES: usize = (DEFAULT_SAMPLE_RATE_HZ as usize)
    * (DEFAULT_CHANNELS as usize)
    * (INITIAL_PREBUFFER_MS as usize)
    / 1_000;

/// Maximum number of interleaved `f32` PCM samples buffered for a gapless preload (30 s stereo @ 48 kHz).
pub const MAX_GAPLESS_PRELOAD_SAMPLES: usize =
    (DEFAULT_SAMPLE_RATE_HZ as usize) * (DEFAULT_CHANNELS as usize) * 30;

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

/// Factory for opening an [`AudioDecoder`] for a resolved [`StreamSource`].
pub trait DecoderFactory: Send + Sync {
    /// Opens a decoder for `source`, optionally attaching `renewer` for one-shot `403`/`410` URL renewal.
    fn open(
        &self,
        source: &StreamSource,
        renewer: Option<Arc<dyn AudioSourceProvider>>,
    ) -> Result<Box<dyn AudioDecoder>, PlaybackError>;
}

/// Default [`DecoderFactory`] backed by [`RangeHttpStreamReader`] and [`SymphoniaAudioDecoder`].
pub struct SymphoniaDecoderFactory {
    http: Arc<dyn HttpClient>,
}

impl SymphoniaDecoderFactory {
    /// Creates a new factory using the provided HTTP client.
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self { http }
    }
}

impl DecoderFactory for SymphoniaDecoderFactory {
    fn open(
        &self,
        source: &StreamSource,
        renewer: Option<Arc<dyn AudioSourceProvider>>,
    ) -> Result<Box<dyn AudioDecoder>, PlaybackError> {
        let error_sink = Arc::new(Mutex::new(None));
        let reader = RangeHttpStreamReader::new(Arc::clone(&self.http), source.clone())
            .with_renewer(renewer)
            .with_error_sink(Some(Arc::clone(&error_sink)));
        let decoder = SymphoniaAudioDecoder::open_with_error_sink(
            Box::new(reader),
            Some(source.codec),
            Some(error_sink),
        )?;
        Ok(Box::new(decoder))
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

/// Snapshot returned by [`FfiRuntime::radio_anchor_context`] for off-lock radio fetching.
pub type RadioAnchorContext = (
    Arc<dyn AudioSourceProvider>,
    Vec<String>,
    Vec<Track>,
    RadioSessionState,
);

/// Handles returned by [`FfiRuntime::artwork_handles`] for off-lock artwork resolution.
pub type ArtworkHandles = (Arc<dyn HttpClient>, Arc<dyn MetadataSyncProvider>);

/// Handles returned by [`FfiRuntime::playlist_import_handles`] for off-lock playlist importing.
pub type PlaylistImportHandles = (
    Arc<dyn HttpClient>,
    Arc<dyn AudioSourceProvider>,
    Arc<dyn MetadataSyncProvider>,
);

/// Handles returned by [`FfiRuntime::artist_handles`] for off-lock artist detail fetching.
pub type ArtistHandles = (Arc<dyn HttpClient>, Arc<dyn AudioSourceProvider>);

/// Handles returned by [`FfiRuntime::music_search_handles`] for off-lock music search.
pub type MusicSearchHandles = (
    Arc<dyn HttpClient>,
    Arc<dyn AudioSourceProvider>,
    Arc<ResolutionLimiter>,
);

/// Handles returned by [`FfiRuntime::music_search_session_handles`] for off-lock music search
/// with shared in-memory caching, dynamic locale, and optional `SAPISIDHASH` auth.
pub type MusicSearchSessionHandles = (
    Arc<MusicSearchResolver>,
    Option<YouTubeAuthSession>,
    Arc<ResolutionLimiter>,
);

/// Handles returned by [`FfiRuntime::download_handles`] for off-lock offline downloads.
pub type DownloadHandles = (
    Arc<dyn HttpClient>,
    Arc<dyn AudioSourceProvider>,
    Arc<dyn MetadataSyncProvider>,
    PathBuf,
    Arc<Mutex<HashSet<String>>>,
);

/// Handles returned by [`FfiRuntime::home_feed_handles`] for off-lock Home feed fetching.
pub type HomeFeedHandles = (
    Arc<HomeFeedResolver>,
    Option<Track>,
    Option<YouTubeAuthSession>,
);

/// Shared FFI playback runtime owning the [`AudioEngine`], storage/provider handles,
/// concurrency limiters, producer worker coordination, and throttled state subscribers.
pub struct FfiRuntime {
    engine: AudioEngine<PlatformAudioBackend, ParametricEqDsp>,
    eq_handle: ParametricEqHandle,
    eq_profile: EqProfile,
    subscribers: Vec<Box<dyn StateSink>>,
    start_instant: Instant,
    last_emit_timestamp_ms: Option<u64>,
    last_emitted_status: PlaybackStatus,
    store: Option<Arc<dyn MetadataSyncProvider>>,
    http: Arc<dyn HttpClient>,
    audio_source: Option<Arc<dyn AudioSourceProvider>>,
    lyrics_provider: Option<Arc<dyn LyricsProvider>>,
    album_resolver: Option<Arc<AlbumDetailResolver>>,
    genres_resolver: Option<Arc<MusicGenresResolver>>,
    home_resolver: Option<Arc<HomeFeedResolver>>,
    music_search_resolver: Option<Arc<MusicSearchResolver>>,
    youtube_auth: Option<YouTubeAuthSession>,
    content_locale: (String, String),
    decoder_factory: Arc<dyn DecoderFactory>,
    search_limiter: Arc<ResolutionLimiter>,
    lyrics_limiter: Arc<ResolutionLimiter>,
    lyrics_cooldowns: Arc<ProviderCooldowns>,
    playlist_seq: AtomicU64,
    worker_epoch: Arc<AtomicU64>,
    worker_handle: Option<JoinHandle<()>>,
    autoplay_enabled: bool,
    preferences: AppPreferences,
    downloads_dir: Option<PathBuf>,
    cancelled_downloads: Arc<Mutex<HashSet<String>>>,
    radio_session: RadioSessionState,
}

impl Drop for FfiRuntime {
    fn drop(&mut self) {
        self.worker_epoch.fetch_add(1, Ordering::SeqCst);
    }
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
        crate::logger::ensure_initialized();
        let backend = create_platform_backend();
        let dsp = ParametricEqDsp::new();
        let eq_handle = dsp.handle();
        let eq_profile = EqProfile::flat();
        let engine = AudioEngine::with_default_config(backend, dsp);
        let initial_status = engine.state().status;
        let http: Arc<dyn HttpClient> = Arc::new(RustlsHttpClient::new());
        let decoder_factory: Arc<dyn DecoderFactory> =
            Arc::new(SymphoniaDecoderFactory::new(Arc::clone(&http)));
        Self {
            engine,
            eq_handle,
            eq_profile,
            subscribers: Vec::new(),
            start_instant: Instant::now(),
            last_emit_timestamp_ms: None,
            last_emitted_status: initial_status,
            store: None,
            http,
            audio_source: None,
            lyrics_provider: None,
            album_resolver: None,
            genres_resolver: None,
            home_resolver: None,
            music_search_resolver: None,
            youtube_auth: None,
            content_locale: ("en".to_string(), "US".to_string()),
            decoder_factory,
            search_limiter: Arc::new(ResolutionLimiter::new(MAX_CONCURRENT_SEARCHES)),
            lyrics_limiter: Arc::new(ResolutionLimiter::new(MAX_CONCURRENT_LYRICS)),
            lyrics_cooldowns: Arc::new(ProviderCooldowns::default()),
            playlist_seq: AtomicU64::new(1),
            worker_epoch: Arc::new(AtomicU64::new(0)),
            worker_handle: None,
            autoplay_enabled: false,
            preferences: AppPreferences::default(),
            downloads_dir: None,
            cancelled_downloads: Arc::new(Mutex::new(HashSet::new())),
            radio_session: RadioSessionState::new(),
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
        let preferences = store.load_app_preferences().unwrap_or_default();
        let eq_profile = store
            .load_active_eq_profile()
            .ok()
            .flatten()
            .unwrap_or_default();
        self.eq_handle.apply_profile(&eq_profile);
        let http: Arc<dyn HttpClient> = Arc::new(RustlsHttpClient::new());
        let lyrics_provider =
            build_lyrics_provider_with_preferences(&http, store.clone(), &preferences);
        let audio_source: Arc<dyn AudioSourceProvider> =
            Arc::new(YouTubeAudioSourceProvider::new(http.clone()));
        let decoder_factory: Arc<dyn DecoderFactory> =
            Arc::new(SymphoniaDecoderFactory::new(http.clone()));

        let loaded_auth = store
            .load_youtube_auth_cookies()
            .ok()
            .flatten()
            .and_then(|raw| YouTubeAuthSession::parse(&raw).ok());

        audio_source.set_auth_session(loaded_auth.clone());
        audio_source.set_content_locale(&self.content_locale.0, &self.content_locale.1);

        let downloads_dir = Path::new(trimmed)
            .parent()
            .map(|parent| parent.join("downloads"));

        self.store = Some(store);
        self.http = http;
        self.audio_source = Some(audio_source);
        self.lyrics_provider = Some(lyrics_provider);
        self.album_resolver = None;
        self.genres_resolver = None;
        self.home_resolver = None;
        self.music_search_resolver = None;
        self.youtube_auth = loaded_auth;
        self.autoplay_enabled = preferences.autoplay_enabled;
        self.preferences = preferences;
        self.eq_profile = eq_profile;
        self.downloads_dir = downloads_dir;
        self.decoder_factory = decoder_factory;
        Ok(())
    }

    /// Replaces the active metadata store and network providers (used by tests and custom hosts).
    pub fn configure_providers(
        &mut self,
        store: Arc<dyn MetadataSyncProvider>,
        audio_source: Arc<dyn AudioSourceProvider>,
        lyrics_provider: Arc<dyn LyricsProvider>,
    ) {
        let loaded_auth = store
            .load_youtube_auth_cookies()
            .ok()
            .flatten()
            .and_then(|raw| YouTubeAuthSession::parse(&raw).ok());
        audio_source.set_auth_session(loaded_auth.clone());
        audio_source.set_content_locale(&self.content_locale.0, &self.content_locale.1);
        self.store = Some(store);
        self.audio_source = Some(audio_source);
        self.lyrics_provider = Some(lyrics_provider);
        self.genres_resolver = None;
        self.home_resolver = None;
        self.music_search_resolver = None;
        self.youtube_auth = loaded_auth;
    }

    /// Replaces the active HTTP client used by runtime-managed helpers (used by tests and custom hosts).
    pub fn set_http_client(&mut self, http: Arc<dyn HttpClient>) {
        self.http = http;
        self.album_resolver = None;
        self.genres_resolver = None;
        self.home_resolver = None;
        self.music_search_resolver = None;
    }

    /// Replaces the active [`DecoderFactory`] (used by tests and custom hosts).
    pub fn set_decoder_factory(&mut self, factory: Arc<dyn DecoderFactory>) {
        self.decoder_factory = factory;
    }

    /// Increments the producer worker epoch and takes ownership of the active thread handle
    /// so the caller can join it **outside** the runtime mutex.
    pub fn cancel_worker(&mut self) -> Option<JoinHandle<()>> {
        self.worker_epoch.fetch_add(1, Ordering::SeqCst);
        self.worker_handle.take()
    }

    fn ensure_store(&mut self) -> Result<Arc<dyn MetadataSyncProvider>, PlaybackError> {
        if let Some(ref store) = self.store {
            return Ok(store.clone());
        }
        let store: Arc<dyn MetadataSyncProvider> = Arc::new(SqliteMetadataStore::open_in_memory()?);
        self.store = Some(store.clone());
        Ok(store)
    }

    fn effective_player_gl(&self) -> &str {
        if self.content_locale.1 == "ZZ" {
            "US"
        } else {
            self.content_locale.1.as_str()
        }
    }

    fn ensure_audio_source(&mut self) -> Result<Arc<dyn AudioSourceProvider>, PlaybackError> {
        if let Some(ref provider) = self.audio_source {
            return Ok(provider.clone());
        }
        let provider: Arc<dyn AudioSourceProvider> =
            Arc::new(YouTubeAudioSourceProvider::new(Arc::clone(&self.http)));
        provider.set_auth_session(self.youtube_auth.clone());
        provider.set_content_locale(&self.content_locale.0, self.effective_player_gl());
        self.audio_source = Some(provider.clone());
        Ok(provider)
    }

    fn ensure_lyrics_provider(&mut self) -> Result<Arc<dyn LyricsProvider>, PlaybackError> {
        if let Some(ref provider) = self.lyrics_provider {
            return Ok(provider.clone());
        }
        let store = self.ensure_store()?;
        let provider = build_lyrics_provider_with_preferences(&self.http, store, &self.preferences);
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

    /// Returns cloned handles for lyrics romanization/translation outside the runtime lock.
    pub fn lyrics_translator_handle(
        &mut self,
    ) -> Result<(LyricsTranslator, Arc<ResolutionLimiter>), PlaybackError> {
        let store = self.ensure_store()?;
        let translator = LyricsTranslator::new(Arc::clone(&self.http), Some(store))
            .with_cooldowns(Arc::clone(&self.lyrics_cooldowns));
        Ok((translator, Arc::clone(&self.lyrics_limiter)))
    }

    /// Returns cloned HTTP and metadata store handles for resolving artwork outside the runtime lock.
    pub fn artwork_handles(&mut self) -> Result<ArtworkHandles, PlaybackError> {
        let store = self.ensure_store()?;
        Ok((Arc::clone(&self.http), store))
    }

    /// Returns cloned HTTP, audio source, and metadata store handles for importing playlists outside the runtime lock.
    pub fn playlist_import_handles(&mut self) -> Result<PlaylistImportHandles, PlaybackError> {
        let store = self.ensure_store()?;
        let audio_source = self.ensure_audio_source()?;
        Ok((Arc::clone(&self.http), audio_source, store))
    }

    /// Returns cloned HTTP and audio source handles for fetching artist details outside the runtime lock.
    pub fn artist_handles(&mut self) -> Result<ArtistHandles, PlaybackError> {
        let audio_source = self.ensure_audio_source()?;
        Ok((Arc::clone(&self.http), audio_source))
    }

    /// Returns cloned HTTP, audio source, and search limiter handles for music search outside the runtime lock.
    pub fn music_search_handles(&mut self) -> Result<MusicSearchHandles, PlaybackError> {
        let audio_source = self.ensure_audio_source()?;
        Ok((
            Arc::clone(&self.http),
            audio_source,
            Arc::clone(&self.search_limiter),
        ))
    }

    /// Returns a persistent [`MusicSearchResolver`] retaining its in-memory search cache and
    /// dynamic `(hl, gl)` locale, alongside the active [`YouTubeAuthSession`] and search limiter.
    pub fn music_search_session_handles(
        &mut self,
    ) -> Result<MusicSearchSessionHandles, PlaybackError> {
        let resolver = if let Some(ref existing) = self.music_search_resolver {
            Arc::clone(existing)
        } else {
            let audio_source = self.ensure_audio_source()?;
            let player_gl = self.effective_player_gl().to_string();
            let created = Arc::new(
                MusicSearchResolver::new(Arc::clone(&self.http), audio_source)
                    .with_locale(self.content_locale.0.clone(), player_gl),
            );
            self.music_search_resolver = Some(Arc::clone(&created));
            created
        };
        Ok((
            resolver,
            self.youtube_auth.clone(),
            Arc::clone(&self.search_limiter),
        ))
    }

    /// Updates the dynamic `(hl, gl)` locale used by `/player` and `/search` and invalidates
    /// cached search/home/stream entries on change.
    pub fn set_content_locale(&mut self, language_code: &str, country_code: &str) {
        let hl = {
            let trimmed = language_code.trim();
            if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
                trimmed.to_ascii_lowercase()
            } else {
                self.content_locale.0.clone()
            }
        };
        let gl = {
            let trimmed = country_code.trim();
            let upper = trimmed.to_ascii_uppercase();
            if upper == "GLOBAL" || upper == "ZZ" {
                "ZZ".to_string()
            } else if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
                upper
            } else {
                self.content_locale.1.clone()
            }
        };
        if self.content_locale == (hl.clone(), gl.clone()) {
            return;
        }
        self.content_locale = (hl.clone(), gl.clone());
        let player_gl = if gl == "ZZ" { "US" } else { gl.as_str() };
        if let Some(ref provider) = self.audio_source {
            provider.set_content_locale(&hl, player_gl);
        }
        if let Some(ref resolver) = self.music_search_resolver {
            resolver.set_locale(&hl, player_gl);
        }
        if let Some(ref home) = self.home_resolver {
            home.invalidate_cache();
        }
        self.genres_resolver = None;
    }

    /// Returns the cloned [`AudioSourceProvider`] and known `duration_ms` for `track_id` from
    /// the current queue (`0` if not present), without starting the producer worker or opening the
    /// audio backend.
    pub fn resolve_stream_handles(
        &mut self,
        track_id: &TrackId,
    ) -> Result<(Arc<dyn AudioSourceProvider>, u64), PlaybackError> {
        let provider = self.ensure_audio_source()?;
        let duration_ms = self
            .engine
            .queue()
            .items
            .iter()
            .find(|track| &track.id == track_id)
            .map_or(0, |track| track.duration_ms);
        Ok((provider, duration_ms))
    }

    /// Returns a shared [`AlbumDetailResolver`] retaining its in-memory TTL cache across navigations.
    pub fn ensure_album_resolver(&mut self) -> Arc<AlbumDetailResolver> {
        if let Some(ref resolver) = self.album_resolver {
            return Arc::clone(resolver);
        }
        let resolver = Arc::new(AlbumDetailResolver::new(Arc::clone(&self.http)));
        self.album_resolver = Some(Arc::clone(&resolver));
        resolver
    }

    /// Returns the shared [`AlbumDetailResolver`] alongside any active YouTube Music session.
    pub fn album_auth_handles(&mut self) -> (Arc<AlbumDetailResolver>, Option<YouTubeAuthSession>) {
        let resolver = self.ensure_album_resolver();
        (resolver, self.youtube_auth.clone())
    }

    /// Returns a shared [`HomeFeedResolver`] retaining its in-memory TTL cache across navigations.
    pub fn ensure_home_resolver(&mut self) -> Result<Arc<HomeFeedResolver>, PlaybackError> {
        if let Some(ref resolver) = self.home_resolver {
            return Ok(Arc::clone(resolver));
        }
        let audio_source = self.ensure_audio_source()?;
        let store = self.ensure_store()?;
        let resolver = Arc::new(HomeFeedResolver::new(
            Arc::clone(&self.http),
            audio_source,
            Some(store),
        ));
        self.home_resolver = Some(Arc::clone(&resolver));
        Ok(resolver)
    }

    /// Returns handles needed to fetch Home recommendations outside the runtime lock.
    pub fn home_feed_handles(&mut self) -> Result<HomeFeedHandles, PlaybackError> {
        let resolver = self.ensure_home_resolver()?;
        let store = self.ensure_store()?;
        let seed_track = store
            .list_recent_history(1)
            .ok()
            .and_then(|mut rows| rows.drain(..).next().map(|(track, _)| track));
        Ok((resolver, seed_track, self.youtube_auth.clone()))
    }

    /// Validates, stores, and activates YouTube Music browser cookies without logging raw values.
    pub fn set_youtube_auth_cookies(
        &mut self,
        raw_cookies: &str,
    ) -> Result<YouTubeAuthStatus, PlaybackError> {
        let session = YouTubeAuthSession::parse(raw_cookies)?;
        let store = self.ensure_store()?;
        store.save_youtube_auth_cookies(session.cookie_header())?;
        let status = session.status();
        self.youtube_auth = Some(session.clone());
        if let Some(ref provider) = self.audio_source {
            provider.set_auth_session(Some(session));
        }
        if let Some(ref search) = self.music_search_resolver {
            search.invalidate_cache();
        }
        if let Some(ref home) = self.home_resolver {
            home.invalidate_cache();
        }
        if let Some(ref album) = self.album_resolver {
            album.invalidate_cache();
        }
        Ok(status)
    }

    /// Clears persisted YouTube Music cookies and returns immediately to anonymous mode.
    pub fn clear_youtube_auth_cookies(&mut self) -> Result<YouTubeAuthStatus, PlaybackError> {
        let store = self.ensure_store()?;
        store.clear_youtube_auth_cookies()?;
        self.youtube_auth = None;
        if let Some(ref provider) = self.audio_source {
            provider.set_auth_session(None);
        }
        if let Some(ref search) = self.music_search_resolver {
            search.invalidate_cache();
        }
        if let Some(ref home) = self.home_resolver {
            home.invalidate_cache();
        }
        if let Some(ref album) = self.album_resolver {
            album.invalidate_cache();
        }
        Ok(signed_out_auth_status())
    }

    /// Returns the current safe, non-secret YouTube Music authentication status.
    pub fn get_youtube_auth_status(&self) -> YouTubeAuthStatus {
        self.youtube_auth
            .as_ref()
            .map_or_else(signed_out_auth_status, YouTubeAuthSession::status)
    }

    /// Returns a shared [`MusicGenresResolver`] retaining its in-memory TTL cache across navigations.
    pub fn ensure_genres_resolver(&mut self) -> Result<Arc<MusicGenresResolver>, PlaybackError> {
        if let Some(ref resolver) = self.genres_resolver {
            return Ok(Arc::clone(resolver));
        }
        let audio_source = self.ensure_audio_source()?;
        let resolver = Arc::new(MusicGenresResolver::new(
            Arc::clone(&self.http),
            audio_source,
        ));
        self.genres_resolver = Some(Arc::clone(&resolver));
        Ok(resolver)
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

    /// Records a playback history entry for `track` and refreshes offline LRU access time.
    pub fn record_play(
        &mut self,
        track: &Track,
        played_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let store = self.ensure_store()?;
        store.record_playback(track, played_at_epoch_ms)?;
        let _ = store.touch_download_last_played(&track.id, played_at_epoch_ms);
        Ok(())
    }

    /// Lists up to `limit` most recently played tracks.
    pub fn list_recent_history(&mut self, limit: u32) -> Result<Vec<Track>, PlaybackError> {
        let store = self.ensure_store()?;
        let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
        let entries = store.list_recent_history(limit_usize)?;
        Ok(entries.into_iter().map(|(track, _)| track).collect())
    }

    /// Deletes cached lyrics entries older than their TTL relative to `now_epoch_ms`.
    pub fn clear_expired_lyrics_cache(&mut self, now_epoch_ms: u64) -> Result<u64, PlaybackError> {
        let store = self.ensure_store()?;
        store.clear_expired_lyrics_cache(now_epoch_ms)
    }

    /// Returns the persisted lyrics synchronization offset in milliseconds (`-1500..=1500`).
    pub fn get_lyrics_offset_ms(&mut self) -> Result<i32, PlaybackError> {
        let store = self.ensure_store()?;
        store.get_lyrics_offset_ms()
    }

    /// Clamps and persists the lyrics synchronization offset in milliseconds (`-1500..=1500`).
    pub fn set_lyrics_offset_ms(&mut self, offset_ms: i32) -> Result<i32, PlaybackError> {
        let store = self.ensure_store()?;
        store.set_lyrics_offset_ms(offset_ms)
    }

    /// Sets whether autoplay radio suggestions are enabled and persists it in preferences.
    pub fn set_autoplay_enabled(&mut self, enabled: bool) -> bool {
        self.autoplay_enabled = enabled;
        self.preferences.autoplay_enabled = enabled;
        if let Some(ref store) = self.store {
            let _ = store.save_app_preferences(&self.preferences);
        }
        self.autoplay_enabled
    }

    /// Returns whether autoplay radio suggestions are currently enabled.
    pub fn is_autoplay_enabled(&self) -> bool {
        self.autoplay_enabled
    }

    /// Loads persisted [`AppPreferences`] from SQLite (synchronizing in-memory runtime state).
    pub fn get_app_preferences(&mut self) -> Result<AppPreferences, PlaybackError> {
        let store = self.ensure_store()?;
        let loaded = store.load_app_preferences()?;
        self.preferences = loaded.clone();
        self.autoplay_enabled = loaded.autoplay_enabled;
        Ok(loaded)
    }

    /// Sanitizes, persists, and activates updated [`AppPreferences`].
    pub fn set_app_preferences(
        &mut self,
        prefs: &AppPreferences,
    ) -> Result<AppPreferences, PlaybackError> {
        let store = self.ensure_store()?;
        let prev_order = self.preferences.lyrics_provider_order.clone();
        let prev_disabled = self.preferences.disabled_lyrics_providers.clone();
        let prev_prefer_wbw = self.preferences.prefer_word_by_word;
        let prev_wifi = self.preferences.audio_quality_wifi;
        let prev_cell = self.preferences.audio_quality_cellular;

        let saved = store.save_app_preferences(prefs)?;
        self.autoplay_enabled = saved.autoplay_enabled;
        self.preferences = saved.clone();

        if saved.lyrics_provider_order != prev_order
            || saved.disabled_lyrics_providers != prev_disabled
            || saved.prefer_word_by_word != prev_prefer_wbw
        {
            let _ = store.clear_cache(CacheClearScope::Lyrics);
            self.lyrics_provider = Some(build_lyrics_provider_with_preferences(
                &self.http, store, &saved,
            ));
        }
        if saved.audio_quality_wifi != prev_wifi || saved.audio_quality_cellular != prev_cell {
            if let Some(ref provider) = self.audio_source {
                provider.clear_stream_cache();
            }
        }
        Ok(saved)
    }

    /// Persists the current [`AudioQueue`] and scalar `position_ms` into SQLite `queue_state`.
    pub fn save_queue_snapshot(
        &mut self,
        position_ms: u64,
        now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let queue = self.engine.queue().clone();
        let store = self.ensure_store()?;
        store.save_queue_snapshot(&queue, position_ms, now_epoch_ms)
    }

    /// Updates only the scalar `position_ms` column in `queue_state` without rewriting queue JSON.
    pub fn update_queue_position_ms(
        &mut self,
        position_ms: u64,
        now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let store = self.ensure_store()?;
        store.update_queue_position_ms(position_ms, now_epoch_ms)
    }

    /// Restores the last persisted [`QueueSnapshot`] from SQLite and loads it into the engine.
    pub fn restore_queue_snapshot(&mut self) -> Result<Option<QueueSnapshot>, PlaybackError> {
        let store = self.ensure_store()?;
        let Some(snapshot) = store.load_queue_snapshot()? else {
            return Ok(None);
        };
        if !snapshot.queue.items.is_empty() {
            let now_ms = self.now_ms();
            let _ = self.engine.load_queue(snapshot.queue.clone(), now_ms);
        }
        Ok(Some(snapshot))
    }

    /// Returns real cache and download storage telemetry from SQLite + disk.
    pub fn get_storage_stats(&mut self) -> Result<StorageStats, PlaybackError> {
        let store = self.ensure_store()?;
        store.get_storage_stats()
    }

    /// Clears the requested cache scope across SQLite, in-memory caches, and (for Downloads) disk.
    pub fn clear_cache(&mut self, scope: CacheClearScope) -> Result<u64, PlaybackError> {
        if matches!(scope, CacheClearScope::Downloads) {
            let store = self.ensure_store()?;
            if let Ok(items) = store.list_downloads() {
                for item in items {
                    if let Some(path) = item.file_path {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
        }
        if matches!(scope, CacheClearScope::All | CacheClearScope::StreamUrls) {
            if let Some(ref provider) = self.audio_source {
                provider.clear_stream_cache();
            }
        }
        if matches!(scope, CacheClearScope::All | CacheClearScope::HomeFeed) {
            if let Some(ref home) = self.home_resolver {
                home.invalidate_cache();
            }
            if let Some(ref album) = self.album_resolver {
                album.invalidate_cache();
            }
            if let Some(ref search) = self.music_search_resolver {
                search.invalidate_cache();
            }
        }
        let store = self.ensure_store()?;
        store.clear_cache(scope)
    }

    /// Returns any completed offline download for `track_id` alongside the active `offline_only_mode` flag.
    pub fn offline_download_lookup(
        &mut self,
        track_id: &TrackId,
    ) -> Result<(Option<DownloadedTrackInfo>, bool), PlaybackError> {
        let offline_only = self.preferences.offline_only_mode;
        let store = self.ensure_store()?;
        let info = store.get_download(track_id)?;
        Ok((info, offline_only))
    }

    /// Returns handles required to execute an offline track download outside the runtime mutex.
    pub fn download_handles(&mut self) -> Result<DownloadHandles, PlaybackError> {
        let store = self.ensure_store()?;
        let provider = self.ensure_audio_source()?;
        let dir = self
            .downloads_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("flumusic_downloads"));
        Ok((
            Arc::clone(&self.http),
            provider,
            store,
            dir,
            Arc::clone(&self.cancelled_downloads),
        ))
    }

    /// Signals cancellation for an active download of `track_id`.
    pub fn cancel_track_download(&self, track_id: &TrackId) -> bool {
        let mut guard = self
            .cancelled_downloads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(track_id.external_id.clone())
    }

    /// Deletes a downloaded track from SQLite and removes its local audio file if present.
    pub fn delete_downloaded_track(&mut self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let store = self.ensure_store()?;
        let removed_path = store.delete_download(track_id)?;
        if let Some(path) = removed_path {
            let _ = std::fs::remove_file(path);
            return Ok(true);
        }
        Ok(false)
    }

    /// Lists all tracked offline downloads.
    pub fn list_downloaded_tracks(&mut self) -> Result<Vec<DownloadedTrackInfo>, PlaybackError> {
        let store = self.ensure_store()?;
        store.list_downloads()
    }

    /// Computes a smart auto-download plan from playback frequency (`playback_history`) and
    /// LRU eviction candidates under `smart_download_limit_mb`.
    pub fn plan_smart_downloads(&mut self) -> Result<SmartDownloadPlan, PlaybackError> {
        let store = self.ensure_store()?;
        let prefs = store
            .load_app_preferences()
            .unwrap_or_else(|_| self.preferences.clone());
        let limit_bytes = u64::from(prefs.smart_download_limit_mb).saturating_mul(1024 * 1024);
        let auto_lru = store.list_auto_downloads_lru()?;
        let all_downloads = store.list_downloads()?;
        let existing_ids: HashSet<TrackId> = all_downloads
            .iter()
            .filter(|d| {
                matches!(
                    d.status,
                    DownloadStatus::Downloaded | DownloadStatus::Downloading
                )
            })
            .map(|d| d.track.id.clone())
            .collect();

        let auto_download_bytes: u64 = auto_lru.iter().map(|d| d.size_bytes).sum();
        let mut projected_bytes = auto_download_bytes;
        let mut track_ids_to_evict = Vec::new();

        for item in &auto_lru {
            if projected_bytes <= limit_bytes {
                break;
            }
            projected_bytes = projected_bytes.saturating_sub(item.size_bytes);
            track_ids_to_evict.push(item.track.id.clone());
        }

        let mut candidates_to_download = Vec::new();
        if prefs.smart_download_enabled {
            // Estimate ~4 MiB per average 3.5-min Opus/AAC track when planning candidate slots.
            const EST_TRACK_BYTES: u64 = 4 * 1024 * 1024;
            let most_played = store.list_most_played_tracks(25)?;
            let mut planned_bytes = projected_bytes;
            for (track, play_count) in most_played {
                if play_count < 2 || existing_ids.contains(&track.id) {
                    continue;
                }
                if planned_bytes.saturating_add(EST_TRACK_BYTES) > limit_bytes {
                    break;
                }
                planned_bytes = planned_bytes.saturating_add(EST_TRACK_BYTES);
                candidates_to_download.push(track);
            }
        }

        Ok(SmartDownloadPlan {
            candidates_to_download,
            track_ids_to_evict,
            auto_download_bytes,
            limit_bytes,
        })
    }

    /// Evicts least-recently-played auto-downloaded tracks until total auto-download storage
    /// fits within `smart_download_limit_mb` (never touches manual downloads).
    pub fn apply_smart_download_eviction(&mut self) -> Result<u64, PlaybackError> {
        let plan = self.plan_smart_downloads()?;
        let mut evicted_count: u64 = 0;
        for track_id in plan.track_ids_to_evict {
            if self.delete_downloaded_track(&track_id)? {
                evicted_count = evicted_count.saturating_add(1);
            }
        }
        Ok(evicted_count)
    }

    /// Records listening progress for `track` and anchors it in the radio session at `>= 60%`.
    pub fn record_track_listen_progress(&mut self, track: &Track, listened_ms: u64) -> bool {
        self.radio_session
            .record_listen_progress(track, listened_ms)
    }

    /// Penalizes an autoplay-suggested `track` and its artist when skipped before `20 s`.
    pub fn record_autoplay_skip(&mut self, track: &Track, position_ms: u64) -> bool {
        self.radio_session.record_skip(track, position_ms)
    }

    /// Returns the currently active parametric EQ profile.
    pub fn get_eq_state(&self) -> EqProfile {
        self.eq_profile.clone()
    }

    /// Updates and persists the active parametric EQ profile, pushing coefficients live to DSP.
    pub fn set_eq_profile(&mut self, profile: EqProfile) -> Result<EqProfile, PlaybackError> {
        let sanitized = profile.sanitized();
        let store = self.ensure_store()?;
        let saved = store.save_active_eq_profile(&sanitized)?;
        self.eq_handle.apply_profile(&saved);
        self.eq_profile = saved.clone();
        Ok(saved)
    }

    /// Enables or disables the active parametric EQ profile and persists the change.
    pub fn set_eq_enabled(&mut self, enabled: bool) -> Result<EqProfile, PlaybackError> {
        let mut next = self.eq_profile.clone();
        next.enabled = enabled;
        self.set_eq_profile(next)
    }

    /// Lists all factory built-in presets followed by user saved/imported EQ profiles.
    pub fn list_eq_profiles(&mut self) -> Result<Vec<EqProfile>, PlaybackError> {
        let store = self.ensure_store()?;
        let mut profiles = builtin_eq_presets();
        profiles.extend(store.list_eq_profiles()?);
        Ok(profiles)
    }

    /// Saves or updates a user EQ profile in SQLite storage.
    pub fn save_eq_profile(&mut self, profile: EqProfile) -> Result<EqProfile, PlaybackError> {
        let store = self.ensure_store()?;
        store.upsert_eq_profile(&profile, wall_clock_epoch_ms())
    }

    /// Deletes a user EQ profile by `profile_id` from SQLite storage.
    pub fn delete_eq_profile(&mut self, profile_id: &str) -> Result<bool, PlaybackError> {
        let store = self.ensure_store()?;
        store.delete_eq_profile(profile_id)
    }

    /// Parses an AutoEq / Equalizer APO text profile, saves it to SQLite, and returns it.
    pub fn import_autoeq_profile(
        &mut self,
        name: &str,
        raw_text: &str,
    ) -> Result<EqProfile, PlaybackError> {
        let parsed = parse_autoeq_text(name, raw_text)?;
        let store = self.ensure_store()?;
        store.upsert_eq_profile(&parsed, wall_clock_epoch_ms())
    }

    /// Extracts the provider, anchor video IDs, queue snapshot, and radio session state
    /// so network I/O can execute outside the runtime mutex.
    pub fn radio_anchor_context(
        &mut self,
        seed_track: &Track,
    ) -> Result<RadioAnchorContext, PlaybackError> {
        let provider = self.ensure_audio_source()?;
        if self.radio_session.seed_track().is_none() && !seed_track.id.external_id.trim().is_empty()
        {
            self.radio_session.reset_with_seed(seed_track.clone());
        }
        let anchor_ids = self
            .radio_session
            .anchor_video_ids(Some(&seed_track.id.external_id));
        let existing_queue = self.engine.queue().items.clone();
        let session_snapshot = self.radio_session.clone();
        Ok((provider, anchor_ids, existing_queue, session_snapshot))
    }

    /// Records accepted autoplay suggestions in the active radio session.
    pub fn commit_autoplay_suggestions(&mut self, tracks: &[Track]) {
        self.radio_session.record_autoplay_suggestions(tracks);
    }

    /// Returns a read-only view of the active in-memory radio session state.
    pub fn radio_session(&self) -> &RadioSessionState {
        &self.radio_session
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

    /// Returns the number of times the output backend has been opened.
    #[cfg(not(target_os = "android"))]
    pub fn backend_open_count(&self) -> u64 {
        self.engine.backend().open_count()
    }

    /// Returns the cumulative number of audio callback underruns.
    pub fn underrun_count(&self) -> u64 {
        self.engine.underrun_count()
    }

    /// Returns a cloned copy of the PCM samples captured by [`SimulatedAudioOutput`].
    #[cfg(not(target_os = "android"))]
    pub fn captured_pcm(&self) -> Vec<f32> {
        self.engine.backend().captured_pcm().to_vec()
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

    /// Replaces the queue with a single `track` and loads it into the engine.
    pub fn play_track(
        &mut self,
        track: Track,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        let seed = track.clone();
        let queue = AudioQueue::from_tracks(vec![track]);
        let state = self.load_queue(queue, now_ms)?;
        self.radio_session.reset_with_seed(seed);
        Ok(state)
    }

    /// Replaces the queue with `tracks`, selects `start_index`, and loads it into the engine.
    pub fn play_tracks(
        &mut self,
        tracks: Vec<Track>,
        start_index: u32,
        now_ms: u64,
    ) -> Result<PlaybackState, PlaybackError> {
        let idx = start_index as usize;
        if tracks.is_empty() || idx >= tracks.len() {
            return Err(PlaybackError::InvalidQueueIndex {
                requested: idx,
                queue_len: tracks.len(),
                recoverable: true,
            });
        }
        let seed = tracks.get(idx).cloned();
        let mut queue = AudioQueue::from_tracks(tracks);
        queue.select(idx)?;
        let state = self.load_queue(queue, now_ms)?;
        if let Some(seed_track) = seed {
            self.radio_session.reset_with_seed(seed_track);
        }
        Ok(state)
    }

    /// Validates `tracks` and `start_index`, loads the queue (`PlaybackStatus::Loading`), and
    /// resets the radio session seed without starting the producer worker or audio backend.
    pub fn select_queue_tracks(
        &mut self,
        tracks: Vec<Track>,
        start_index: u32,
        now_ms: u64,
    ) -> Result<AudioQueue, PlaybackError> {
        let _ = self.play_tracks(tracks, start_index, now_ms)?;
        Ok(self.current_queue())
    }

    /// Appends `track` to the end of the queue.
    pub fn add_to_queue(&mut self, track: Track, now_ms: u64) -> Result<AudioQueue, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        queue.push(track);
        let _ = self.apply_updated_queue_preserving_transport(queue, now_ms)?;
        Ok(self.current_queue())
    }

    /// Inserts `track` immediately after the current track in the queue.
    pub fn insert_next(&mut self, track: Track, now_ms: u64) -> Result<AudioQueue, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        queue.insert_next(track);
        let _ = self.apply_updated_queue_preserving_transport(queue, now_ms)?;
        Ok(self.current_queue())
    }

    /// Removes the track at `index` from the queue.
    pub fn remove_from_queue(
        &mut self,
        index: u32,
        now_ms: u64,
    ) -> Result<AudioQueue, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        let _ = queue.remove(index as usize)?;
        if queue.is_empty() {
            let _ = self.load_queue(queue, now_ms)?;
        } else {
            let _ = self.apply_updated_queue_preserving_transport(queue, now_ms)?;
        }
        Ok(self.current_queue())
    }

    /// Moves a track from `from_index` to `to_index` in the queue.
    pub fn reorder_queue(
        &mut self,
        from_index: u32,
        to_index: u32,
        now_ms: u64,
    ) -> Result<AudioQueue, PlaybackError> {
        let mut queue = self.engine.queue().clone();
        queue.reorder(from_index as usize, to_index as usize)?;
        let _ = self.apply_updated_queue_preserving_transport(queue, now_ms)?;
        Ok(self.current_queue())
    }

    /// Updates the reported output pipeline latency and emits immediately.
    pub fn update_output_latency_ms(&mut self, latency_ms: u32, now_ms: u64) -> PlaybackState {
        self.engine.update_output_latency(latency_ms, now_ms);
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        self.current_state()
    }

    /// Records a playback error, transitions to [`PlaybackStatus::Error`], and emits immediately.
    pub fn report_error(&mut self, error: PlaybackError, now_ms: u64) -> PlaybackState {
        logging::error(&format!(
            "runtime report_error variant={} detail={}",
            logging::playback_error_variant(&error),
            logging::redact_sensitive_text(&error.to_string()),
        ));
        self.engine.report_error(error, now_ms);
        let _ = self.engine.take_emitted_states();
        self.emit_current(now_ms, true);
        self.current_state()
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
        let prev_track = self.engine.queue().current_track().cloned();
        let prev_pos = self.engine.state().position_ms;
        if let Some(ref track) = prev_track {
            if prev_pos < RADIO_EARLY_SKIP_THRESHOLD_MS {
                let _ = self.radio_session.record_skip(track, prev_pos);
            }
        }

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

#[cfg(target_os = "android")]
fn create_platform_backend() -> PlatformAudioBackend {
    flumusic_core::audio::AndroidAAudioBackend::new()
}

#[cfg(not(target_os = "android"))]
fn create_platform_backend() -> PlatformAudioBackend {
    SimulatedAudioOutput::new()
}

fn build_lyrics_provider_by_key(
    http: &Arc<dyn HttpClient>,
    key: &str,
) -> Option<Arc<dyn LyricsProvider>> {
    match key {
        "unison" => Some(Arc::new(UnisonLyricsProvider::new(Arc::clone(http)))),
        "better_lyrics" => Some(Arc::new(BetterLyricsProvider::new(Arc::clone(http)))),
        "lrc_red" => Some(Arc::new(LrcRedProvider::new(Arc::clone(http)))),
        "lyrics_plus" => Some(Arc::new(LyricsPlusProvider::new(Arc::clone(http)))),
        "netease" => Some(Arc::new(NetEaseLyricsProvider::new(Arc::clone(http)))),
        "kugou" => Some(Arc::new(KuGouLyricsProvider::new(Arc::clone(http)))),
        "lrclib" => Some(Arc::new(LrclibProvider::new(Arc::clone(http)))),
        "youtube_transcript" => Some(Arc::new(YouTubeTranscriptProvider::new(Arc::clone(http)))),
        _ => None,
    }
}

fn build_lyrics_provider_with_preferences(
    http: &Arc<dyn HttpClient>,
    store: Arc<dyn MetadataSyncProvider>,
    prefs: &AppPreferences,
) -> Arc<dyn LyricsProvider> {
    let clean = prefs.sanitized();
    let disabled: HashSet<&str> = clean
        .disabled_lyrics_providers
        .iter()
        .map(String::as_str)
        .collect();

    let mut active: Vec<String> = Vec::new();
    for raw in &clean.lyrics_provider_order {
        let key = raw.trim().to_ascii_lowercase();
        if !disabled.contains(key.as_str())
            && !active.contains(&key)
            && build_lyrics_provider_by_key(http, &key).is_some()
        {
            active.push(key);
        }
    }

    if active.is_empty() {
        return Arc::new(
            CompositeLyricsProvider::new_parallel_waves(
                vec![vec![Arc::new(LrclibProvider::new(Arc::clone(http)))]],
                store,
            )
            .with_prefer_word_by_word(clean.prefer_word_by_word),
        );
    }

    let is_default_order = disabled.is_empty()
        && active.len() == flumusic_core::domain::DEFAULT_LYRICS_PROVIDER_ORDER.len()
        && active
            .iter()
            .zip(flumusic_core::domain::DEFAULT_LYRICS_PROVIDER_ORDER.iter())
            .all(|(a, b)| a == b);

    if is_default_order {
        let wave1 = vec![
            Arc::new(UnisonLyricsProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>,
            Arc::new(BetterLyricsProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>,
            Arc::new(LrcRedProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>,
            Arc::new(LyricsPlusProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>,
        ];
        let wave2 = vec![
            Arc::new(NetEaseLyricsProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>,
            Arc::new(KuGouLyricsProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>,
        ];
        let wave3 =
            vec![Arc::new(LrclibProvider::new(Arc::clone(http))) as Arc<dyn LyricsProvider>];
        let wave4 =
            vec![Arc::new(YouTubeTranscriptProvider::new(Arc::clone(http)))
                as Arc<dyn LyricsProvider>];
        return Arc::new(
            CompositeLyricsProvider::new_parallel_waves(vec![wave1, wave2, wave3, wave4], store)
                .with_prefer_word_by_word(clean.prefer_word_by_word),
        );
    }

    let waves: Vec<Vec<Arc<dyn LyricsProvider>>> = active
        .iter()
        .filter_map(|key| build_lyrics_provider_by_key(http, key).map(|p| vec![p]))
        .collect();

    Arc::new(
        CompositeLyricsProvider::new_parallel_waves(waves, store)
            .with_prefer_word_by_word(clean.prefer_word_by_word),
    )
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

/// Thread-safe handle wrapping [`FfiRuntime`] that coordinates the dedicated gapless
/// producer worker without ever holding the mutex across network I/O or audio decoding.
#[derive(Clone)]
pub struct RuntimeHandle(Arc<Mutex<FfiRuntime>>);

impl RuntimeHandle {
    /// Creates a new handle owning `runtime`.
    pub fn new(runtime: FfiRuntime) -> Self {
        Self(Arc::new(Mutex::new(runtime)))
    }

    /// Returns a handle to the global process-wide runtime.
    pub fn global() -> &'static Self {
        crate::logger::ensure_initialized();
        static RUNTIME: OnceLock<RuntimeHandle> = OnceLock::new();
        RUNTIME.get_or_init(|| RuntimeHandle::new(FfiRuntime::new()))
    }

    /// Runs `f` with exclusive access to the inner [`FfiRuntime`].
    pub fn with<R, F>(&self, f: F) -> Result<R, RuntimeLockError>
    where
        F: FnOnce(&mut FfiRuntime) -> R,
    {
        let mut guard = self.0.lock().map_err(|_| RuntimeLockError::Poisoned)?;
        Ok(f(&mut guard))
    }

    /// Runs a fallible operation `f` against the inner [`FfiRuntime`].
    pub fn with_result<R, F>(&self, f: F) -> Result<R, PlaybackError>
    where
        F: FnOnce(&mut FfiRuntime) -> Result<R, PlaybackError>,
    {
        self.with(f).map_err(PlaybackError::from)?
    }

    /// Cancels and joins any active producer worker **outside** the runtime mutex.
    pub fn stop_producer(&self) -> Result<(), PlaybackError> {
        let old_worker = self.with(FfiRuntime::cancel_worker)?;
        if let Some(handle) = old_worker {
            let _ = handle.join();
        }
        Ok(())
    }

    /// Cancels any previous producer worker, joins it outside the lock, and spawns a new
    /// dedicated `"flumusic-audio-producer"` thread starting at `start_position_ms`.
    pub fn start_producer(&self, start_position_ms: u64) -> Result<(), PlaybackError> {
        self.stop_producer()?;

        let (epoch, worker_epoch, maybe_track, audio_source, decoder_factory) =
            self.with_result(|rt| {
                let epoch = rt.worker_epoch.load(Ordering::SeqCst);
                let worker_epoch = Arc::clone(&rt.worker_epoch);
                let track = rt.engine.queue().current_track().cloned();
                let source = rt.ensure_audio_source()?;
                let factory = Arc::clone(&rt.decoder_factory);
                Ok((epoch, worker_epoch, track, source, factory))
            })?;

        let Some(track) = maybe_track else {
            return Ok(());
        };

        let handle_clone = self.clone();
        let join_handle = thread::Builder::new()
            .name("flumusic-audio-producer".to_string())
            .spawn(move || {
                run_producer_worker(
                    handle_clone,
                    worker_epoch,
                    epoch,
                    track,
                    audio_source,
                    decoder_factory,
                    start_position_ms,
                );
            })
            .map_err(|err| PlaybackError::InternalInvariantViolation {
                detail: format!("failed to spawn audio producer thread: {err}"),
                recoverable: true,
            })?;

        let stale_worker = self.with(|rt| {
            if rt.worker_epoch.load(Ordering::SeqCst) == epoch {
                rt.worker_handle = Some(join_handle);
                None
            } else {
                Some(join_handle)
            }
        })?;

        if let Some(stale) = stale_worker {
            let _ = stale.join();
        }

        Ok(())
    }

    /// Replaces the queue with `track` and starts the producer worker.
    pub fn play_track(&self, track: Track) -> Result<PlaybackState, PlaybackError> {
        self.stop_producer()?;
        let state = self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.play_track(track, now_ms)
        })?;
        self.start_producer(0)?;
        Ok(state)
    }

    /// Replaces the queue with `tracks` starting at `start_index` and starts the producer worker.
    pub fn play_tracks(
        &self,
        tracks: Vec<Track>,
        start_index: u32,
    ) -> Result<PlaybackState, PlaybackError> {
        self.stop_producer()?;
        let state = self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.play_tracks(tracks, start_index, now_ms)
        })?;
        self.start_producer(0)?;
        Ok(state)
    }

    /// Stops any active producer worker and updates the queue and radio seed without starting
    /// the producer worker or opening the audio backend.
    pub fn select_queue_tracks(
        &self,
        tracks: Vec<Track>,
        start_index: u32,
    ) -> Result<AudioQueue, PlaybackError> {
        self.stop_producer()?;
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.select_queue_tracks(tracks, start_index, now_ms)
        })
    }

    /// Starts or resumes playback of the current queue track via the producer worker.
    pub fn play(&self) -> Result<PlaybackState, PlaybackError> {
        let (state, resume_pos_ms) = self.with_result(|rt| {
            let now_ms = rt.now_ms();
            let prev_status = rt.engine.state().status;
            let resume_pos_ms = if prev_status == PlaybackStatus::Paused {
                rt.engine.state().position_ms
            } else {
                0
            };
            let state = rt.play(now_ms)?;
            Ok((state, resume_pos_ms))
        })?;
        self.start_producer(resume_pos_ms)?;
        Ok(state)
    }

    /// Stops/joins the producer worker outside the lock and pauses playback.
    pub fn pause(&self) -> Result<PlaybackState, PlaybackError> {
        self.stop_producer()?;
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.pause(now_ms)
        })
    }

    /// Advances to the next track and restarts the producer worker if playback was active.
    pub fn next(&self) -> Result<PlaybackState, PlaybackError> {
        self.stop_producer()?;
        let (state, should_start) = self.with_result(|rt| {
            let now_ms = rt.now_ms();
            let was_playing = rt.engine.state().status == PlaybackStatus::Playing;
            let state = rt.next(now_ms)?;
            let should_start = was_playing && state.current_track.is_some();
            Ok((state, should_start))
        })?;
        if should_start {
            self.start_producer(0)?;
        }
        Ok(state)
    }

    /// Moves to the previous track and restarts the producer worker if playback was active.
    pub fn previous(&self) -> Result<PlaybackState, PlaybackError> {
        self.stop_producer()?;
        let (state, should_start) = self.with_result(|rt| {
            let now_ms = rt.now_ms();
            let was_playing = rt.engine.state().status == PlaybackStatus::Playing;
            let state = rt.previous(now_ms)?;
            let should_start = was_playing && state.current_track.is_some();
            Ok((state, should_start))
        })?;
        if should_start {
            self.start_producer(0)?;
        }
        Ok(state)
    }

    /// Flushes buffered audio and seeks to `position_ms`, restarting the producer worker if playing.
    pub fn seek(&self, position_ms: u64) -> Result<PlaybackState, PlaybackError> {
        self.stop_producer()?;
        let (state, should_restart) = self.with_result(|rt| {
            let now_ms = rt.now_ms();
            let is_playing = rt.engine.state().status == PlaybackStatus::Playing;
            let state = rt.seek(position_ms, now_ms)?;
            Ok((state, is_playing))
        })?;
        if should_restart {
            self.start_producer(state.position_ms)?;
        }
        Ok(state)
    }

    /// Appends `track` to the queue.
    pub fn add_to_queue(&self, track: Track) -> Result<AudioQueue, PlaybackError> {
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.add_to_queue(track, now_ms)
        })
    }

    /// Inserts `track` immediately after the current track in the queue.
    pub fn insert_next(&self, track: Track) -> Result<AudioQueue, PlaybackError> {
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.insert_next(track, now_ms)
        })
    }

    /// Removes the track at `index` from the queue.
    pub fn remove_from_queue(&self, index: u32) -> Result<AudioQueue, PlaybackError> {
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.remove_from_queue(index, now_ms)
        })
    }

    /// Moves a track from `from_index` to `to_index` in the queue.
    pub fn reorder_queue(
        &self,
        from_index: u32,
        to_index: u32,
    ) -> Result<AudioQueue, PlaybackError> {
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            rt.reorder_queue(from_index, to_index, now_ms)
        })
    }

    /// Updates the reported output pipeline latency in milliseconds.
    pub fn update_output_latency_ms(
        &self,
        latency_ms: u32,
    ) -> Result<PlaybackState, PlaybackError> {
        self.with_result(|rt| {
            let now_ms = rt.now_ms();
            Ok(rt.update_output_latency_ms(latency_ms, now_ms))
        })
    }
}

fn report_worker_error(
    handle: &RuntimeHandle,
    worker_epoch: &AtomicU64,
    epoch: u64,
    error: PlaybackError,
) {
    if worker_epoch.load(Ordering::SeqCst) != epoch {
        return;
    }
    logging::error(&format!(
        "worker PlaybackError variant={} detail={}",
        logging::playback_error_variant(&error),
        logging::redact_sensitive_text(&error.to_string()),
    ));
    let _ = handle.with(|rt| {
        if rt.worker_epoch.load(Ordering::SeqCst) == epoch {
            let now_ms = rt.now_ms();
            let _ = rt.report_error(error, now_ms);
        }
    });
}

fn preload_gapless_track(
    handle: &RuntimeHandle,
    worker_epoch: &AtomicU64,
    epoch: u64,
    audio_source: &Arc<dyn AudioSourceProvider>,
    decoder_factory: &Arc<dyn DecoderFactory>,
    next_track: &Track,
) -> Result<(), PlaybackError> {
    let next_source = audio_source.resolve_stream(&next_track.id)?;
    if worker_epoch.load(Ordering::SeqCst) != epoch {
        return Ok(());
    }

    let mut next_decoder = decoder_factory.open(&next_source, Some(Arc::clone(audio_source)))?;
    let mut next_pcm: Vec<f32> = Vec::new();
    let mut chunk: Vec<f32> = Vec::new();

    while next_pcm.len() < MAX_GAPLESS_PRELOAD_SAMPLES {
        if worker_epoch.load(Ordering::SeqCst) != epoch {
            return Ok(());
        }
        match next_decoder.next_pcm_chunk(&mut chunk)? {
            true => {
                let remaining_cap = MAX_GAPLESS_PRELOAD_SAMPLES.saturating_sub(next_pcm.len());
                let to_copy = chunk.len().min(remaining_cap);
                if let Some(slice) = chunk.get(..to_copy) {
                    next_pcm.extend_from_slice(slice);
                }
            }
            false => break,
        }
    }

    if worker_epoch.load(Ordering::SeqCst) != epoch {
        return Ok(());
    }

    handle.with_result(|rt| {
        if rt.worker_epoch.load(Ordering::SeqCst) != epoch {
            return Ok(());
        }
        rt.engine.stage_gapless_next(next_source, next_pcm)
    })
}

fn run_producer_worker(
    handle: RuntimeHandle,
    worker_epoch: Arc<AtomicU64>,
    epoch: u64,
    track: Track,
    audio_source: Arc<dyn AudioSourceProvider>,
    decoder_factory: Arc<dyn DecoderFactory>,
    start_position_ms: u64,
) {
    let is_cancelled = || worker_epoch.load(Ordering::SeqCst) != epoch;

    if is_cancelled() {
        return;
    }

    let marked_buffering = handle.with(|rt| {
        if rt.worker_epoch.load(Ordering::SeqCst) != epoch {
            return false;
        }
        let status = rt.engine.state().status;
        if !matches!(status, PlaybackStatus::Loading | PlaybackStatus::Buffering) {
            let now_ms = rt.now_ms();
            rt.engine.set_buffering(now_ms);
            let _ = rt.engine.take_emitted_states();
            rt.emit_current(now_ms, true);
        }
        true
    });
    if !matches!(marked_buffering, Ok(true)) {
        return;
    }

    let mut source = match audio_source.resolve_stream(&track.id) {
        Ok(src) => src,
        Err(err) => {
            report_worker_error(&handle, &worker_epoch, epoch, err);
            return;
        }
    };

    if is_cancelled() {
        return;
    }

    let mut decoder = match decoder_factory.open(&source, Some(Arc::clone(&audio_source))) {
        Ok(dec) => dec,
        Err(err) => {
            let fallback_result = if matches!(err, PlaybackError::RateLimited { .. }) {
                None
            } else {
                stream_winning_client(&source).map(str::to_string)
            };

            let Some(winning_client) = fallback_result else {
                report_worker_error(&handle, &worker_epoch, epoch, err);
                return;
            };

            logging::warn(&format!(
                "worker decoder_open_failed winning_client={winning_client} variant={} action=re_resolve_excluding",
                logging::playback_error_variant(&err),
            ));

            if is_cancelled() {
                return;
            }

            let fallback_source = match audio_source
                .resolve_stream_excluding(&track.id, &[winning_client.as_str()])
            {
                Ok(src) => src,
                Err(resolve_err) => {
                    report_worker_error(&handle, &worker_epoch, epoch, resolve_err);
                    return;
                }
            };

            if is_cancelled() {
                return;
            }

            match decoder_factory.open(&fallback_source, Some(Arc::clone(&audio_source))) {
                Ok(dec) => {
                    source = fallback_source;
                    dec
                }
                Err(fallback_err) => {
                    report_worker_error(&handle, &worker_epoch, epoch, fallback_err);
                    return;
                }
            }
        }
    };

    if start_position_ms > 0 {
        if let Err(err) = decoder.seek_ms(start_position_ms) {
            report_worker_error(&handle, &worker_epoch, epoch, err);
            return;
        }
    }

    let mut prebuffer: Vec<f32> = Vec::with_capacity(INITIAL_PREBUFFER_SAMPLES);
    let mut chunk: Vec<f32> = Vec::new();
    let mut eof = false;

    while prebuffer.len() < INITIAL_PREBUFFER_SAMPLES {
        if is_cancelled() {
            return;
        }
        match decoder.next_pcm_chunk(&mut chunk) {
            Ok(true) => {
                if !chunk.is_empty() {
                    prebuffer.extend_from_slice(&chunk);
                }
            }
            Ok(false) => {
                eof = true;
                break;
            }
            Err(err) => {
                report_worker_error(&handle, &worker_epoch, epoch, err);
                return;
            }
        }
    }

    if is_cancelled() {
        return;
    }

    let start_result = handle.with(|rt| {
        if rt.worker_epoch.load(Ordering::SeqCst) != epoch {
            return None;
        }
        let now_ms = rt.now_ms();
        match rt.engine.start_playback_with_prebuffer(
            source,
            &mut prebuffer,
            start_position_ms,
            now_ms,
        ) {
            Ok(pushed) => {
                let _ = rt.engine.take_emitted_states();
                rt.emit_current(now_ms, true);
                Some(Ok(pushed))
            }
            Err(err) => {
                let _ = rt.engine.take_emitted_states();
                rt.emit_current(now_ms, true);
                Some(Err(err))
            }
        }
    });

    let pushed_prebuffer = match start_result {
        Ok(Some(Ok(pushed))) => pushed,
        Ok(Some(Err(_))) | Ok(None) | Err(_) => return,
    };

    chunk.clear();
    if pushed_prebuffer < prebuffer.len() {
        if let Some(remaining) = prebuffer.get(pushed_prebuffer..) {
            chunk.extend_from_slice(remaining);
        }
    }
    let mut preloaded_track_id: Option<TrackId> = None;

    loop {
        if is_cancelled() {
            return;
        }

        if chunk.is_empty() && !eof {
            match decoder.next_pcm_chunk(&mut chunk) {
                Ok(true) => {}
                Ok(false) => {
                    eof = true;
                    chunk.clear();
                }
                Err(err) => {
                    report_worker_error(&handle, &worker_epoch, epoch, err);
                    return;
                }
            }
        }

        if !chunk.is_empty() {
            let mut offset = 0usize;
            while offset < chunk.len() {
                if is_cancelled() {
                    return;
                }

                let step = handle.with(|rt| {
                    if rt.worker_epoch.load(Ordering::SeqCst) != epoch {
                        return None;
                    }
                    let pushed = match chunk.get_mut(offset..) {
                        Some(slice) => rt.engine.push_decoded_pcm(slice),
                        None => 0,
                    };
                    #[cfg(target_os = "android")]
                    {
                        let now_ms = rt.now_ms();
                        if let Err(err) = rt.pump_output(now_ms) {
                            logging::error(&format!(
                                "worker pump_output failed variant={} detail={}",
                                logging::playback_error_variant(&err),
                                logging::redact_sensitive_text(&err.to_string()),
                            ));
                            return None;
                        }
                    }
                    let next_candidate = rt.engine.should_trigger_gapless_preload().cloned();
                    Some((pushed, next_candidate))
                });

                let Ok(Some((pushed, next_candidate))) = step else {
                    return;
                };
                offset = offset.saturating_add(pushed);

                if let Some(next_track) = next_candidate {
                    if preloaded_track_id.as_ref() != Some(&next_track.id) {
                        preloaded_track_id = Some(next_track.id.clone());
                        if let Err(err) = preload_gapless_track(
                            &handle,
                            &worker_epoch,
                            epoch,
                            &audio_source,
                            &decoder_factory,
                            &next_track,
                        ) {
                            report_worker_error(&handle, &worker_epoch, epoch, err);
                            return;
                        }
                    }
                }

                if offset < chunk.len() {
                    thread::sleep(Duration::from_millis(5));
                }
            }
            chunk.clear();
            continue;
        }

        // Current track reached EOF: check gapless preload and pump output on Android.
        let poll = handle.with(|rt| {
            if rt.worker_epoch.load(Ordering::SeqCst) != epoch {
                return None;
            }
            #[cfg(target_os = "android")]
            {
                let now_ms = rt.now_ms();
                if let Err(err) = rt.pump_output(now_ms) {
                    logging::error(&format!(
                        "worker eof pump_output failed variant={} detail={}",
                        logging::playback_error_variant(&err),
                        logging::redact_sensitive_text(&err.to_string()),
                    ));
                    return None;
                }
            }
            let status = rt.engine.state().status;
            let has_next = rt.engine.queue().peek_next().is_some();
            let next_candidate = rt.engine.should_trigger_gapless_preload().cloned();
            Some((status, has_next, next_candidate))
        });

        let Ok(Some((status, has_next, next_candidate))) = poll else {
            return;
        };

        if let Some(next_track) = next_candidate {
            if preloaded_track_id.as_ref() != Some(&next_track.id) {
                preloaded_track_id = Some(next_track.id.clone());
                if let Err(err) = preload_gapless_track(
                    &handle,
                    &worker_epoch,
                    epoch,
                    &audio_source,
                    &decoder_factory,
                    &next_track,
                ) {
                    report_worker_error(&handle, &worker_epoch, epoch, err);
                    return;
                }
            }
        }

        #[cfg(not(target_os = "android"))]
        {
            if status != PlaybackStatus::Playing || !has_next || preloaded_track_id.is_some() {
                return;
            }
        }
        #[cfg(target_os = "android")]
        {
            let _ = (has_next, &preloaded_track_id);
            if status != PlaybackStatus::Playing {
                return;
            }
        }

        thread::sleep(Duration::from_millis(5));
    }
}

/// Runs `f` with exclusive access to the global [`FfiRuntime`].
pub fn with_runtime<R, F>(f: F) -> Result<R, RuntimeLockError>
where
    F: FnOnce(&mut FfiRuntime) -> R,
{
    RuntimeHandle::global().with(f)
}

/// Runs a fallible operation `f` against the global [`FfiRuntime`].
pub fn with_runtime_result<R, F>(f: F) -> Result<R, PlaybackError>
where
    F: FnOnce(&mut FfiRuntime) -> Result<R, PlaybackError>,
{
    RuntimeHandle::global().with_result(f)
}
