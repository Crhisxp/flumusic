use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};

use crate::domain::{
    AudioCodec, AudioQuality, PlaybackError, PlaybackErrorCode, ProviderId, SearchResult,
    StreamSource, Track, TrackId,
};
use crate::logging;
use crate::providers::http::{
    is_internal_stream_header, set_stream_ip_mode, set_stream_winning_client, stream_ip_mode,
    stream_winning_client, HttpClient, HttpRequest, HttpResponse, IpMode,
};

/// Default TTL (10 minutes) for per-track temporary InnerTube client blacklist entries.
pub const DEFAULT_CLIENT_BLACKLIST_TTL_MS: u64 = 10 * 60 * 1_000;

/// Maximum number of resolved `StreamSource` URLs retained in memory.
pub const MAX_STREAM_CACHE_ENTRIES: usize = 64;

use super::auth::{YouTubeAuthSession, YOUTUBE_MUSIC_ORIGIN};
use super::innertube::{
    build_innertube_request_with_options, build_player_payload_with_locale,
    build_search_payload_with_locale, build_visitor_id_payload, extract_expire_epoch_ms,
    extract_http_error_summary, normalize_gl, normalize_hl, parse_hls_audio_playlist_url,
    parse_player_response_with_options, parse_search_response, parse_sw_js_data_visitor_data,
    parse_visitor_id_response, InnerTubeClient, PlayerResponseDiagnostics, StreamSelectOptions,
    DEFAULT_VISITOR_DATA_TTL_MS, INNERTUBE_BASE_URL, INNERTUBE_CASCADE, INNERTUBE_PLAYER_PATH,
    INNERTUBE_SEARCH_PATH, INNERTUBE_VISITOR_ID_PATH, VISIONOS_HLS_CLIENT_NAME,
    YOUTUBE_SW_JS_DATA_PATH,
};
use super::radio::{
    build_music_next_payload, build_music_next_request, parse_music_next_candidates,
    resolve_autoplay_atv_counterpart, RadioCandidate, YOUTUBE_MUSIC_BASE_URL,
};
use super::resilience::{
    is_stream_usable, rate_limited_error, retry_with_backoff, send_with_backoff, Clock,
    DefaultJitter, JitterStrategy, ResolutionLimiter, Sleeper, StdSleeper, SystemClock,
    MAX_CONCURRENT_RESOLUTIONS,
};
use super::{AudioSourceProvider, PoTokenProvider};

/// Optional session credentials/tokens attached to YouTube InnerTube requests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct YouTubeSessionConfig {
    pub po_token: Option<String>,
    pub cookie: Option<String>,
}

#[derive(Debug, Clone)]
struct CachedVisitorData {
    value: String,
    expires_at_epoch_ms: u64,
}

struct InFlightSlot {
    outcome: Mutex<Option<Result<StreamSource, PlaybackError>>>,
    cvar: Condvar,
}

impl InFlightSlot {
    fn new() -> Self {
        Self {
            outcome: Mutex::new(None),
            cvar: Condvar::new(),
        }
    }

    fn wait(&self) -> Result<StreamSource, PlaybackError> {
        let mut guard = self
            .outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while guard.is_none() {
            guard = self
                .cvar
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        guard.clone().unwrap_or_else(|| {
            Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "in-flight stream resolution cancelled".to_string(),
                recoverable: true,
            })
        })
    }

    fn complete(&self, result: Result<StreamSource, PlaybackError>) {
        let mut guard = self
            .outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            *guard = Some(result);
            self.cvar.notify_all();
        }
    }
}

struct InFlightCleanupGuard<'a> {
    map: &'a Mutex<HashMap<(String, bool), Arc<InFlightSlot>>>,
    key: (String, bool),
    slot: Arc<InFlightSlot>,
    completed: bool,
}

impl<'a> InFlightCleanupGuard<'a> {
    fn complete(mut self, result: &Result<StreamSource, PlaybackError>) {
        {
            let mut guard = self
                .map
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard
                .get(&self.key)
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.slot))
            {
                guard.remove(&self.key);
            }
        }
        self.slot.complete(result.clone());
        self.completed = true;
    }
}

impl Drop for InFlightCleanupGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            {
                let mut guard = self
                    .map
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if guard
                    .get(&self.key)
                    .is_some_and(|existing| Arc::ptr_eq(existing, &self.slot))
                {
                    guard.remove(&self.key);
                }
            }
            self.slot.complete(Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "in-flight stream resolution aborted".to_string(),
                recoverable: true,
            }));
        }
    }
}

enum CascadeAttempt {
    Resolved(StreamSource),
    Failed {
        last_error: PlaybackError,
        saw_antibot_on_auto: bool,
    },
}

/// YouTube InnerTube implementation of `AudioSourceProvider` with client cascade,
/// optional `visitorData` & PO token injection, IPv6 -> IPv4 fallback, backoff,
/// expiry checks, and single reactive stream renewal.
pub struct YouTubeAudioSourceProvider {
    http: Arc<dyn HttpClient>,
    po_token_provider: Option<Arc<dyn PoTokenProvider>>,
    session_config: YouTubeSessionConfig,
    base_url: String,
    music_base_url: String,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    jitter: Arc<dyn JitterStrategy>,
    limiter: ResolutionLimiter,
    visitor_data_cache: Mutex<Option<CachedVisitorData>>,
    visitor_data_ttl_ms: u64,
    visitor_data_fetch_enabled: bool,
    client_blacklist: Mutex<HashMap<String, HashMap<String, u64>>>,
    client_blacklist_ttl_ms: u64,
    last_working_client: Mutex<Option<InnerTubeClient>>,
    stream_cache: Mutex<HashMap<(String, bool), StreamSource>>,
    visionos_hls_preferred: AtomicBool,
    auth_session: RwLock<Option<YouTubeAuthSession>>,
    locale: RwLock<(String, String)>,
    resolution_generation: AtomicU64,
    in_flight: Mutex<HashMap<(String, bool), Arc<InFlightSlot>>>,
}

impl YouTubeAudioSourceProvider {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self {
            http,
            po_token_provider: None,
            session_config: YouTubeSessionConfig::default(),
            base_url: INNERTUBE_BASE_URL.to_string(),
            music_base_url: YOUTUBE_MUSIC_BASE_URL.to_string(),
            clock: Arc::new(SystemClock {}),
            sleeper: Arc::new(StdSleeper {}),
            jitter: Arc::new(DefaultJitter {}),
            limiter: ResolutionLimiter::new(MAX_CONCURRENT_RESOLUTIONS),
            visitor_data_cache: Mutex::new(None),
            visitor_data_ttl_ms: DEFAULT_VISITOR_DATA_TTL_MS,
            visitor_data_fetch_enabled: true,
            client_blacklist: Mutex::new(HashMap::new()),
            client_blacklist_ttl_ms: DEFAULT_CLIENT_BLACKLIST_TTL_MS,
            last_working_client: Mutex::new(None),
            stream_cache: Mutex::new(HashMap::new()),
            visionos_hls_preferred: AtomicBool::new(false),
            auth_session: RwLock::new(None),
            locale: RwLock::new(("en".to_string(), "US".to_string())),
            resolution_generation: AtomicU64::new(0),
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        let normalized = base_url.into().trim_end_matches('/').to_string();
        self.base_url = normalized.clone();
        self.music_base_url = normalized;
        self
    }

    pub fn with_music_base_url(mut self, music_base_url: impl Into<String>) -> Self {
        self.music_base_url = music_base_url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn with_po_token_provider(mut self, provider: Option<Arc<dyn PoTokenProvider>>) -> Self {
        self.po_token_provider = provider;
        self
    }

    pub fn with_session_config(mut self, config: YouTubeSessionConfig) -> Self {
        self.session_config = config;
        self
    }

    pub fn with_po_token(mut self, po_token: Option<String>) -> Self {
        self.session_config.po_token = po_token;
        self
    }

    pub fn with_session_cookie(mut self, cookie: Option<String>) -> Self {
        self.session_config.cookie = cookie;
        self
    }

    pub fn with_auth_session(self, session: Option<YouTubeAuthSession>) -> Self {
        self.update_auth_session(session);
        self
    }

    pub fn with_locale(self, hl: &str, gl: &str) -> Self {
        self.update_locale(hl, gl);
        self
    }

    /// Updates the dynamic YouTube Music auth session (`Cookie` + `SAPISIDHASH` + `X-Origin`)
    /// and clears cached stream URLs and `visitorData`.
    pub fn update_auth_session(&self, session: Option<YouTubeAuthSession>) {
        let mut guard = self
            .auth_session
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = session;
        drop(guard);
        self.invalidate_stream_cache();
        self.clear_visitor_data_cache();
    }

    /// Updates the dynamic `(hl, gl)` content locale and invalidates cached stream URLs.
    pub fn update_locale(&self, hl: &str, gl: &str) {
        let normalized = (normalize_hl(hl), normalize_gl(gl));
        let mut guard = self
            .locale
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *guard != normalized {
            *guard = normalized;
            drop(guard);
            self.invalidate_stream_cache();
        }
    }

    /// Returns the active `(hl, gl)` locale pair.
    pub fn current_locale(&self) -> (String, String) {
        self.locale
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn current_auth_session(&self) -> Option<YouTubeAuthSession> {
        self.auth_session
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn format_accept_language(hl: &str, gl: &str) -> String {
        if hl.eq_ignore_ascii_case("en") {
            format!("{hl}-{gl},{hl};q=0.9")
        } else {
            format!("{hl}-{gl},{hl};q=0.9,en;q=0.8")
        }
    }

    fn apply_auth_if_applicable(
        &self,
        request: &mut HttpRequest,
        origin: Option<&str>,
        auth_session: Option<&YouTubeAuthSession>,
    ) {
        if let (Some(session), Some(orig)) = (auth_session, origin) {
            let now_secs = self.clock.now_epoch_ms() / 1_000;
            session.apply_headers(request, orig, now_secs);
        }
    }

    pub fn with_visitor_data_ttl_ms(mut self, ttl_ms: u64) -> Self {
        self.visitor_data_ttl_ms = ttl_ms;
        self
    }

    pub fn with_visitor_data_fetch_enabled(mut self, enabled: bool) -> Self {
        self.visitor_data_fetch_enabled = enabled;
        self
    }

    pub fn with_client_blacklist_ttl_ms(mut self, ttl_ms: u64) -> Self {
        self.client_blacklist_ttl_ms = ttl_ms;
        self
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn with_sleeper(mut self, sleeper: Arc<dyn Sleeper>) -> Self {
        self.sleeper = sleeper;
        self
    }

    pub fn with_jitter(mut self, jitter: Arc<dyn JitterStrategy>) -> Self {
        self.jitter = jitter;
        self
    }

    pub fn with_max_concurrent_resolutions(mut self, max_concurrent: usize) -> Self {
        self.limiter = ResolutionLimiter::new(max_concurrent);
        self
    }

    /// Returns the last InnerTube client identity that resolved a stream successfully in memory.
    pub fn last_working_client(&self) -> Option<InnerTubeClient> {
        *self
            .last_working_client
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_last_working_client(&self, client: Option<InnerTubeClient>) {
        let mut guard = self
            .last_working_client
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = client;
    }

    fn has_po_token_config(&self) -> bool {
        self.po_token_provider.is_some()
            || self
                .session_config
                .po_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
    }

    fn ordered_cascade(&self, blacklisted_clients: &HashSet<String>) -> Vec<InnerTubeClient> {
        const PO_TOKEN_WEB_FALLBACK: [InnerTubeClient; 4] = [
            InnerTubeClient::WebEmbeddedPlayer,
            InnerTubeClient::WebRemix,
            InnerTubeClient::Mweb,
            InnerTubeClient::Web,
        ];

        let mut ordered = Vec::with_capacity(INNERTUBE_CASCADE.len() + PO_TOKEN_WEB_FALLBACK.len());
        if let Some(preferred) = self.last_working_client() {
            if !blacklisted_clients.contains(preferred.client_name()) {
                ordered.push(preferred);
            }
        }
        for client in INNERTUBE_CASCADE {
            if !ordered.contains(&client) && !blacklisted_clients.contains(client.client_name()) {
                ordered.push(client);
            }
        }
        if self.has_po_token_config() {
            for client in PO_TOKEN_WEB_FALLBACK {
                if !ordered.contains(&client) && !blacklisted_clients.contains(client.client_name())
                {
                    ordered.push(client);
                }
            }
        }
        ordered
    }

    /// Returns `true` when session-level `VISIONOS` HLS fallback is currently active.
    pub fn is_visionos_hls_preferred(&self) -> bool {
        self.visionos_hls_preferred.load(Ordering::Acquire)
    }

    /// Advances the cancellation generation so any superseded in-flight cascade aborts promptly.
    pub fn advance_resolution_generation(&self) -> u64 {
        self.resolution_generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Returns the active stream resolution generation counter.
    pub fn current_resolution_generation(&self) -> u64 {
        self.resolution_generation.load(Ordering::Acquire)
    }

    fn is_generation_superseded(&self, cancel_generation: Option<u64>) -> bool {
        cancel_generation.is_some_and(|expected| self.current_resolution_generation() != expected)
    }

    /// Clears all in-memory cached stream URLs (e.g. after auth cookie or region changes).
    pub fn invalidate_stream_cache(&self) {
        let mut guard = self
            .stream_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clear();
    }

    /// Removes cached stream URLs for a single track `external_id`.
    pub fn invalidate_track_stream_cache(&self, external_id: &str) {
        let mut guard = self
            .stream_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(&(external_id.to_string(), true));
        guard.remove(&(external_id.to_string(), false));
    }

    fn cached_stream(
        &self,
        track_id: &TrackId,
        prefer_opus: bool,
        blacklisted_clients: &HashSet<String>,
    ) -> Option<StreamSource> {
        let now_epoch_ms = self.clock.now_epoch_ms();
        let mut guard = self
            .stream_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (track_id.external_id.clone(), prefer_opus);
        let Some(entry) = guard.get(&key) else {
            return None;
        };
        if entry.track_id != *track_id || !is_stream_usable(entry, now_epoch_ms) {
            guard.remove(&key);
            return None;
        }
        if let Some(client_name) = stream_winning_client(entry) {
            if blacklisted_clients.contains(&client_name.to_ascii_uppercase()) {
                guard.remove(&key);
                return None;
            }
        }
        Some(entry.clone())
    }

    fn store_cached_stream(&self, source: &StreamSource, prefer_opus: bool) {
        if source.is_local {
            return;
        }
        let now_epoch_ms = self.clock.now_epoch_ms();
        let mut guard = self
            .stream_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (source.track_id.external_id.clone(), prefer_opus);
        if !guard.contains_key(&key) && guard.len() >= MAX_STREAM_CACHE_ENTRIES {
            guard.retain(|_, v| is_stream_usable(v, now_epoch_ms));
            if guard.len() >= MAX_STREAM_CACHE_ENTRIES {
                if let Some(evict_key) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.expires_at_epoch_ms.unwrap_or(0))
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&evict_key);
                }
            }
        }
        guard.insert(key, source.clone());
    }

    /// Lazily resolves and caches `visitorData` on demand (never called on the cold fast-path).
    pub fn prefetch_visitor_data(&self, ip_mode: IpMode) -> Option<String> {
        self.resolve_visitor_data(ip_mode)
    }

    /// Reuses `cached` if it matches `track_id` and has more than `STREAM_EXPIRY_MARGIN_MS`
    /// of remaining validity; otherwise resolves a fresh `StreamSource`.
    pub fn resolve_or_refresh(
        &self,
        track_id: &TrackId,
        cached: Option<&StreamSource>,
    ) -> Result<StreamSource, PlaybackError> {
        let now_epoch_ms = self.clock.now_epoch_ms();
        if let Some(source) = cached {
            if source.track_id == *track_id && is_stream_usable(source, now_epoch_ms) {
                return Ok(source.clone());
            }
        }
        self.resolve_stream(track_id)
    }

    /// Opens a media stream request (with optional HTTP `Range` header).
    ///
    /// On HTTP `403` or `410`, performs **exactly one** automatic re-resolution of the
    /// `StreamSource` and retries the request transparently. If renewal fails or the renewed
    /// stream also responds with `403`/`410`, emits `PlaybackError::StreamExpired`.
    pub fn open_stream_with_renewal(
        &self,
        source: &StreamSource,
        range_header: Option<&str>,
    ) -> Result<(HttpResponse, StreamSource), PlaybackError> {
        let initial_request = build_stream_request(source, range_header);
        let initial_response = send_with_backoff(
            self.http.as_ref(),
            &initial_request,
            &ProviderId::YouTube,
            self.sleeper.as_ref(),
            self.jitter.as_ref(),
        )?;

        if !matches!(initial_response.status, 403 | 410) {
            return Ok((initial_response, source.clone()));
        }

        self.invalidate_track_stream_cache(&source.track_id.external_id);

        let renew_result = if initial_response.status == 403 {
            if let Some(winning_client) = stream_winning_client(source) {
                self.resolve_stream_excluding(&source.track_id, &[winning_client])
            } else {
                self.resolve_stream(&source.track_id)
            }
        } else {
            self.resolve_stream(&source.track_id)
        };

        let renewed = match renew_result {
            Ok(fresh) => fresh,
            Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
            Err(_) => {
                return Err(PlaybackError::StreamExpired {
                    track_id: source.track_id.clone(),
                    recoverable: true,
                });
            }
        };

        let retry_request = build_stream_request(&renewed, range_header);
        let retry_response = match send_with_backoff(
            self.http.as_ref(),
            &retry_request,
            &ProviderId::YouTube,
            self.sleeper.as_ref(),
            self.jitter.as_ref(),
        ) {
            Ok(resp) => resp,
            Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
            Err(_) => {
                return Err(PlaybackError::StreamExpired {
                    track_id: source.track_id.clone(),
                    recoverable: true,
                });
            }
        };

        if matches!(retry_response.status, 403 | 410) {
            return Err(PlaybackError::StreamExpired {
                track_id: source.track_id.clone(),
                recoverable: true,
            });
        }

        Ok((retry_response, renewed))
    }

    fn execute_with_ip_fallback(
        &self,
        request: &HttpRequest,
    ) -> Result<(HttpResponse, IpMode), PlaybackError> {
        if request.ip_mode == IpMode::ForceIpv4 {
            let response = send_with_backoff(
                self.http.as_ref(),
                request,
                &ProviderId::YouTube,
                self.sleeper.as_ref(),
                self.jitter.as_ref(),
            )?;
            return Ok((response, IpMode::ForceIpv4));
        }

        let first = self.http.send(request);
        match first {
            Ok(response) if response.status == 429 => {
                Err(rate_limited_error(ProviderId::YouTube, &response))
            }
            Ok(response) if response.status == 403 => {
                let ipv4_request = request.clone().with_ip_mode(IpMode::ForceIpv4);
                let response = send_with_backoff(
                    self.http.as_ref(),
                    &ipv4_request,
                    &ProviderId::YouTube,
                    self.sleeper.as_ref(),
                    self.jitter.as_ref(),
                )?;
                Ok((response, IpMode::ForceIpv4))
            }
            Err(PlaybackError::NetworkUnavailable { .. }) => {
                let ipv4_request = request.clone().with_ip_mode(IpMode::ForceIpv4);
                let response = send_with_backoff(
                    self.http.as_ref(),
                    &ipv4_request,
                    &ProviderId::YouTube,
                    self.sleeper.as_ref(),
                    self.jitter.as_ref(),
                )?;
                Ok((response, IpMode::ForceIpv4))
            }
            other => {
                let response = retry_with_backoff(
                    self.http.as_ref(),
                    request,
                    &ProviderId::YouTube,
                    self.sleeper.as_ref(),
                    self.jitter.as_ref(),
                    0,
                    other,
                )?;
                Ok((response, IpMode::Auto))
            }
        }
    }

    fn fetch_po_token(&self, video_id: &str) -> Result<Option<String>, PlaybackError> {
        if let Some(provider) = &self.po_token_provider {
            match provider.fetch_po_token(video_id) {
                Ok(Some(token)) => {
                    let trimmed = token.trim();
                    if !trimmed.is_empty() {
                        return Ok(Some(trimmed.to_string()));
                    }
                }
                Ok(None) => {}
                Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
                Err(_) => {}
            }
        }
        Ok(self
            .session_config
            .po_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToString::to_string))
    }

    fn normalized_cookie(&self) -> Option<&str> {
        self.session_config
            .cookie
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
    }

    fn cached_visitor_data(&self) -> Option<String> {
        let now_epoch_ms = self.clock.now_epoch_ms();
        let guard = self
            .visitor_data_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .filter(|entry| now_epoch_ms < entry.expires_at_epoch_ms)
            .map(|entry| entry.value.clone())
    }

    fn store_visitor_data(&self, value: String) {
        let now_epoch_ms = self.clock.now_epoch_ms();
        let expires_at_epoch_ms = now_epoch_ms.saturating_add(self.visitor_data_ttl_ms);
        let mut guard = self
            .visitor_data_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(CachedVisitorData {
            value,
            expires_at_epoch_ms,
        });
    }

    fn clear_visitor_data_cache(&self) {
        let mut guard = self
            .visitor_data_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }

    fn resolve_visitor_data(&self, ip_mode: IpMode) -> Option<String> {
        if !self.visitor_data_fetch_enabled {
            return None;
        }
        if let Some(cached) = self.cached_visitor_data() {
            return Some(cached);
        }

        let cookie = self.normalized_cookie();
        let visitor_id_payload = build_visitor_id_payload(InnerTubeClient::Web);
        let visitor_id_request = build_innertube_request_with_options(
            &self.base_url,
            INNERTUBE_VISITOR_ID_PATH,
            InnerTubeClient::Web,
            visitor_id_payload,
            None,
            cookie,
        )
        .with_ip_mode(ip_mode);

        if let Ok(resp) = self.http.send(&visitor_id_request) {
            if resp.status == 200 {
                if let Some(vd) = parse_visitor_id_response(&resp.body) {
                    logging::debug("innertube visitor_data source=visitor_id status=ok");
                    self.store_visitor_data(vd.clone());
                    return Some(vd);
                }
            }
        }

        let mut sw_request =
            HttpRequest::get(format!("{}{}", self.base_url, YOUTUBE_SW_JS_DATA_PATH))
                .with_ip_mode(ip_mode)
                .with_header("User-Agent", InnerTubeClient::Web.user_agent())
                .with_header("Origin", INNERTUBE_BASE_URL)
                .with_header("Referer", format!("{INNERTUBE_BASE_URL}/"));
        if let Some(c) = cookie {
            sw_request = sw_request.with_header("Cookie", c);
        }

        if let Ok(resp) = self.http.send(&sw_request) {
            if resp.status == 200 {
                if let Some(vd) = parse_sw_js_data_visitor_data(&resp.body) {
                    logging::debug("innertube visitor_data source=sw_js_data status=ok");
                    self.store_visitor_data(vd.clone());
                    return Some(vd);
                }
            }
        }

        logging::warn("innertube visitor_data source=none action=degrade_cleanly");
        None
    }

    fn record_excluded_clients(&self, track_key: &str, excluded_clients: &[&str]) {
        if self.client_blacklist_ttl_ms == 0 || excluded_clients.is_empty() {
            return;
        }
        let now_epoch_ms = self.clock.now_epoch_ms();
        let expires_at = now_epoch_ms.saturating_add(self.client_blacklist_ttl_ms);
        let mut guard = self
            .client_blacklist
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.entry(track_key.to_string()).or_default();
        entry.retain(|_, exp| now_epoch_ms < *exp);
        for raw_client in excluded_clients {
            let normalized = raw_client.trim().to_ascii_uppercase();
            if !normalized.is_empty() {
                entry.insert(normalized, expires_at);
            }
        }
    }

    fn active_blacklisted_clients(&self, track_key: &str) -> HashSet<String> {
        let now_epoch_ms = self.clock.now_epoch_ms();
        let mut guard = self
            .client_blacklist
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = guard.get_mut(track_key) else {
            return HashSet::new();
        };
        entry.retain(|_, exp| now_epoch_ms < *exp);
        let active: HashSet<String> = entry.keys().cloned().collect();
        if entry.is_empty() {
            guard.remove(track_key);
        }
        active
    }

    fn clear_track_blacklist(&self, track_key: &str) {
        let mut guard = self
            .client_blacklist
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(track_key);
    }

    fn resolve_stream_with_blacklist(
        &self,
        track_id: &TrackId,
        blacklisted_clients: &HashSet<String>,
        prefer_opus: bool,
        allow_hls: bool,
        cancel_generation: Option<u64>,
    ) -> Result<StreamSource, PlaybackError> {
        if self.is_generation_superseded(cancel_generation) {
            return Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "stream resolution cancelled by newer request".to_string(),
                recoverable: true,
            });
        }
        // Avoid blocking the cold fast-path with `/visitor_id` or `/sw.js_data` round-trips;
        // reuse any already-cached `visitorData` and only fetch lazily on antibot IPv4 fallback.
        let visitor_data = self.cached_visitor_data();

        match self.resolve_with_cascade(
            track_id,
            visitor_data.as_deref(),
            IpMode::Auto,
            blacklisted_clients,
            prefer_opus,
            allow_hls,
            cancel_generation,
        )? {
            CascadeAttempt::Resolved(source) => Ok(source),
            CascadeAttempt::Failed {
                last_error,
                saw_antibot_on_auto,
            } => {
                if !saw_antibot_on_auto || self.is_generation_superseded(cancel_generation) {
                    return Err(last_error);
                }

                logging::warn(
                    "innertube /player cascade exhausted with antibot rejection on IpMode::Auto; retrying once with IpMode::ForceIpv4",
                );

                let retry_visitor_data =
                    visitor_data.or_else(|| self.resolve_visitor_data(IpMode::ForceIpv4));
                match self.resolve_with_cascade(
                    track_id,
                    retry_visitor_data.as_deref(),
                    IpMode::ForceIpv4,
                    blacklisted_clients,
                    prefer_opus,
                    allow_hls,
                    cancel_generation,
                )? {
                    CascadeAttempt::Resolved(source) => Ok(source),
                    CascadeAttempt::Failed { last_error, .. } => Err(last_error),
                }
            }
        }
    }

    fn resolve_visionos_hls_from_manifest(
        &self,
        track_id: &TrackId,
        hls_manifest_url: &str,
        effective_ip_mode: IpMode,
    ) -> StreamSource {
        let mut selected_uri = hls_manifest_url.to_string();
        let manifest_req = HttpRequest::get(hls_manifest_url)
            .with_ip_mode(effective_ip_mode)
            .with_header("User-Agent", InnerTubeClient::VisionOs.user_agent());

        if let Ok(resp) = self.http.send(&manifest_req) {
            if resp.status == 200 {
                if let Some(audio_playlist) = parse_hls_audio_playlist_url(&resp.body) {
                    selected_uri = audio_playlist;
                }
            }
        }

        let expires_at_epoch_ms = extract_expire_epoch_ms(&selected_uri)
            .or_else(|| extract_expire_epoch_ms(hls_manifest_url));

        let mut source = StreamSource {
            track_id: track_id.clone(),
            uri: selected_uri,
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: InnerTubeClient::VisionOs.stream_headers(),
            expires_at_epoch_ms,
            is_local: false,
        };
        set_stream_ip_mode(&mut source, effective_ip_mode);
        set_stream_winning_client(&mut source, VISIONOS_HLS_CLIENT_NAME);
        logging::info(&format!(
            "innertube /player resolved winning_client={VISIONOS_HLS_CLIENT_NAME} ip_mode={effective_ip_mode:?} codec=Aac hls_group=234 target={}",
            logging::summarize_url_for_log(&source.uri),
        ));
        source
    }

    fn try_resolve_visionos_hls(
        &self,
        track_id: &TrackId,
        visitor_data: Option<&str>,
        ip_mode: IpMode,
    ) -> Result<Option<StreamSource>, PlaybackError> {
        let video_id = &track_id.external_id;
        let (hl, gl) = self.current_locale();
        let payload = build_player_payload_with_locale(
            video_id,
            InnerTubeClient::VisionOs,
            None,
            visitor_data,
            &hl,
            &gl,
        );
        let request = build_innertube_request_with_options(
            &self.base_url,
            INNERTUBE_PLAYER_PATH,
            InnerTubeClient::VisionOs,
            payload,
            visitor_data,
            self.normalized_cookie(),
        )
        .with_header("Accept-Language", Self::format_accept_language(&hl, &gl))
        .with_ip_mode(ip_mode);

        let (response, effective_ip_mode) = match self.execute_with_ip_fallback(&request) {
            Ok(pair) => pair,
            Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
            Err(_) => return Ok(None),
        };

        if response.status == 429 {
            return Err(rate_limited_error(ProviderId::YouTube, &response));
        }
        if response.status != 200 {
            return Ok(None);
        }

        let (_, diagnostics) = parse_player_response_with_options(
            &response.body,
            track_id,
            InnerTubeClient::VisionOs,
            StreamSelectOptions::native_player(),
        );
        if diagnostics.playability_status.as_deref() != Some("OK") {
            return Ok(None);
        }
        let Some(hls_manifest_url) = diagnostics.hls_manifest_url.as_deref() else {
            return Ok(None);
        };
        Ok(Some(self.resolve_visionos_hls_from_manifest(
            track_id,
            hls_manifest_url,
            effective_ip_mode,
        )))
    }

    fn resolve_with_cascade(
        &self,
        track_id: &TrackId,
        visitor_data: Option<&str>,
        ip_mode: IpMode,
        blacklisted_clients: &HashSet<String>,
        prefer_opus: bool,
        allow_hls: bool,
        cancel_generation: Option<u64>,
    ) -> Result<CascadeAttempt, PlaybackError> {
        let video_id = &track_id.external_id;
        let cookie = self.normalized_cookie();
        let auth_session = self.current_auth_session();
        let (hl, gl) = self.current_locale();
        let accept_language = Self::format_accept_language(&hl, &gl);
        let mut active_visitor_data = visitor_data;
        let mut last_error = PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: "innertube client cascade exhausted".to_string(),
            recoverable: true,
        };
        let mut best_classified_error: Option<PlaybackError> = None;
        let mut saw_antibot_on_auto = false;
        let mut opus_fallback: Option<(
            StreamSource,
            InnerTubeClient,
            IpMode,
            PlayerResponseDiagnostics,
        )> = None;

        let mut clients = self.ordered_cascade(blacklisted_clients);
        if auth_session.is_some()
            && !clients.contains(&InnerTubeClient::WebRemix)
            && !blacklisted_clients.contains(InnerTubeClient::WebRemix.client_name())
        {
            clients.push(InnerTubeClient::WebRemix);
        }

        // When native player allows HLS and progressive VISIONOS was excluded (e.g. 403 at 1 MiB)
        // or session HLS preference is active, resolve VISIONOS HLS group "234" first.
        let visionos_hls_allowed =
            allow_hls && !blacklisted_clients.contains(VISIONOS_HLS_CLIENT_NAME);
        let should_try_visionos_hls_first = visionos_hls_allowed
            && (blacklisted_clients.contains(InnerTubeClient::VisionOs.client_name())
                || self.is_visionos_hls_preferred());

        if should_try_visionos_hls_first {
            if let Some(hls_source) =
                self.try_resolve_visionos_hls(track_id, active_visitor_data, ip_mode)?
            {
                return Ok(CascadeAttempt::Resolved(hls_source));
            }
        }

        let select_options = StreamSelectOptions { prefer_opus };

        for client in clients {
            if self.is_generation_superseded(cancel_generation) {
                logging::debug(&format!(
                    "innertube /player cancelled_by_generation client={} track_id={}",
                    client.client_name(),
                    video_id
                ));
                return Err(PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    detail: "stream resolution cancelled by newer request".to_string(),
                    recoverable: true,
                });
            }
            let po_token = if client.supports_po_token() {
                self.fetch_po_token(video_id)?
            } else {
                None
            };

            let mut retried_without_visitor_data = false;

            loop {
                logging::debug(&format!(
                    "innertube /player request client={} ip_mode={ip_mode:?} has_po_token={} has_visitor_data={} has_cookie={} has_auth_session={}",
                    client.client_name(),
                    po_token.is_some(),
                    active_visitor_data.is_some(),
                    cookie.is_some(),
                    auth_session.is_some(),
                ));

                let payload = build_player_payload_with_locale(
                    video_id,
                    client,
                    po_token.as_deref(),
                    active_visitor_data,
                    &hl,
                    &gl,
                );
                let base_url = if client == InnerTubeClient::WebRemix && auth_session.is_some() {
                    self.music_base_url.as_str()
                } else {
                    self.base_url.as_str()
                };
                let mut request = build_innertube_request_with_options(
                    base_url,
                    INNERTUBE_PLAYER_PATH,
                    client,
                    payload,
                    active_visitor_data,
                    cookie,
                )
                .with_header("Accept-Language", accept_language.as_str())
                .with_ip_mode(ip_mode);
                self.apply_auth_if_applicable(
                    &mut request,
                    client.origin_url(),
                    auth_session.as_ref(),
                );

                let (response, effective_ip_mode) = match self.execute_with_ip_fallback(&request) {
                    Ok(pair) => pair,
                    Err(err) => {
                        logging::warn(&format!(
                            "innertube /player client={} ip_mode={ip_mode:?} transport_error variant={} detail={}",
                            client.client_name(),
                            logging::playback_error_variant(&err),
                            logging::redact_sensitive_text(&err.to_string())
                        ));
                        if !matches!(err, PlaybackError::RateLimited { .. })
                            && opus_fallback.is_some()
                        {
                            last_error = err;
                            break;
                        }
                        return Err(err);
                    }
                };

                let http_error_reason = if response.status == 200 {
                    None
                } else {
                    extract_http_error_summary(&response.body)
                };

                let (parse_result, diagnostics) = if response.status == 200 {
                    parse_player_response_with_options(
                        &response.body,
                        track_id,
                        client,
                        select_options,
                    )
                } else {
                    let detail = match http_error_reason.as_deref() {
                        Some(reason) => format!(
                            "innertube /player ({}) returned HTTP {} ({reason})",
                            client.client_name(),
                            response.status
                        ),
                        None => format!(
                            "innertube /player ({}) returned HTTP {}",
                            client.client_name(),
                            response.status
                        ),
                    };
                    (
                        Err(PlaybackError::SourceResolutionFailed {
                            provider: ProviderId::YouTube,
                            detail,
                            recoverable: true,
                        }),
                        PlayerResponseDiagnostics::default(),
                    )
                };

                let playability_status =
                    diagnostics.playability_status.as_deref().unwrap_or("none");
                let playability_reason = diagnostics
                    .playability_reason
                    .as_deref()
                    .map(logging::redact_sensitive_text)
                    .or_else(|| http_error_reason.clone())
                    .unwrap_or_else(|| "none".to_string());

                logging::info(&format!(
                    "innertube /player attempt client={} ip_mode={effective_ip_mode:?} http_status={} has_visitor_data={} playability_status={} playability_reason={} direct_url_count={} cipher_count={}",
                    client.client_name(),
                    response.status,
                    active_visitor_data.is_some(),
                    playability_status,
                    playability_reason,
                    diagnostics.direct_url_count,
                    diagnostics.cipher_count,
                ));

                match response.status {
                    429 => return Err(rate_limited_error(ProviderId::YouTube, &response)),
                    400 if active_visitor_data.is_some() && !retried_without_visitor_data => {
                        logging::warn(&format!(
                            "innertube /player client={} ip_mode={effective_ip_mode:?} http_status=400 error_reason={} action=invalidate_visitor_data_and_retry_client",
                            client.client_name(),
                            playability_reason,
                        ));
                        self.clear_visitor_data_cache();
                        active_visitor_data = None;
                        retried_without_visitor_data = true;
                        continue;
                    }
                    200 => match parse_result {
                        Ok(mut source) => {
                            set_stream_ip_mode(&mut source, effective_ip_mode);
                            set_stream_winning_client(&mut source, client.client_name());

                            if !prefer_opus && source.codec == AudioCodec::Opus {
                                logging::info(&format!(
                                    "innertube /player client={} resolved opus_only action=save_fallback_and_continue",
                                    client.client_name(),
                                ));
                                if opus_fallback.is_none() {
                                    opus_fallback =
                                        Some((source, client, effective_ip_mode, diagnostics));
                                }
                                break;
                            }

                            self.set_last_working_client(Some(client));
                            log_resolved_stream(
                                &source,
                                client,
                                effective_ip_mode,
                                &diagnostics,
                                active_visitor_data.is_some(),
                            );
                            return Ok(CascadeAttempt::Resolved(source));
                        }
                        Err(err) => {
                            if client == InnerTubeClient::VisionOs
                                && visionos_hls_allowed
                                && diagnostics.playability_status.as_deref() == Some("OK")
                            {
                                if let Some(hls_url) = diagnostics.hls_manifest_url.as_deref() {
                                    let hls_source = self.resolve_visionos_hls_from_manifest(
                                        track_id,
                                        hls_url,
                                        effective_ip_mode,
                                    );
                                    return Ok(CascadeAttempt::Resolved(hls_source));
                                }
                            }
                            if effective_ip_mode == IpMode::Auto
                                && diagnostics.is_antibot_rejection()
                            {
                                saw_antibot_on_auto = true;
                            }
                            logging::warn(&format!(
                                "innertube /player skipping client={} reason={}",
                                client.client_name(),
                                logging::redact_sensitive_text(&err.to_string())
                            ));
                            update_best_classified_error(&mut best_classified_error, &err);
                            last_error = err;
                            break;
                        }
                    },
                    status => {
                        if self.last_working_client() == Some(client) {
                            self.set_last_working_client(None);
                        }
                        logging::warn(&format!(
                            "innertube /player skipping client={} ip_mode={effective_ip_mode:?} http_status={status} error_reason={} action=skip_client",
                            client.client_name(),
                            playability_reason,
                        ));
                        if let Err(err) = parse_result {
                            last_error = err;
                        }
                        break;
                    }
                }
            }
        }

        if let Some((source, client, effective_ip_mode, diagnostics)) = opus_fallback {
            self.set_last_working_client(Some(client));
            log_resolved_stream(
                &source,
                client,
                effective_ip_mode,
                &diagnostics,
                active_visitor_data.is_some(),
            );
            return Ok(CascadeAttempt::Resolved(source));
        }

        Ok(CascadeAttempt::Failed {
            last_error: best_classified_error.unwrap_or(last_error),
            saw_antibot_on_auto,
        })
    }
}

fn update_best_classified_error(slot: &mut Option<PlaybackError>, candidate: &PlaybackError) {
    let candidate_code = candidate.error_code();
    let candidate_rank = candidate_code.cascade_specificity();
    if candidate_rank == 0 || candidate_code == PlaybackErrorCode::SourceResolutionFailed {
        return;
    }
    let replace = match slot {
        None => true,
        Some(existing) => candidate_rank > existing.error_code().cascade_specificity(),
    };
    if replace {
        *slot = Some(candidate.clone());
    }
}

fn log_resolved_stream(
    source: &StreamSource,
    client: InnerTubeClient,
    effective_ip_mode: IpMode,
    diagnostics: &PlayerResponseDiagnostics,
    has_visitor_data: bool,
) {
    let url_flags = logging::inspect_stream_url_flags(&source.uri);
    let itag_str = diagnostics
        .selected_itag
        .or(url_flags.itag)
        .map_or_else(|| "none".to_string(), |v| v.to_string());
    let mime_str = diagnostics
        .selected_mime
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or("none");
    let ua_matches_client = source
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("user-agent") && v == client.user_agent());
    let has_origin_header = source
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("origin") && !v.trim().is_empty());

    logging::info(&format!(
        "innertube /player resolved winning_client={} ip_mode={effective_ip_mode:?} itag={itag_str} mime={mime_str} has_visitor_data={has_visitor_data} has_pot_param={} has_n_param={} has_sig_param={} ua_matches_client={ua_matches_client} has_origin_header={has_origin_header} target={}",
        client.client_name(),
        url_flags.has_pot_param,
        url_flags.has_n_param,
        url_flags.has_sig_param,
        logging::summarize_url_for_log(&source.uri),
    ));
}

impl AudioSourceProvider for YouTubeAudioSourceProvider {
    fn provider_id(&self) -> ProviderId {
        ProviderId::YouTube
    }

    fn search(&self, query: &str) -> Result<SearchResult, PlaybackError> {
        let (hl, gl) = self.current_locale();
        let payload = build_search_payload_with_locale(query, InnerTubeClient::Web, &hl, &gl);
        let cached_vd = self.cached_visitor_data();
        let auth_session = self.current_auth_session();
        let mut request = build_innertube_request_with_options(
            &self.base_url,
            INNERTUBE_SEARCH_PATH,
            InnerTubeClient::Web,
            payload,
            cached_vd.as_deref(),
            self.normalized_cookie(),
        )
        .with_header("Accept-Language", Self::format_accept_language(&hl, &gl));
        self.apply_auth_if_applicable(
            &mut request,
            InnerTubeClient::Web.origin_url(),
            auth_session.as_ref(),
        );
        let (response, _) = self.execute_with_ip_fallback(&request)?;

        match response.status {
            429 => Err(rate_limited_error(ProviderId::YouTube, &response)),
            200 => parse_search_response(&response.body),
            status => Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!("innertube /search returned HTTP {status}"),
                recoverable: matches!(status, 500 | 502 | 503 | 504),
            }),
        }
    }

    fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
        let mut blacklisted = self.active_blacklisted_clients(&track_id.external_id);
        if INNERTUBE_CASCADE
            .iter()
            .all(|client| blacklisted.contains(client.client_name()))
        {
            logging::warn(&format!(
                "innertube /player all clients blacklisted for track_id={}; clearing blacklist and retrying full cascade",
                track_id.external_id
            ));
            self.clear_track_blacklist(&track_id.external_id);
            blacklisted.clear();
        }
        if let Some(cached) = self.cached_stream(track_id, false, &blacklisted) {
            return Ok(cached);
        }
        let _permit = self.limiter.acquire();
        let resolved =
            self.resolve_stream_with_blacklist(track_id, &blacklisted, false, false, None)?;
        self.store_cached_stream(&resolved, false);
        Ok(resolved)
    }

    fn resolve_stream_excluding(
        &self,
        track_id: &TrackId,
        excluded_clients: &[&str],
    ) -> Result<StreamSource, PlaybackError> {
        self.invalidate_track_stream_cache(&track_id.external_id);
        let _permit = self.limiter.acquire();
        if let Some(current) = self.last_working_client() {
            if excluded_clients
                .iter()
                .any(|raw| raw.trim().eq_ignore_ascii_case(current.client_name()))
            {
                self.set_last_working_client(None);
            }
        }
        self.record_excluded_clients(&track_id.external_id, excluded_clients);
        let mut blacklisted = self.active_blacklisted_clients(&track_id.external_id);
        for raw_client in excluded_clients {
            let normalized = raw_client.trim().to_ascii_uppercase();
            if !normalized.is_empty() {
                blacklisted.insert(normalized);
            }
        }
        let resolved =
            self.resolve_stream_with_blacklist(track_id, &blacklisted, false, false, None)?;
        self.store_cached_stream(&resolved, false);
        Ok(resolved)
    }

    fn resolve_stream_native(
        &self,
        track_id: &TrackId,
        excluded_clients: &[&str],
    ) -> Result<StreamSource, PlaybackError> {
        if excluded_clients.is_empty() {
            let mut blacklisted = self.active_blacklisted_clients(&track_id.external_id);
            if INNERTUBE_CASCADE
                .iter()
                .all(|client| blacklisted.contains(client.client_name()))
            {
                self.clear_track_blacklist(&track_id.external_id);
                blacklisted.clear();
            }
            if let Some(cached) = self.cached_stream(track_id, true, &blacklisted) {
                logging::debug(&format!(
                    "innertube /player stream_cache_hit track_id={} winning_client={}",
                    track_id.external_id,
                    stream_winning_client(&cached).unwrap_or("unknown")
                ));
                return Ok(cached);
            }

            // Single-flight coalescing: join an existing in-flight resolution for this exact track
            // instead of issuing a duplicate /player request or consuming another limiter slot.
            let key = (track_id.external_id.clone(), true);
            let existing_or_new = {
                let mut map = self
                    .in_flight
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(existing) = map.get(&key) {
                    Err(Arc::clone(existing))
                } else {
                    let slot = Arc::new(InFlightSlot::new());
                    map.insert(key.clone(), Arc::clone(&slot));
                    Ok(slot)
                }
            };

            let slot = match existing_or_new {
                Err(existing_slot) => return existing_slot.wait(),
                Ok(new_slot) => new_slot,
            };

            let guard = InFlightCleanupGuard {
                map: &self.in_flight,
                key,
                slot,
                completed: false,
            };

            let gen = self.advance_resolution_generation();
            let _permit = self.limiter.acquire();
            let result = self.resolve_stream_with_blacklist(
                track_id,
                &blacklisted,
                true,
                true,
                Some(gen),
            );
            if let Ok(ref resolved) = result {
                self.store_cached_stream(resolved, true);
            }
            guard.complete(&result);
            return result;
        }

        self.invalidate_track_stream_cache(&track_id.external_id);
        let excludes_visionos = excluded_clients
            .iter()
            .any(|raw| raw.trim().eq_ignore_ascii_case(InnerTubeClient::VisionOs.client_name()));
        let excludes_visionos_hls = excluded_clients
            .iter()
            .any(|raw| raw.trim().eq_ignore_ascii_case(VISIONOS_HLS_CLIENT_NAME));
        if excludes_visionos && !excludes_visionos_hls {
            self.visionos_hls_preferred.store(true, Ordering::Release);
        } else if excludes_visionos_hls {
            self.visionos_hls_preferred.store(false, Ordering::Release);
        }

        let gen = self.advance_resolution_generation();
        let _permit = self.limiter.acquire();
        if let Some(current) = self.last_working_client() {
            if excluded_clients
                .iter()
                .any(|raw| raw.trim().eq_ignore_ascii_case(current.client_name()))
            {
                self.set_last_working_client(None);
            }
        }
        self.record_excluded_clients(&track_id.external_id, excluded_clients);
        let mut blacklisted = self.active_blacklisted_clients(&track_id.external_id);
        for raw_client in excluded_clients {
            let normalized = raw_client.trim().to_ascii_uppercase();
            if !normalized.is_empty() {
                blacklisted.insert(normalized);
            }
        }
        let resolved =
            self.resolve_stream_with_blacklist(track_id, &blacklisted, true, true, Some(gen))?;
        self.store_cached_stream(&resolved, true);
        Ok(resolved)
    }

    fn bump_resolution_generation(&self) -> u64 {
        self.advance_resolution_generation()
    }

    fn prefetch_stream_native(&self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let blacklisted = self.active_blacklisted_clients(&track_id.external_id);
        if self.cached_stream(track_id, true, &blacklisted).is_some() {
            return Ok(true);
        }

        let key = (track_id.external_id.clone(), true);
        let slot = {
            let mut map = self
                .in_flight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if map.contains_key(&key) {
                return Ok(false);
            }
            let slot = Arc::new(InFlightSlot::new());
            map.insert(key.clone(), Arc::clone(&slot));
            slot
        };

        let guard = InFlightCleanupGuard {
            map: &self.in_flight,
            key,
            slot,
            completed: false,
        };

        // Capture current generation without bumping it so prefetch never cancels active playback,
        // yet yields immediately if the user skips to another track.
        let gen = self.current_resolution_generation();
        let _permit = self.limiter.acquire();
        let result = self.resolve_stream_with_blacklist(
            track_id,
            &blacklisted,
            true,
            true,
            Some(gen),
        );
        let succeeded = if let Ok(ref resolved) = result {
            self.store_cached_stream(resolved, true);
            true
        } else {
            false
        };
        guard.complete(&result);
        Ok(succeeded)
    }

    fn clear_stream_cache(&self) {
        self.invalidate_stream_cache();
    }

    fn fetch_radio_tracks(&self, seed_video_id: &str) -> Result<Vec<Track>, PlaybackError> {
        Ok(self
            .fetch_radio_candidates(seed_video_id)?
            .into_iter()
            .map(|candidate| candidate.track)
            .collect())
    }

    fn fetch_radio_candidates(
        &self,
        seed_video_id: &str,
    ) -> Result<Vec<RadioCandidate>, PlaybackError> {
        let trimmed = seed_video_id.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let visitor_data = self
            .cached_visitor_data()
            .or_else(|| self.resolve_visitor_data(IpMode::Auto));
        let payload = build_music_next_payload(trimmed, visitor_data.as_deref());
        let auth_session = self.current_auth_session();
        let mut request = build_music_next_request(
            &self.music_base_url,
            payload,
            visitor_data.as_deref(),
            self.normalized_cookie(),
        );
        self.apply_auth_if_applicable(&mut request, Some(YOUTUBE_MUSIC_ORIGIN), auth_session.as_ref());
        let (response, effective_ip_mode) = self.execute_with_ip_fallback(&request)?;

        logging::info(&format!(
            "innertube /next radio seed_id={trimmed} ip_mode={effective_ip_mode:?} http_status={} has_visitor_data={}",
            response.status,
            visitor_data.is_some(),
        ));

        match response.status {
            429 => Err(rate_limited_error(ProviderId::YouTube, &response)),
            200 => parse_music_next_candidates(&response.body),
            status => Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!("innertube /next returned HTTP {status}"),
                recoverable: matches!(status, 500 | 502 | 503 | 504),
            }),
        }
    }

    fn resolve_autoplay_atv_counterpart(&self, track: &Track) -> Option<Track> {
        resolve_autoplay_atv_counterpart(self.http.as_ref(), &self.music_base_url, track)
    }

    fn set_auth_session(&self, session: Option<YouTubeAuthSession>) {
        self.update_auth_session(session);
    }

    fn set_content_locale(&self, hl: &str, gl: &str) {
        self.update_locale(hl, gl);
    }
}

fn build_stream_request(source: &StreamSource, range_header: Option<&str>) -> HttpRequest {
    let mut request = HttpRequest::get(&source.uri).with_ip_mode(stream_ip_mode(source));
    for (name, value) in &source.headers {
        if is_internal_stream_header(name) {
            continue;
        }
        if range_header.is_some() && name.eq_ignore_ascii_case("range") {
            continue;
        }
        request = request.with_header(name, value);
    }
    if let Some(range) = range_header {
        request = request.with_header("Range", range);
    }
    request
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::thread;
    use std::time::Duration;

    use crate::domain::AudioQuality;
    use crate::providers::http::HttpMethod;
    use crate::providers::youtube::resilience::STREAM_EXPIRY_MARGIN_MS;

    use super::*;

    struct MockHttpClient {
        responses: Mutex<VecDeque<Result<HttpResponse, PlaybackError>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl MockHttpClient {
        fn new(responses: Vec<Result<HttpResponse, PlaybackError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn recorded(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }

        fn next(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra HTTP request")
        }
    }

    impl HttpClient for MockHttpClient {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.next(request)
        }

        fn post(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.next(request)
        }
    }

    struct MockClock(AtomicU64);

    impl MockClock {
        fn new(now: u64) -> Self {
            Self(AtomicU64::new(now))
        }

        fn advance(&self, delta_ms: u64) {
            self.0.fetch_add(delta_ms, Ordering::SeqCst);
        }
    }

    impl Clock for MockClock {
        fn now_epoch_ms(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    struct MockSleeper {
        sleeps: Mutex<Vec<u64>>,
    }

    impl MockSleeper {
        fn new() -> Self {
            Self {
                sleeps: Mutex::new(Vec::new()),
            }
        }

        fn recorded(&self) -> Vec<u64> {
            self.sleeps.lock().unwrap().clone()
        }
    }

    impl Sleeper for MockSleeper {
        fn sleep_ms(&self, duration_ms: u64) {
            self.sleeps.lock().unwrap().push(duration_ms);
        }
    }

    struct MockPoTokenProvider(Result<Option<String>, PlaybackError>);

    impl PoTokenProvider for MockPoTokenProvider {
        fn fetch_po_token(&self, _video_id: &str) -> Result<Option<String>, PlaybackError> {
            self.0.clone()
        }
    }

    struct ConcurrencyProbeHttp {
        active: AtomicUsize,
        peak: AtomicUsize,
    }

    impl ConcurrencyProbeHttp {
        fn new() -> Self {
            Self {
                active: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
            }
        }
    }

    impl HttpClient for ConcurrencyProbeHttp {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            unreachable!("player resolution uses POST")
        }

        fn post(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(current, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(20));
            self.active.fetch_sub(1, Ordering::SeqCst);
            ok_json(&player_ok_aac_json(
                "https://cdn.example/opus?expire=1800000000",
            ))
        }
    }

    fn track_id() -> TrackId {
        TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-123".to_string(),
        }
    }

    fn ok_json(body: &str) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.to_string(),
        })
    }

    fn status_resp(status: u16, headers: Vec<(&str, &str)>) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status,
            headers: headers
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: String::new(),
        })
    }

    fn player_ok_json(url: &str) -> String {
        format!(
            r#"{{
                "playabilityStatus": {{"status": "OK"}},
                "streamingData": {{
                    "adaptiveFormats": [{{
                        "url": "{url}",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 160000,
                        "audioSampleRate": "48000",
                        "audioChannels": 2
                    }}]
                }}
            }}"#
        )
    }

    fn player_ok_aac_json(url: &str) -> String {
        format!(
            r#"{{
                "playabilityStatus": {{"status": "OK"}},
                "streamingData": {{
                    "adaptiveFormats": [{{
                        "itag": 140,
                        "url": "{url}",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 128000,
                        "audioSampleRate": "44100",
                        "audioChannels": 2
                    }}]
                }}
            }}"#
        )
    }

    fn make_provider(http: Arc<dyn HttpClient>) -> (YouTubeAudioSourceProvider, Arc<MockSleeper>) {
        let sleeper = Arc::new(MockSleeper::new());
        let provider = YouTubeAudioSourceProvider::new(http)
            .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
            .with_sleeper(sleeper.clone())
            .with_jitter(Arc::new(DefaultJitter {}))
            .with_base_url("https://yt.test/")
            .with_visitor_data_fetch_enabled(false);
        (provider, sleeper)
    }

    #[test]
    fn visionos_first_and_web_client_receives_po_token_when_configured_and_cascading() {
        let mut responses = Vec::new();
        // 5 native cascade clients + 3 PO-token web fallback clients (WebEmbeddedPlayer, WebRemix, Mweb) fail,
        // final WEB client succeeds with Opus.
        for _ in 0..(INNERTUBE_CASCADE.len() + 3) {
            responses.push(ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#));
        }
        responses.push(ok_json(&player_ok_json(
            "https://cdn.example/stream?expire=1800000000",
        )));

        let http = Arc::new(MockHttpClient::new(responses));
        let (provider, sleeper) = make_provider(http.clone());
        let provider = provider.with_po_token_provider(Some(Arc::new(MockPoTokenProvider(Ok(
            Some("token-xyz".to_string()),
        )))));

        assert_eq!(provider.provider_id(), ProviderId::YouTube);
        assert_eq!(provider.last_working_client(), None);
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.codec, AudioCodec::Opus);
        assert_eq!(source.quality, AudioQuality::High);
        assert_eq!(source.expires_at_epoch_ms, Some(1_800_000_000_000));
        assert_eq!(provider.last_working_client(), Some(InnerTubeClient::Web));
        assert!(sleeper.recorded().is_empty());

        let reqs = http.recorded();
        assert_eq!(reqs.len(), INNERTUBE_CASCADE.len() + 4);
        assert_eq!(reqs[0].method, HttpMethod::Post);
        assert_eq!(reqs[0].url, "https://yt.test/youtubei/v1/player");
        assert_eq!(reqs[0].ip_mode, IpMode::Auto);
        assert!(reqs[0].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(!reqs[0].body.as_deref().unwrap().contains("token-xyz"));

        let web_req = &reqs[reqs.len() - 1];
        let body = web_req.body.as_deref().unwrap();
        assert!(body.contains(r#""clientName":"WEB""#));
        assert!(body.contains("token-xyz"));
    }

    #[test]
    fn cascades_fast_path_list_and_reports_total_failure() {
        let http_ios_producer = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/ios-producer?expire=1800000000",
            )),
        ]));
        let (provider, _) = make_provider(http_ios_producer.clone());
        let provider = provider.with_po_token_provider(Some(Arc::new(MockPoTokenProvider(Err(
            PlaybackError::NetworkUnavailable {
                detail: "po token service down".to_string(),
                recoverable: true,
            },
        )))));
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(
            source.uri,
            "https://cdn.example/ios-producer?expire=1800000000"
        );
        assert_eq!(stream_winning_client(&source), Some("IOS_PRODUCER"));
        assert_eq!(stream_ip_mode(&source), IpMode::Auto);
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::IosProducer)
        );

        let reqs = http_ios_producer.recorded();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[1].body.as_deref().unwrap().contains("IOS_PRODUCER"));

        let mut fail_responses = Vec::new();
        for _ in 0..INNERTUBE_CASCADE.len() {
            fail_responses.push(ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#));
        }
        let http_fail = Arc::new(MockHttpClient::new(fail_responses));
        let (provider, _) = make_provider(http_fail.clone());
        let err = provider.resolve_stream(&track_id()).unwrap_err();
        assert!(matches!(err, PlaybackError::SourceResolutionFailed { .. }));
        assert_eq!(http_fail.recorded().len(), INNERTUBE_CASCADE.len());
    }

    #[test]
    fn signature_cipher_cascade_skips_unusable_clients_and_selects_direct_aac() {
        let cipher_mp4 = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [{
                    "itag": 140,
                    "signatureCipher": "s=encrypted&sp=sig&url=https%3A%2F%2Fcdn.example%2Fcipher",
                    "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                    "bitrate": 128000
                }]
            }
        }"#;
        let producer_direct = player_ok_aac_json("https://cdn.example/itag140?expire=1800000000");

        let http = Arc::new(MockHttpClient::new(vec![
            ok_json(cipher_mp4),
            ok_json(&producer_direct),
        ]));
        let (provider, _) = make_provider(http.clone());
        let source = provider.resolve_stream(&track_id()).unwrap();

        assert_eq!(source.uri, "https://cdn.example/itag140?expire=1800000000");
        assert_eq!(source.codec, AudioCodec::Aac);
        assert!(source.headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("user-agent") && v == InnerTubeClient::IosProducer.user_agent()
        }));
        assert!(!source
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("origin") || k.eq_ignore_ascii_case("referer")));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[1].body.as_deref().unwrap().contains("IOS_PRODUCER"));
    }

    #[test]
    fn visitor_data_fetches_from_visitor_id_falls_back_to_sw_js_data_caches_with_ttl_and_degrades()
    {
        // 1. Primary POST /youtubei/v1/visitor_id succeeds on explicit lazy fetch and caches across calls within TTL.
        let clock = Arc::new(MockClock::new(1_700_000_000_000));
        let http = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"responseContext":{"visitorData":"CgtPrimaryVisitor01"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/a?expire=1800000000",
            )),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/b?expire=1800000000",
            )),
            // After TTL expires, /visitor_id fails (500) -> fallback GET /sw.js_data succeeds.
            status_resp(500, vec![]),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: concat!(
                    ")]}'\n",
                    r#"[[null,null,[[["0","1","2","3","4","5","6","7","8","9","10","11","12","CgtSwJsVisitor02"]]]]]"#
                )
                .to_string(),
            }),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/c?expire=1800000000",
            )),
        ]));

        let provider = YouTubeAudioSourceProvider::new(http.clone())
            .with_clock(clock.clone())
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test")
            .with_visitor_data_ttl_ms(60_000);

        let t1 = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-vd-1".to_string(),
        };
        let t2 = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-vd-2".to_string(),
        };
        let t3 = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-vd-3".to_string(),
        };

        assert_eq!(
            provider.prefetch_visitor_data(IpMode::Auto).as_deref(),
            Some("CgtPrimaryVisitor01")
        );
        let _ = provider.resolve_stream(&t1).unwrap();
        // Second call within TTL must reuse cached visitorData without hitting /visitor_id.
        clock.advance(59_999);
        assert_eq!(
            provider.prefetch_visitor_data(IpMode::Auto).as_deref(),
            Some("CgtPrimaryVisitor01")
        );
        let _ = provider.resolve_stream(&t2).unwrap();
        // Advance past TTL -> re-fetch; /visitor_id fails -> falls back to /sw.js_data.
        clock.advance(1);
        assert_eq!(
            provider.prefetch_visitor_data(IpMode::Auto).as_deref(),
            Some("CgtSwJsVisitor02")
        );
        let _ = provider.resolve_stream(&t3).unwrap();

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 6);
        assert_eq!(reqs[0].url, "https://yt.test/youtubei/v1/visitor_id");
        assert_eq!(reqs[0].method, HttpMethod::Post);
        assert!(reqs[1]
            .headers
            .iter()
            .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "CgtPrimaryVisitor01"));
        assert!(reqs[1]
            .body
            .as_deref()
            .unwrap()
            .contains("CgtPrimaryVisitor01"));
        assert!(reqs[2]
            .headers
            .iter()
            .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "CgtPrimaryVisitor01"));

        assert_eq!(reqs[3].url, "https://yt.test/youtubei/v1/visitor_id");
        assert_eq!(reqs[4].url, "https://yt.test/sw.js_data");
        assert_eq!(reqs[4].method, HttpMethod::Get);
        assert!(reqs[5]
            .headers
            .iter()
            .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "CgtSwJsVisitor02"));
        assert!(reqs[5]
            .body
            .as_deref()
            .unwrap()
            .contains("CgtSwJsVisitor02"));

        // 2. Clean degradation when both /visitor_id and /sw.js_data fail.
        let http_degrade = Arc::new(MockHttpClient::new(vec![
            Err(PlaybackError::NetworkUnavailable {
                detail: "visitor_id down".to_string(),
                recoverable: true,
            }),
            status_resp(503, vec![]),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/degraded?expire=1800000000",
            )),
        ]));
        let provider_degrade = YouTubeAudioSourceProvider::new(http_degrade.clone())
            .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test");

        assert_eq!(provider_degrade.prefetch_visitor_data(IpMode::Auto), None);
        let source = provider_degrade.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.uri, "https://cdn.example/degraded?expire=1800000000");
        let reqs_degrade = http_degrade.recorded();
        assert_eq!(reqs_degrade.len(), 3);
        assert!(!reqs_degrade[2]
            .headers
            .iter()
            .any(|(k, _)| k == "X-Goog-Visitor-Id"));
        assert!(!reqs_degrade[2]
            .body
            .as_deref()
            .unwrap()
            .contains("visitorData"));
    }

    #[test]
    fn antibot_cascade_retries_once_with_force_ipv4_and_stops_after_one_retry() {
        let antibot_reload =
            r#"{"playabilityStatus":{"status":"ERROR","reason":"The page needs to be reloaded."}}"#;
        let antibot_bot = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you\u2019re not a bot"}}"#;

        let mut responses = Vec::new();
        for idx in 0..INNERTUBE_CASCADE.len() {
            responses.push(ok_json(if idx % 2 == 0 {
                antibot_bot
            } else {
                antibot_reload
            }));
        }
        // ForceIpv4 retry succeeds on first client (ANDROID_VR).
        responses.push(ok_json(&player_ok_aac_json(
            "https://cdn.example/ipv4-recovered?expire=1800000000",
        )));

        let http = Arc::new(MockHttpClient::new(responses));
        let (provider, _) = make_provider(http.clone());
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(
            source.uri,
            "https://cdn.example/ipv4-recovered?expire=1800000000"
        );

        let reqs = http.recorded();
        assert_eq!(reqs.len(), INNERTUBE_CASCADE.len() + 1);
        for req in &reqs[..INNERTUBE_CASCADE.len()] {
            assert_eq!(req.ip_mode, IpMode::Auto);
        }
        assert_eq!(reqs[INNERTUBE_CASCADE.len()].ip_mode, IpMode::ForceIpv4);

        // If ForceIpv4 retry also fails with antibot, MUST NOT retry a third time.
        let mut both_fail_responses = Vec::new();
        for _ in 0..(INNERTUBE_CASCADE.len() * 2) {
            both_fail_responses.push(ok_json(antibot_bot));
        }
        let http_both_fail = Arc::new(MockHttpClient::new(both_fail_responses));
        let (provider_both_fail, _) = make_provider(http_both_fail.clone());
        let err = provider_both_fail.resolve_stream(&track_id()).unwrap_err();
        assert!(matches!(err, PlaybackError::SourceResolutionFailed { .. }));
        assert_eq!(http_both_fail.recorded().len(), INNERTUBE_CASCADE.len() * 2);

        // Non-antibot failure MUST NOT trigger ForceIpv4 retry.
        let mut non_antibot = Vec::new();
        for _ in 0..INNERTUBE_CASCADE.len() {
            non_antibot.push(ok_json(
                r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"Video unavailable"}}"#,
            ));
        }
        let http_non_antibot = Arc::new(MockHttpClient::new(non_antibot));
        let (provider_non_antibot, _) = make_provider(http_non_antibot.clone());
        assert!(provider_non_antibot.resolve_stream(&track_id()).is_err());
        assert_eq!(http_non_antibot.recorded().len(), INNERTUBE_CASCADE.len());

        // When every client already fell back to ForceIpv4 during pass 1 (via 403), do not retry again.
        let mut already_v4_responses = Vec::new();
        for _ in 0..INNERTUBE_CASCADE.len() {
            already_v4_responses.push(status_resp(403, vec![]));
            already_v4_responses.push(ok_json(antibot_bot));
        }
        let http_already_v4 = Arc::new(MockHttpClient::new(already_v4_responses));
        let (provider_already_v4, _) = make_provider(http_already_v4.clone());
        assert!(provider_already_v4.resolve_stream(&track_id()).is_err());
        assert_eq!(
            http_already_v4.recorded().len(),
            INNERTUBE_CASCADE.len() * 2
        );
    }

    #[test]
    fn session_config_and_redacted_diagnostics_never_leak_secrets() {
        let mut responses = vec![ok_json(
            r#"{"responseContext":{"visitorData":"SECRET_VISITOR_VALUE"}}"#,
        )];
        for _ in 0..INNERTUBE_CASCADE.len() {
            responses.push(ok_json(
                r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot visitorData=SECRET_ECHO"}}"#,
            ));
        }
        // WebEmbeddedPlayer (first PO-token web fallback after the 5 native clients) succeeds and supports po_token.
        responses.push(ok_json(&player_ok_aac_json(
            "https://cdn.example/signed?sig=TOP_SECRET_SIG&pot=TOP_SECRET_POT&n=TOP_SECRET_N&expire=1800000000",
        )));

        let http = Arc::new(MockHttpClient::new(responses));
        let provider = YouTubeAudioSourceProvider::new(http.clone())
            .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test")
            .with_session_config(YouTubeSessionConfig::default())
            .with_po_token(Some("SECRET_PO_TOKEN_VALUE".to_string()))
            .with_session_cookie(Some("SID=SECRET_COOKIE_VALUE".to_string()));

        assert_eq!(
            provider.prefetch_visitor_data(IpMode::Auto).as_deref(),
            Some("SECRET_VISITOR_VALUE")
        );
        let (result, logs) = logging::capture_logs(|| provider.resolve_stream(&track_id()));
        let source = result.unwrap();
        assert_eq!(source.codec, AudioCodec::Aac);
        assert_eq!(stream_winning_client(&source), Some("WEB_EMBEDDED_PLAYER"));
        assert_eq!(stream_ip_mode(&source), IpMode::Auto);

        let reqs = http.recorded();
        // Verify Cookie and X-Goog-Visitor-Id sent, and Origin/Referer aligned per profile.
        let vision_os_req = &reqs[1];
        assert!(vision_os_req
            .headers
            .iter()
            .any(|(k, v)| k == "Cookie" && v == "SID=SECRET_COOKIE_VALUE"));
        assert!(vision_os_req
            .headers
            .iter()
            .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "SECRET_VISITOR_VALUE"));
        assert!(!vision_os_req
            .headers
            .iter()
            .any(|(k, _)| k == "Origin" || k == "Referer"));

        let web_embed_req = &reqs[INNERTUBE_CASCADE.len() + 1];
        assert!(web_embed_req
            .headers
            .iter()
            .any(|(k, v)| k == "Origin" && v == "https://www.youtube.com"));
        assert!(web_embed_req
            .headers
            .iter()
            .any(|(k, v)| k == "Referer" && v == "https://www.youtube.com/"));
        assert!(web_embed_req
            .body
            .as_deref()
            .unwrap()
            .contains("SECRET_PO_TOKEN_VALUE"));

        // Verify structured diagnostic lines and absence of secrets in all logs.
        let attempt_logs: Vec<&str> = logs
            .iter()
            .map(|(_, msg)| msg.as_str())
            .filter(|msg| msg.contains("innertube /player attempt "))
            .collect();
        assert_eq!(attempt_logs.len(), INNERTUBE_CASCADE.len() + 1);
        for line in &attempt_logs {
            assert!(line.contains("client="));
            assert!(line.contains("ip_mode="));
            assert!(line.contains("http_status=200"));
            assert!(line.contains("has_visitor_data=true"));
            assert!(line.contains("playability_status="));
            assert!(line.contains("playability_reason="));
            assert!(line.contains("direct_url_count="));
            assert!(line.contains("cipher_count="));
        }

        let resolved_line = logs
            .iter()
            .map(|(_, msg)| msg.as_str())
            .find(|msg| msg.contains("innertube /player resolved "))
            .expect("expected resolved log line");
        assert!(resolved_line.contains("winning_client=WEB_EMBEDDED_PLAYER"));
        assert!(resolved_line.contains("ip_mode=Auto"));
        assert!(resolved_line.contains("itag=140"));
        assert!(resolved_line.contains("mime=audio/mp4"));
        assert!(resolved_line.contains("has_visitor_data=true"));
        assert!(resolved_line.contains("has_pot_param=true"));
        assert!(resolved_line.contains("has_n_param=true"));
        assert!(resolved_line.contains("has_sig_param=true"));
        assert!(resolved_line.contains("ua_matches_client=true"));
        assert!(resolved_line.contains("has_origin_header=true"));

        for (_, msg) in &logs {
            assert!(!msg.contains("SECRET_VISITOR_VALUE"));
            assert!(!msg.contains("SECRET_PO_TOKEN_VALUE"));
            assert!(!msg.contains("SECRET_COOKIE_VALUE"));
            assert!(!msg.contains("TOP_SECRET_SIG"));
            assert!(!msg.contains("TOP_SECRET_POT"));
            assert!(!msg.contains("TOP_SECRET_N"));
            assert!(!msg.contains("SECRET_ECHO"));
        }
    }

    #[cfg(feature = "http-client")]
    #[test]
    fn local_server_rustls_http_client_exercises_visitor_data_fallback_and_cascade() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        use crate::providers::http_client::RustlsHttpClient;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");
        let server_url = format!("http://{addr}");

        let handle = thread::spawn(move || {
            let mut captured = Vec::new();
            // Expect 4 requests:
            // 1. POST /youtubei/v1/visitor_id -> 500
            // 2. GET /sw.js_data -> 200 with XSSI prefix
            // 3. POST /youtubei/v1/player (VISIONOS) -> cipher only
            // 4. POST /youtubei/v1/player (IOS_PRODUCER) -> direct AAC URL
            for idx in 0..4 {
                let (mut stream, _) = listener.accept().expect("accept client");
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                let header_end = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break buf.len();
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let header_text = String::from_utf8_lossy(&buf[..header_end]);
                let content_len: usize = header_text
                    .lines()
                    .find_map(|line| {
                        let (name, val) = line.split_once(':')?;
                        if name.trim().eq_ignore_ascii_case("content-length") {
                            val.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_len {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let raw_req = String::from_utf8_lossy(&buf).into_owned();
                captured.push(raw_req);

                let (status_line, body) = match idx {
                    0 => ("HTTP/1.1 500 Internal Server Error", String::new()),
                    1 => (
                        "HTTP/1.1 200 OK",
                        ")]}'\n{\"responseContext\":{\"visitorData\":\"CgtLocalTcpVisitor\"}}"
                            .to_string(),
                    ),
                    2 => (
                        "HTTP/1.1 200 OK",
                        r#"{"playabilityStatus":{"status":"OK"},"streamingData":{"adaptiveFormats":[{"itag":140,"signatureCipher":"s=enc&sp=sig&url=https%3A%2F%2Fcdn.local","mimeType":"audio/mp4; codecs=\"mp4a.40.2\""}]}}"#
                            .to_string(),
                    ),
                    _ => (
                        "HTTP/1.1 200 OK",
                        format!(
                            r#"{{"playabilityStatus":{{"status":"OK"}},"streamingData":{{"adaptiveFormats":[{{"itag":140,"url":"http://{addr}/media.m4a?expire=1800000000","mimeType":"audio/mp4; codecs=\"mp4a.40.2\"","bitrate":128000}}]}}}}"#
                        ),
                    ),
                };

                let resp = format!(
                    "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
            captured
        });

        let http = Arc::new(RustlsHttpClient::new());
        let provider = YouTubeAudioSourceProvider::new(http)
            .with_base_url(&server_url)
            .with_session_cookie(Some("SID=LOCAL_COOKIE".to_string()));

        assert_eq!(
            provider.prefetch_visitor_data(IpMode::Auto).as_deref(),
            Some("CgtLocalTcpVisitor")
        );
        let source = provider.resolve_stream(&track_id()).unwrap();
        let captured = handle.join().unwrap();

        assert_eq!(source.codec, AudioCodec::Aac);
        assert!(source.uri.contains("/media.m4a"));
        assert_eq!(captured.len(), 4);
        assert!(captured[0].starts_with("POST /youtubei/v1/visitor_id"));
        assert!(captured[1].starts_with("GET /sw.js_data"));
        assert!(captured[2].contains("VISIONOS"));
        assert!(captured[2]
            .to_ascii_lowercase()
            .contains("x-goog-visitor-id: cgtlocaltcpvisitor"));
        assert!(captured[2]
            .to_ascii_lowercase()
            .contains("cookie: sid=local_cookie"));
        assert!(!captured[2].to_ascii_lowercase().contains("origin:"));
        assert!(captured[3].contains("IOS_PRODUCER"));
        assert!(captured[3]
            .to_ascii_lowercase()
            .contains("x-goog-visitor-id: cgtlocaltcpvisitor"));
    }

    #[test]
    fn falls_back_from_ipv6_auto_to_force_ipv4_on_403_and_network_error() {
        let http_403 = Arc::new(MockHttpClient::new(vec![
            status_resp(403, vec![]),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/v4?expire=1800000000",
            )),
        ]));
        let (provider, _) = make_provider(http_403.clone());
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.uri, "https://cdn.example/v4?expire=1800000000");
        let reqs = http_403.recorded();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].ip_mode, IpMode::Auto);
        assert_eq!(reqs[1].ip_mode, IpMode::ForceIpv4);

        let http_net = Arc::new(MockHttpClient::new(vec![
            Err(PlaybackError::NetworkUnavailable {
                detail: "ipv6 unreachable".to_string(),
                recoverable: true,
            }),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/v4net?expire=1800000000",
            )),
        ]));
        let (provider, _) = make_provider(http_net.clone());
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.uri, "https://cdn.example/v4net?expire=1800000000");
        let reqs = http_net.recorded();
        assert_eq!(reqs[0].ip_mode, IpMode::Auto);
        assert_eq!(reqs[1].ip_mode, IpMode::ForceIpv4);
    }

    #[test]
    fn cascades_cleanly_on_400_and_404_invalidating_bad_visitor_data_while_429_fails_fast() {
        // 1. HTTP 400 with cached visitorData invalidates cached visitorData and retries same client without it.
        let http_bad_vd = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"responseContext":{"visitorData":"CgtBadVisitorToken"}}"#),
            Ok(HttpResponse {
                status: 400,
                headers: Vec::new(),
                body: r#"{"error":{"code":400,"status":"FAILED_PRECONDITION","message":"Precondition check failed."}}"#
                    .to_string(),
            }),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-no-vd?expire=1800000000",
            )),
        ]));
        let provider_vd = YouTubeAudioSourceProvider::new(http_bad_vd.clone())
            .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test");
        let _ = provider_vd.prefetch_visitor_data(IpMode::Auto);
        let (res_vd, logs_vd) = logging::capture_logs(|| provider_vd.resolve_stream(&track_id()));
        let source_vd = res_vd.unwrap();
        assert_eq!(source_vd.codec, AudioCodec::Aac);
        assert_eq!(stream_winning_client(&source_vd), Some("VISIONOS"));
        assert!(provider_vd.cached_visitor_data().is_none());
        let vd_reqs = http_bad_vd.recorded();
        assert_eq!(vd_reqs.len(), 3);
        assert!(vd_reqs[1]
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-goog-visitor-id")));
        assert!(!vd_reqs[2]
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-goog-visitor-id")));
        assert!(logs_vd.iter().any(|(_, msg)| {
            msg.contains("http_status=400")
                && msg.contains("Precondition check failed.")
                && msg.contains("invalidate_visitor_data_and_retry_client")
        }));
        assert!(!logs_vd
            .iter()
            .any(|(_, msg)| msg.contains("CgtBadVisitorToken")));

        // 2. HTTP 400 then 404 without visitorData logs reason and continues cascade to next client (IOS_PRODUCER).
        let http_400_404 = Arc::new(MockHttpClient::new(vec![
            Ok(HttpResponse {
                status: 400,
                headers: Vec::new(),
                body: r#"{"error":{"code":400,"message":"Invalid client"}}"#.to_string(),
            }),
            status_resp(404, vec![]),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/producer-after-400?expire=1800000000",
            )),
        ]));
        let (provider_cascade, sleeper) = make_provider(http_400_404.clone());
        provider_cascade.set_last_working_client(Some(InnerTubeClient::AndroidVr));
        let (res_cascade, logs_cascade) =
            logging::capture_logs(|| provider_cascade.resolve_stream(&track_id()));
        let source_cascade = res_cascade.unwrap();
        assert_eq!(source_cascade.codec, AudioCodec::Aac);
        assert_eq!(stream_winning_client(&source_cascade), Some("IOS_PRODUCER"));
        assert_eq!(
            provider_cascade.last_working_client(),
            Some(InnerTubeClient::IosProducer)
        );
        assert_eq!(http_400_404.recorded().len(), 3);
        assert!(sleeper.recorded().is_empty());
        assert!(logs_cascade
            .iter()
            .any(|(_, msg)| msg.contains("client=ANDROID_VR") && msg.contains("http_status=400")));
        assert!(logs_cascade
            .iter()
            .any(|(_, msg)| msg.contains("client=VISIONOS") && msg.contains("http_status=404")));

        // 3. HTTP 429 still fails fast without cascading or sleeping.
        let http_429 = Arc::new(MockHttpClient::new(vec![status_resp(
            429,
            vec![("Retry-After", "60")],
        )]));
        let (provider, sleeper) = make_provider(http_429.clone());
        let err = provider.resolve_stream(&track_id()).unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(60_000),
                recoverable: true,
            }
        );
        assert_eq!(http_429.recorded().len(), 1);
        assert!(sleeper.recorded().is_empty());
    }

    #[test]
    fn preventive_expiry_check_reuses_valid_and_refreshes_expiring_cache() {
        let now = 1_700_000_000_000_u64;
        let fresh = StreamSource {
            track_id: track_id(),
            uri: "https://cdn.example/fresh".to_string(),
            codec: AudioCodec::Opus,
            quality: AudioQuality::High,
            bitrate_kbps: 160,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: Some(now + STREAM_EXPIRY_MARGIN_MS + 1),
            is_local: false,
        };

        let http_unused = Arc::new(MockHttpClient::new(vec![]));
        let (provider, _) = make_provider(http_unused.clone());
        let reused = provider
            .resolve_or_refresh(&track_id(), Some(&fresh))
            .unwrap();
        assert_eq!(reused, fresh);
        assert!(http_unused.recorded().is_empty());

        let expiring = StreamSource {
            expires_at_epoch_ms: Some(now + STREAM_EXPIRY_MARGIN_MS),
            ..fresh
        };
        let http_refresh = Arc::new(MockHttpClient::new(vec![ok_json(&player_ok_aac_json(
            "https://cdn.example/refreshed?expire=1800000000",
        ))]));
        let (provider, _) = make_provider(http_refresh.clone());
        let refreshed = provider
            .resolve_or_refresh(&track_id(), Some(&expiring))
            .unwrap();
        assert_eq!(
            refreshed.uri,
            "https://cdn.example/refreshed?expire=1800000000"
        );
        assert_eq!(http_refresh.recorded().len(), 1);
    }

    #[test]
    fn reactive_renewal_recovers_once_from_403_and_410_and_emits_stream_expired_on_failure() {
        for status in [403_u16, 410_u16] {
            let http = Arc::new(MockHttpClient::new(vec![
                status_resp(status, vec![]),
                ok_json(&player_ok_aac_json(
                    "https://cdn.example/renewed?expire=1800000000",
                )),
                status_resp(206, vec![]),
            ]));
            let (provider, _) = make_provider(http.clone());
            let initial = StreamSource {
                track_id: track_id(),
                uri: "https://cdn.example/old".to_string(),
                codec: AudioCodec::Opus,
                quality: AudioQuality::High,
                bitrate_kbps: 160,
                sample_rate_hz: 48_000,
                channels: 2,
                headers: vec![("User-Agent".to_string(), "Flumusic".to_string())],
                expires_at_epoch_ms: Some(1_800_000_000_000),
                is_local: false,
            };

            let (resp, active) = provider
                .open_stream_with_renewal(&initial, Some("bytes=0-1023"))
                .unwrap();
            assert_eq!(resp.status, 206);
            assert_eq!(active.uri, "https://cdn.example/renewed?expire=1800000000");

            let reqs = http.recorded();
            assert_eq!(reqs.len(), 3);
            assert_eq!(reqs[0].url, "https://cdn.example/old");
            assert!(reqs[0]
                .headers
                .contains(&("Range".to_string(), "bytes=0-1023".to_string())));
            assert_eq!(reqs[1].method, HttpMethod::Post);
            assert_eq!(reqs[2].url, "https://cdn.example/renewed?expire=1800000000");
        }

        // Renewed stream still returns 403 -> StreamExpired
        let http_expired = Arc::new(MockHttpClient::new(vec![
            status_resp(403, vec![]),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/still-bad?expire=1800000000",
            )),
            status_resp(403, vec![]),
        ]));
        let (provider, _) = make_provider(http_expired);
        let initial = StreamSource {
            track_id: track_id(),
            uri: "https://cdn.example/old".to_string(),
            codec: AudioCodec::Opus,
            quality: AudioQuality::High,
            bitrate_kbps: 160,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: None,
            is_local: false,
        };
        let err = provider
            .open_stream_with_renewal(&initial, None)
            .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::StreamExpired {
                track_id: track_id(),
                recoverable: true,
            }
        );

        // Renewal resolution fails across full cascade -> StreamExpired
        let mut renew_fail_responses = vec![status_resp(410, vec![])];
        for _ in 0..INNERTUBE_CASCADE.len() {
            renew_fail_responses.push(status_resp(404, vec![]));
        }
        let http_renew_fail = Arc::new(MockHttpClient::new(renew_fail_responses));
        let (provider, _) = make_provider(http_renew_fail);
        let err = provider
            .open_stream_with_renewal(&initial, None)
            .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::StreamExpired {
                track_id: track_id(),
                recoverable: true,
            }
        );
    }

    #[test]
    fn search_returns_canonical_search_result() {
        let http = Arc::new(MockHttpClient::new(vec![ok_json(
            r#"{
                "contents": [{
                    "videoRenderer": {
                        "videoId": "abc",
                        "title": {"simpleText": "Aerodynamic"},
                        "ownerText": {"simpleText": "Daft Punk"},
                        "album": {"simpleText": "Discovery"},
                        "lengthText": {"simpleText": "3:27"}
                    }
                }]
            }"#,
        )]));
        let (provider, _) = make_provider(http.clone());
        let result = provider.search("aerodynamic").unwrap();
        assert_eq!(result.tracks.len(), 1);
        assert_eq!(result.artists, vec!["Daft Punk"]);
        assert_eq!(result.albums, vec!["Discovery"]);
        assert_eq!(http.recorded()[0].url, "https://yt.test/youtubei/v1/search");

        let http_429 = Arc::new(MockHttpClient::new(vec![status_resp(
            429,
            vec![("Retry-After", "10")],
        )]));
        let (provider, _) = make_provider(http_429);
        assert_eq!(
            provider.search("q").unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(10_000),
                recoverable: true,
            }
        );
    }

    #[test]
    fn concurrent_resolve_stream_never_exceeds_two_in_flight() {
        let http = Arc::new(ConcurrencyProbeHttp::new());
        let provider = Arc::new(
            YouTubeAudioSourceProvider::new(http.clone())
                .with_visitor_data_fetch_enabled(false)
                .with_max_concurrent_resolutions(MAX_CONCURRENT_RESOLUTIONS),
        );

        let handles: Vec<_> = (0..6)
            .map(|idx| {
                let provider = Arc::clone(&provider);
                thread::spawn(move || {
                    let id = TrackId {
                        provider: ProviderId::YouTube,
                        external_id: format!("vid-{idx}"),
                    };
                    provider.resolve_stream(&id).unwrap()
                })
            })
            .collect();

        for handle in handles {
            assert_eq!(handle.join().unwrap().codec, AudioCodec::Aac);
        }

        assert!(http.peak.load(Ordering::SeqCst) <= MAX_CONCURRENT_RESOLUTIONS);
        assert_eq!(http.active.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn resolve_stream_excluding_blacklists_client_per_track_with_ttl_and_clears_when_all_blacklisted(
    ) {
        let clock = Arc::new(MockClock::new(1_700_000_000_000));
        let http = Arc::new(MockHttpClient::new(vec![
            // 1. resolve_stream_excluding(vid-123, &["VISIONOS"]) -> hits IOS_PRODUCER
            ok_json(&player_ok_aac_json(
                "https://cdn.example/ios-producer?expire=1800000000",
            )),
            // 2. Subsequent resolve_stream(vid-123) after cache clear within TTL still skips VISIONOS -> hits IOS_PRODUCER
            ok_json(&player_ok_aac_json(
                "https://cdn.example/ios-producer2?expire=1800000000",
            )),
            // 3. Another track vid-other tries last_working_client (IOS_PRODUCER) first -> hits IOS_PRODUCER
            ok_json(&player_ok_aac_json(
                "https://cdn.example/other-producer?expire=1800000000",
            )),
            // 4. After TTL expires, vid-123 also tries last_working_client (IOS_PRODUCER) first;
            //    if IOS_PRODUCER fails, falls back to VISIONOS!
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-after-ttl?expire=1800000000",
            )),
            // 5. Normal resolve_stream when ALL clients are blacklisted clears blacklist and tries full cascade (from VISIONOS).
            ok_json(&player_ok_aac_json(
                "https://cdn.example/cleared?expire=1800000000",
            )),
        ]));

        let provider = YouTubeAudioSourceProvider::new(http.clone())
            .with_clock(clock.clone())
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test")
            .with_visitor_data_fetch_enabled(false)
            .with_client_blacklist_ttl_ms(60_000);

        let s1 = provider
            .resolve_stream_excluding(&track_id(), &["VISIONOS"])
            .unwrap();
        assert_eq!(stream_winning_client(&s1), Some("IOS_PRODUCER"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::IosProducer)
        );

        // Invalidate stream cache so we observe blacklist enforcement on network request
        provider.invalidate_stream_cache();
        clock.advance(30_000);
        let s2 = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(stream_winning_client(&s2), Some("IOS_PRODUCER"));

        let other_track = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-other".to_string(),
        };
        let s_other = provider.resolve_stream(&other_track).unwrap();
        assert_eq!(stream_winning_client(&s_other), Some("IOS_PRODUCER"));

        provider.invalidate_stream_cache();
        clock.advance(30_000);
        let s3 = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(stream_winning_client(&s3), Some("VISIONOS"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::VisionOs)
        );

        let all_names: Vec<&str> = INNERTUBE_CASCADE.iter().map(|c| c.client_name()).collect();
        let err_all = provider
            .resolve_stream_excluding(&track_id(), &all_names)
            .unwrap_err();
        assert!(matches!(
            err_all,
            PlaybackError::SourceResolutionFailed { .. }
        ));
        assert_eq!(provider.last_working_client(), None);

        let s_cleared = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(stream_winning_client(&s_cleared), Some("VISIONOS"));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 6);
        assert!(reqs[0].body.as_deref().unwrap().contains("IOS_PRODUCER"));
        assert!(reqs[1].body.as_deref().unwrap().contains("IOS_PRODUCER"));
        assert!(reqs[2].body.as_deref().unwrap().contains("IOS_PRODUCER"));
        assert!(reqs[3].body.as_deref().unwrap().contains("IOS_PRODUCER"));
        assert!(reqs[4].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[5].body.as_deref().unwrap().contains("VISIONOS"));
    }

    #[test]
    fn remembers_last_working_client_across_tracks_without_duplication_and_clears_on_exclusion() {
        let http = Arc::new(MockHttpClient::new(vec![
            // Track 1: VISIONOS fails, IOS_PRODUCER fails, ANDROID_VR succeeds -> last_working_client = AndroidVr.
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t1-vr?expire=1800000000",
            )),
            // Track 2: ANDROID_VR is tried FIRST (before VISIONOS) and succeeds in 1 request!
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t2-vr?expire=1800000000",
            )),
            // Track 2 after 403 on ANDROID_VR: resolve_stream_excluding(&["ANDROID_VR"]) clears last_working_client
            // and tries VISIONOS first, then IOS_PRODUCER (without repeating ANDROID_VR).
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t2-producer?expire=1800000000",
            )),
            // Track 3: verifies IOS_PRODUCER is now remembered and tried first.
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t3-producer?expire=1800000000",
            )),
        ]));

        let (provider, _) = make_provider(http.clone());
        let t1 = TrackId {
            provider: ProviderId::YouTube,
            external_id: "track-1".to_string(),
        };
        let t2 = TrackId {
            provider: ProviderId::YouTube,
            external_id: "track-2".to_string(),
        };
        let t3 = TrackId {
            provider: ProviderId::YouTube,
            external_id: "track-3".to_string(),
        };

        let s1 = provider.resolve_stream(&t1).unwrap();
        assert_eq!(stream_winning_client(&s1), Some("ANDROID_VR"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::AndroidVr)
        );

        let s2 = provider.resolve_stream(&t2).unwrap();
        assert_eq!(stream_winning_client(&s2), Some("ANDROID_VR"));

        let s2_fallback = provider
            .resolve_stream_excluding(&t2, &["ANDROID_VR"])
            .unwrap();
        assert_eq!(stream_winning_client(&s2_fallback), Some("IOS_PRODUCER"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::IosProducer)
        );

        let s3 = provider.resolve_stream(&t3).unwrap();
        assert_eq!(stream_winning_client(&s3), Some("IOS_PRODUCER"));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 7);
        assert!(reqs[0].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[1].body.as_deref().unwrap().contains("IOS_PRODUCER"));
        assert!(reqs[2].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[3].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[4].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[5].body.as_deref().unwrap().contains("IOS_PRODUCER"));
        assert!(reqs[6].body.as_deref().unwrap().contains("IOS_PRODUCER"));

        // Verify no duplication in ordered_cascade when last_working_client is set and cascade fails.
        let mut fail_all = Vec::new();
        for _ in 0..INNERTUBE_CASCADE.len() {
            fail_all.push(ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#));
        }
        let http_no_dup = Arc::new(MockHttpClient::new(fail_all));
        let (provider2, _) = make_provider(http_no_dup.clone());
        provider2.set_last_working_client(Some(InnerTubeClient::Ios));
        assert!(provider2.resolve_stream(&t1).is_err());
        let no_dup_reqs = http_no_dup.recorded();
        assert_eq!(no_dup_reqs.len(), INNERTUBE_CASCADE.len());
        assert!(no_dup_reqs[0]
            .body
            .as_deref()
            .unwrap()
            .contains(r#""clientName":"IOS""#));
        assert!(no_dup_reqs[1].body.as_deref().unwrap().contains("VISIONOS"));
        assert_eq!(
            no_dup_reqs
                .iter()
                .filter(|r| r.body.as_deref().unwrap().contains(r#""clientName":"IOS""#))
                .count(),
            1
        );

        // Verify resolve_stream_excluding clears last_working_client even if resolution fails.
        let http_excl_clear = Arc::new(MockHttpClient::new(
            (0..(INNERTUBE_CASCADE.len() - 1))
                .map(|_| ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#))
                .collect(),
        ));
        let (provider3, _) = make_provider(http_excl_clear);
        provider3.set_last_working_client(Some(InnerTubeClient::VisionOs));
        assert!(provider3
            .resolve_stream_excluding(&t1, &["VISIONOS"])
            .is_err());
        assert_eq!(provider3.last_working_client(), None);
    }

    #[test]
    fn open_stream_with_renewal_excludes_winning_client_on_403_propagates_ip_mode_and_strips_internal_headers(
    ) {
        let http = Arc::new(MockHttpClient::new(vec![
            // Initial GET returns 403 -> excludes ANDROID_VR, calls /player -> VISIONOS wins
            status_resp(403, vec![]),
            // /player response for VISIONOS (1st non-excluded client), after 403 fallback to ForceIpv4
            status_resp(403, vec![]),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-os-v4?expire=1800000000",
            )),
            // Retry GET with renewed VISIONOS source succeeds
            status_resp(206, vec![]),
        ]));
        let (provider, _) = make_provider(http.clone());

        let mut initial = StreamSource {
            track_id: track_id(),
            uri: "https://cdn.example/vr-old".to_string(),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: vec![
                ("User-Agent".to_string(), "AndroidVR-UA".to_string()),
                ("Origin".to_string(), "https://www.youtube.com".to_string()),
                (
                    "Referer".to_string(),
                    "https://www.youtube.com/".to_string(),
                ),
            ],
            expires_at_epoch_ms: Some(1_800_000_000_000),
            is_local: false,
        };
        set_stream_ip_mode(&mut initial, IpMode::ForceIpv4);
        set_stream_winning_client(&mut initial, "ANDROID_VR");

        let (resp, active) = provider
            .open_stream_with_renewal(&initial, Some("bytes=0-1023"))
            .unwrap();
        assert_eq!(resp.status, 206);
        assert_eq!(stream_winning_client(&active), Some("VISIONOS"));
        assert_eq!(stream_ip_mode(&active), IpMode::ForceIpv4);

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 4);
        // Initial GET used ForceIpv4, forwarded Origin/Referer, and stripped X-Flumusic-*
        assert_eq!(reqs[0].ip_mode, IpMode::ForceIpv4);
        assert!(!reqs[0]
            .headers
            .iter()
            .any(|(k, _)| is_internal_stream_header(k)));
        assert!(reqs[0]
            .headers
            .iter()
            .any(|(k, v)| k == "Origin" && v == "https://www.youtube.com"));
        assert!(reqs[0]
            .headers
            .iter()
            .any(|(k, v)| k == "Referer" && v == "https://www.youtube.com/"));

        // /player skipped ANDROID_VR and hit VISIONOS
        assert!(reqs[1].body.as_deref().unwrap().contains("VISIONOS"));
        // Renewed GET used ForceIpv4 (from active StreamSource) and stripped X-Flumusic-*
        assert_eq!(reqs[3].ip_mode, IpMode::ForceIpv4);
        assert!(!reqs[3]
            .headers
            .iter()
            .any(|(k, _)| is_internal_stream_header(k)));
    }

    #[test]
    fn fetch_radio_tracks_queries_music_next_handles_429_and_ip_fallback() {
        assert!(make_provider(Arc::new(MockHttpClient::new(vec![])))
            .0
            .fetch_radio_tracks("   ")
            .unwrap()
            .is_empty());

        let next_ok = r#"{
            "contents": [{
                "playlistPanelVideoRenderer": {
                    "videoId": "rec-1",
                    "title": {"runs": [{"text": "Midnight City"}]},
                    "longBylineText": {"runs": [{"text": "M83 • Hurry Up, We're Dreaming • 2011"}]},
                    "lengthText": {"runs": [{"text": "4:03"}]},
                    "thumbnail": {"thumbnails": [{"url": "https://img.test/m83.jpg"}]}
                }
            }]
        }"#;
        let http = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"responseContext":{"visitorData":"CgtMusicVisitor"}}"#),
            ok_json(next_ok),
        ]));
        let provider = YouTubeAudioSourceProvider::new(http.clone())
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test")
            .with_music_base_url("https://music.test/")
            .with_session_cookie(Some("SID=secret".to_string()));

        let tracks = provider.fetch_radio_tracks("seed-123").unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id.external_id, "rec-1");
        assert_eq!(tracks[0].artist, "M83");
        assert_eq!(tracks[0].album.as_deref(), Some("Hurry Up, We're Dreaming"));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].url, "https://yt.test/youtubei/v1/visitor_id");
        assert_eq!(reqs[1].url, "https://music.test/youtubei/v1/next");
        let body: serde_json::Value =
            serde_json::from_str(reqs[1].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["videoId"], "seed-123");
        assert_eq!(body["playlistId"], "RDAMVMseed-123");
        assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(body["context"]["client"]["visitorData"], "CgtMusicVisitor");

        let http_429 = Arc::new(MockHttpClient::new(vec![status_resp(
            429,
            vec![("Retry-After", "5")],
        )]));
        let (provider_429, _) = make_provider(http_429);
        assert_eq!(
            provider_429.fetch_radio_tracks("seed-1").unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(5_000),
                recoverable: true,
            }
        );

        let http_500 = Arc::new(MockHttpClient::new(vec![
            status_resp(500, vec![]),
            status_resp(500, vec![]),
            status_resp(500, vec![]),
            status_resp(500, vec![]),
        ]));
        let (provider_500, _) = make_provider(http_500);
        assert!(matches!(
            provider_500.fetch_radio_tracks("seed-1").unwrap_err(),
            PlaybackError::SourceResolutionFailed {
                recoverable: true,
                ..
            }
        ));

        let http_403_v4 = Arc::new(MockHttpClient::new(vec![
            status_resp(403, vec![]),
            ok_json(next_ok),
        ]));
        let (provider_403, _) = make_provider(http_403_v4.clone());
        let tracks_v4 = provider_403.fetch_radio_tracks("seed-v4").unwrap();
        assert_eq!(tracks_v4.len(), 1);
        assert_eq!(http_403_v4.recorded()[1].ip_mode, IpMode::ForceIpv4);
    }

    #[test]
    fn skips_opus_only_client_to_aac_and_falls_back_to_opus_only_when_no_decodable_stream() {
        // 1. Legacy Symphonia path: Client 1 (VISIONOS) returns Opus only -> saved as fallback, continues to Client 2 (IOS_PRODUCER) which returns AAC!
        let http_prefer_aac = Arc::new(MockHttpClient::new(vec![
            ok_json(&player_ok_json(
                "https://cdn.example/vision-opus?expire=1800000000",
            )),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/producer-aac?expire=1800000000",
            )),
        ]));
        let (provider_aac, _) = make_provider(http_prefer_aac.clone());
        let resolved_aac = provider_aac.resolve_stream(&track_id()).unwrap();
        assert_eq!(resolved_aac.codec, AudioCodec::Aac);
        assert_eq!(
            resolved_aac.uri,
            "https://cdn.example/producer-aac?expire=1800000000"
        );
        assert_eq!(stream_winning_client(&resolved_aac), Some("IOS_PRODUCER"));
        assert_eq!(
            provider_aac.last_working_client(),
            Some(InnerTubeClient::IosProducer)
        );
        assert_eq!(http_prefer_aac.recorded().len(), 2);

        // 2. Client 1 (VISIONOS) returns Opus only, all subsequent clients fail -> falls back to VISIONOS Opus!
        let mut fallback_responses = vec![ok_json(&player_ok_json(
            "https://cdn.example/vision-opus-fallback?expire=1800000000",
        ))];
        for _ in 1..INNERTUBE_CASCADE.len() {
            fallback_responses.push(ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#));
        }
        let http_opus_fallback = Arc::new(MockHttpClient::new(fallback_responses));
        let (provider_opus, _) = make_provider(http_opus_fallback.clone());
        let resolved_opus = provider_opus.resolve_stream(&track_id()).unwrap();
        assert_eq!(resolved_opus.codec, AudioCodec::Opus);
        assert_eq!(
            resolved_opus.uri,
            "https://cdn.example/vision-opus-fallback?expire=1800000000"
        );
        assert_eq!(stream_winning_client(&resolved_opus), Some("VISIONOS"));
        assert_eq!(
            provider_opus.last_working_client(),
            Some(InnerTubeClient::VisionOs)
        );
        assert_eq!(http_opus_fallback.recorded().len(), INNERTUBE_CASCADE.len());
    }

    #[test]
    fn patch1_fast_path_skips_blocking_visitor_prefetch_and_caches_stream_until_expiry_margin() {
        let clock = Arc::new(MockClock::new(1_700_000_000_000));
        let expire_secs = (1_700_000_000_000_u64 + STREAM_EXPIRY_MARGIN_MS + 60_000) / 1_000;
        let url_first = format!("https://cdn.example/visionos-opus?itag=251&expire={expire_secs}");
        let url_second = format!(
            "https://cdn.example/visionos-refreshed?itag=251&expire={}",
            expire_secs + 3_600
        );
        let http = Arc::new(MockHttpClient::new(vec![
            ok_json(&player_ok_json(&url_first)),
            ok_json(&player_ok_json(&url_second)),
        ]));
        // Default visitor_data_fetch_enabled = true: MUST NOT block with /visitor_id before VISIONOS.
        let provider = YouTubeAudioSourceProvider::new(http.clone())
            .with_clock(clock.clone())
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test");

        let first = provider.resolve_stream_native(&track_id(), &[]).unwrap();
        assert_eq!(first.codec, AudioCodec::Opus);
        assert_eq!(first.uri, url_first);
        assert_eq!(stream_winning_client(&first), Some("VISIONOS"));
        assert_eq!(http.recorded().len(), 1);
        assert!(http.recorded()[0]
            .body
            .as_deref()
            .unwrap()
            .contains("VISIONOS"));

        // Second resolution within (expire - 5 min) MUST hit in-memory cache (0 new HTTP calls).
        let cached = provider.resolve_stream_native(&track_id(), &[]).unwrap();
        assert_eq!(cached.uri, url_first);
        assert_eq!(http.recorded().len(), 1);

        // Advance into the 5-minute expiry margin -> MUST refresh from network.
        clock.advance(60_000);
        let refreshed = provider.resolve_stream_native(&track_id(), &[]).unwrap();
        assert_eq!(refreshed.uri, url_second);
        assert_eq!(http.recorded().len(), 2);
    }

    #[test]
    fn patch1_visionos_hls_group_234_activates_on_visionos_exclusion_then_falls_back_to_ios_producer(
    ) {
        let hls_player_json = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "hlsManifestUrl": "https://manifest.googlevideo.com/api/manifest/hls_variant/expire/1800000900/index.m3u8",
                "adaptiveFormats": [{
                    "itag": 251,
                    "url": "https://cdn.example/vision-progressive?expire=1800000900",
                    "mimeType": "audio/webm; codecs=\"opus\"",
                    "bitrate": 160000
                }]
            }
        }"#;
        let master_m3u8 = concat!(
            "#EXTM3U\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"Original\",DEFAULT=YES,URI=\"https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1800000900/itag/234/index.m3u8\"\n",
        );
        let http = Arc::new(MockHttpClient::new(vec![
            // 1. Progressive VISIONOS excluded -> tries VISIONOS HLS (/player + master m3u8)
            ok_json(hls_player_json),
            Ok(HttpResponse {
                status: 200,
                headers: vec![(
                    "Content-Type".to_string(),
                    "application/vnd.apple.mpegurl".to_string(),
                )],
                body: master_m3u8.to_string(),
            }),
            // 2. Both VISIONOS and VISIONOS_HLS excluded -> falls back to IOS_PRODUCER!
            ok_json(&player_ok_aac_json(
                "https://cdn.example/ios-producer-fallback?expire=1800000900",
            )),
        ]));
        let (provider, _) = make_provider(http.clone());

        let hls_source = provider
            .resolve_stream_native(&track_id(), &["VISIONOS"])
            .unwrap();
        assert!(provider.is_visionos_hls_preferred());
        assert_eq!(stream_winning_client(&hls_source), Some("VISIONOS_HLS"));
        assert_eq!(
            hls_source.uri,
            "https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1800000900/itag/234/index.m3u8"
        );
        let resolved_dto = crate::domain::ResolvedStreamSource::from_stream_source(hls_source, 180_000);
        assert_eq!(resolved_dto.mime_type, "application/x-mpegURL");

        let producer_source = provider
            .resolve_stream_native(&track_id(), &["VISIONOS", "VISIONOS_HLS"])
            .unwrap();
        assert!(!provider.is_visionos_hls_preferred());
        assert_eq!(
            stream_winning_client(&producer_source),
            Some("IOS_PRODUCER")
        );
        assert_eq!(
            producer_source.uri,
            "https://cdn.example/ios-producer-fallback?expire=1800000900"
        );
    }

    #[test]
    fn patch3_propagates_sapisidhash_dynamic_locale_and_preserves_classified_error() {
        let session =
            YouTubeAuthSession::parse("SID=sid_val; __Secure-3PAPISID=sap_secret_val").unwrap();

        // 1. Dynamic locale + SAPISIDHASH on /search and authenticated WEB_REMIX /player fallback.
        let mut responses = vec![
            // /search response
            ok_json(r#"{"contents":[]}"#),
        ];
        // All 5 native clients fail with LOGIN_REQUIRED -> falls back to authenticated WEB_REMIX!
        for _ in 0..INNERTUBE_CASCADE.len() {
            responses.push(ok_json(
                r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm your age"}}"#,
            ));
        }
        responses.push(ok_json(&player_ok_aac_json(
            "https://cdn.example/auth-remix?expire=1800000000",
        )));

        let http = Arc::new(MockHttpClient::new(responses));
        let (provider, _) = make_provider(http.clone());
        provider.update_auth_session(Some(session));
        provider.update_locale("es", "PE");

        let _ = provider.search("soda stereo").unwrap();
        let resolved = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(stream_winning_client(&resolved), Some("WEB_REMIX"));

        let reqs = http.recorded();
        // /search request has dynamic es/PE locale + SAPISIDHASH + X-Origin
        assert!(reqs[0].body.as_deref().unwrap().contains(r#""hl":"es""#));
        assert!(reqs[0].body.as_deref().unwrap().contains(r#""gl":"PE""#));
        assert!(reqs[0]
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v.starts_with("SAPISIDHASH ")));
        assert!(reqs[0]
            .headers
            .iter()
            .any(|(k, v)| k == "X-Origin" && v == "https://www.youtube.com"));

        // Final WEB_REMIX /player request carries SAPISIDHASH + X-Origin for music.youtube.com
        let remix_req = reqs.last().unwrap();
        assert!(remix_req.body.as_deref().unwrap().contains(r#""hl":"es""#));
        assert!(remix_req.body.as_deref().unwrap().contains(r#""gl":"PE""#));
        assert!(remix_req
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v.starts_with("SAPISIDHASH ")));
        assert!(remix_req
            .headers
            .iter()
            .any(|(k, v)| k == "X-Origin" && v == YOUTUBE_MUSIC_ORIGIN));

        // 2. When cascade fails with a specific playability error (e.g. GeoBlocked on VISIONOS
        //    followed by generic ERROR on later clients), the classified error is preserved!
        let mut geo_responses = vec![ok_json(
            r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"The uploader has not made this video available in your country"}}"#,
        )];
        for _ in 1..INNERTUBE_CASCADE.len() {
            geo_responses.push(ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#));
        }
        let http_geo = Arc::new(MockHttpClient::new(geo_responses));
        let (provider_geo, _) = make_provider(http_geo);
        let err = provider_geo.resolve_stream(&track_id()).unwrap_err();
        assert_eq!(err.to_dto().code, PlaybackErrorCode::GeoBlocked);
    }

    #[test]
    fn patch4_single_flight_coalesces_concurrent_resolutions_for_same_track() {
        struct SlowSingleFlightHttp {
            calls: AtomicUsize,
        }
        impl HttpClient for SlowSingleFlightHttp {
            fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                unreachable!("player resolution uses POST")
            }
            fn post(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(60));
                ok_json(&player_ok_json(
                    "https://cdn.example/coalesced-opus?itag=251&expire=1900000000",
                ))
            }
        }

        let http = Arc::new(SlowSingleFlightHttp {
            calls: AtomicUsize::new(0),
        });
        let provider = Arc::new(
            YouTubeAudioSourceProvider::new(http.clone())
                .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
                .with_sleeper(Arc::new(MockSleeper::new()))
                .with_base_url("https://yt.test")
                .with_visitor_data_fetch_enabled(false),
        );

        let p1 = Arc::clone(&provider);
        let p2 = Arc::clone(&provider);
        let t = track_id();
        let t1 = t.clone();
        let t2 = t.clone();
        let h1 = thread::spawn(move || p1.resolve_stream_native(&t1, &[]).unwrap());
        thread::sleep(Duration::from_millis(10));
        let h2 = thread::spawn(move || p2.resolve_stream_native(&t2, &[]).unwrap());

        let s1 = h1.join().unwrap();
        let s2 = h2.join().unwrap();
        assert_eq!(s1.uri, s2.uri);
        assert_eq!(
            http.calls.load(Ordering::SeqCst),
            1,
            "concurrent resolutions for the same track MUST coalesce into 1 HTTP request"
        );
    }

    #[test]
    fn patch4_generation_cancels_stale_cascade_and_prefetch_warms_cache_without_cancelling_active()
    {
        // 1. Stale cascade aborts immediately after generation bump instead of burning all 5 clients.
        struct CancellingCascadeHttp {
            calls: AtomicUsize,
            provider_gen: Mutex<Option<Arc<YouTubeAudioSourceProvider>>>,
        }
        impl HttpClient for CancellingCascadeHttp {
            fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                unreachable!()
            }
            fn post(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 {
                    if let Some(p) = self.provider_gen.lock().unwrap().as_ref() {
                        p.advance_resolution_generation();
                    }
                }
                ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#)
            }
        }

        let cancel_http = Arc::new(CancellingCascadeHttp {
            calls: AtomicUsize::new(0),
            provider_gen: Mutex::new(None),
        });
        let cancel_provider = Arc::new(
            YouTubeAudioSourceProvider::new(cancel_http.clone())
                .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
                .with_sleeper(Arc::new(MockSleeper::new()))
                .with_base_url("https://yt.test")
                .with_visitor_data_fetch_enabled(false),
        );
        *cancel_http.provider_gen.lock().unwrap() = Some(Arc::clone(&cancel_provider));

        let err = cancel_provider
            .resolve_stream_native(&track_id(), &[])
            .unwrap_err();
        assert!(err.to_string().contains("cancelled"));
        assert_eq!(cancel_http.calls.load(Ordering::SeqCst), 1);

        // 2. prefetch_stream_native populates cache so subsequent resolve_stream_native is 0 HTTP calls.
        let http = Arc::new(MockHttpClient::new(vec![ok_json(&player_ok_json(
            "https://cdn.example/prefetched-n1?itag=251&expire=1900000000",
        ))]));
        let (provider, _) = make_provider(http.clone());
        let next_id = TrackId {
            provider: ProviderId::YouTube,
            external_id: "track-n-plus-1".to_string(),
        };
        let gen_before = provider.current_resolution_generation();
        assert!(provider.prefetch_stream_native(&next_id).unwrap());
        assert_eq!(provider.current_resolution_generation(), gen_before);
        let resolved = provider.resolve_stream_native(&next_id, &[]).unwrap();
        assert_eq!(
            resolved.uri,
            "https://cdn.example/prefetched-n1?itag=251&expire=1900000000"
        );
        assert_eq!(http.recorded().len(), 1);
    }
}
