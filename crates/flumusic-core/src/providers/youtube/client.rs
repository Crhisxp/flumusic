use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::domain::{
    AudioCodec, PlaybackError, ProviderId, SearchResult, StreamSource, Track, TrackId,
};
use crate::logging;
use crate::providers::http::{
    is_internal_stream_header, set_stream_ip_mode, set_stream_winning_client, stream_ip_mode,
    stream_winning_client, HttpClient, HttpRequest, HttpResponse, IpMode,
};

/// Default TTL (10 minutes) for per-track temporary InnerTube client blacklist entries.
pub const DEFAULT_CLIENT_BLACKLIST_TTL_MS: u64 = 10 * 60 * 1_000;

use super::innertube::{
    build_innertube_request_with_options, build_player_payload_with_context, build_search_payload,
    build_visitor_id_payload, extract_http_error_summary, parse_player_response_with_diagnostics,
    parse_search_response, parse_sw_js_data_visitor_data, parse_visitor_id_response,
    InnerTubeClient, PlayerResponseDiagnostics, DEFAULT_VISITOR_DATA_TTL_MS, INNERTUBE_BASE_URL,
    INNERTUBE_CASCADE, INNERTUBE_PLAYER_PATH, INNERTUBE_SEARCH_PATH, INNERTUBE_VISITOR_ID_PATH,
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

    fn ordered_cascade(&self, blacklisted_clients: &HashSet<String>) -> Vec<InnerTubeClient> {
        let mut ordered = Vec::with_capacity(INNERTUBE_CASCADE.len());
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
        ordered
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
    ) -> Result<StreamSource, PlaybackError> {
        let visitor_data = self.resolve_visitor_data(IpMode::Auto);

        match self.resolve_with_cascade(
            track_id,
            visitor_data.as_deref(),
            IpMode::Auto,
            blacklisted_clients,
        )? {
            CascadeAttempt::Resolved(source) => Ok(source),
            CascadeAttempt::Failed {
                last_error,
                saw_antibot_on_auto,
            } => {
                if !saw_antibot_on_auto {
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
                )? {
                    CascadeAttempt::Resolved(source) => Ok(source),
                    CascadeAttempt::Failed { last_error, .. } => Err(last_error),
                }
            }
        }
    }

    fn resolve_with_cascade(
        &self,
        track_id: &TrackId,
        visitor_data: Option<&str>,
        ip_mode: IpMode,
        blacklisted_clients: &HashSet<String>,
    ) -> Result<CascadeAttempt, PlaybackError> {
        let video_id = &track_id.external_id;
        let cookie = self.normalized_cookie();
        let mut active_visitor_data = visitor_data;
        let mut last_error = PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: "innertube client cascade exhausted".to_string(),
            recoverable: true,
        };
        let mut saw_antibot_on_auto = false;
        let mut opus_fallback: Option<(
            StreamSource,
            InnerTubeClient,
            IpMode,
            PlayerResponseDiagnostics,
        )> = None;

        for client in self.ordered_cascade(blacklisted_clients) {
            let po_token = if client.supports_po_token() {
                self.fetch_po_token(video_id)?
            } else {
                None
            };

            let mut retried_without_visitor_data = false;

            loop {
                logging::debug(&format!(
                    "innertube /player request client={} ip_mode={ip_mode:?} has_po_token={} has_visitor_data={} has_cookie={}",
                    client.client_name(),
                    po_token.is_some(),
                    active_visitor_data.is_some(),
                    cookie.is_some(),
                ));

                let payload = build_player_payload_with_context(
                    video_id,
                    client,
                    po_token.as_deref(),
                    active_visitor_data,
                );
                let request = build_innertube_request_with_options(
                    &self.base_url,
                    INNERTUBE_PLAYER_PATH,
                    client,
                    payload,
                    active_visitor_data,
                    cookie,
                )
                .with_ip_mode(ip_mode);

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
                    parse_player_response_with_diagnostics(&response.body, track_id, client)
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

                            if source.codec == AudioCodec::Opus {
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
            last_error,
            saw_antibot_on_auto,
        })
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
        let payload = build_search_payload(query, InnerTubeClient::Web);
        let cached_vd = self.cached_visitor_data();
        let request = build_innertube_request_with_options(
            &self.base_url,
            INNERTUBE_SEARCH_PATH,
            InnerTubeClient::Web,
            payload,
            cached_vd.as_deref(),
            self.normalized_cookie(),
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
        let _permit = self.limiter.acquire();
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
        self.resolve_stream_with_blacklist(track_id, &blacklisted)
    }

    fn resolve_stream_excluding(
        &self,
        track_id: &TrackId,
        excluded_clients: &[&str],
    ) -> Result<StreamSource, PlaybackError> {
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
        self.resolve_stream_with_blacklist(track_id, &blacklisted)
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
        let request = build_music_next_request(
            &self.music_base_url,
            payload,
            visitor_data.as_deref(),
            self.normalized_cookie(),
        );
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
    fn android_vr_first_and_web_client_receives_po_token_when_cascading() {
        let mut responses = Vec::new();
        for _ in 0..(INNERTUBE_CASCADE.len() - 1) {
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
        assert_eq!(reqs.len(), INNERTUBE_CASCADE.len());
        assert_eq!(reqs[0].method, HttpMethod::Post);
        assert_eq!(reqs[0].url, "https://yt.test/youtubei/v1/player");
        assert_eq!(reqs[0].ip_mode, IpMode::Auto);
        assert!(reqs[0].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(!reqs[0].body.as_deref().unwrap().contains("token-xyz"));

        let web_req = &reqs[INNERTUBE_CASCADE.len() - 1];
        let body = web_req.body.as_deref().unwrap();
        assert!(body.contains(r#""clientName":"WEB""#));
        assert!(body.contains("token-xyz"));
    }

    #[test]
    fn cascades_full_m5f_list_and_reports_total_failure() {
        let http_vision_os = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-os?expire=1800000000",
            )),
        ]));
        let (provider, _) = make_provider(http_vision_os.clone());
        let provider = provider.with_po_token_provider(Some(Arc::new(MockPoTokenProvider(Err(
            PlaybackError::NetworkUnavailable {
                detail: "po token service down".to_string(),
                recoverable: true,
            },
        )))));
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(
            source.uri,
            "https://cdn.example/vision-os?expire=1800000000"
        );
        assert_eq!(stream_winning_client(&source), Some("VISIONOS"));
        assert_eq!(stream_ip_mode(&source), IpMode::Auto);
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::VisionOs)
        );

        let reqs = http_vision_os.recorded();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[1].body.as_deref().unwrap().contains("VISIONOS"));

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
        let vision_direct = player_ok_aac_json("https://cdn.example/itag140?expire=1800000000");

        let http = Arc::new(MockHttpClient::new(vec![
            ok_json(cipher_mp4),
            ok_json(&vision_direct),
        ]));
        let (provider, _) = make_provider(http.clone());
        let source = provider.resolve_stream(&track_id()).unwrap();

        assert_eq!(source.uri, "https://cdn.example/itag140?expire=1800000000");
        assert_eq!(source.codec, AudioCodec::Aac);
        assert!(source.headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("user-agent") && v == InnerTubeClient::VisionOs.user_agent()
        }));
        assert!(!source
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("origin") || k.eq_ignore_ascii_case("referer")));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[1].body.as_deref().unwrap().contains("VISIONOS"));
    }

    #[test]
    fn visitor_data_fetches_from_visitor_id_falls_back_to_sw_js_data_caches_with_ttl_and_degrades()
    {
        // 1. Primary POST /youtubei/v1/visitor_id succeeds and caches across calls within TTL.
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

        let _ = provider.resolve_stream(&track_id()).unwrap();
        // Second call within TTL must reuse cached visitorData without hitting /visitor_id.
        clock.advance(59_999);
        let _ = provider.resolve_stream(&track_id()).unwrap();
        // Advance past TTL -> must re-fetch; /visitor_id fails -> falls back to /sw.js_data.
        clock.advance(1);
        let _ = provider.resolve_stream(&track_id()).unwrap();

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
        for _ in 0..4 {
            responses.push(ok_json(
                r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot visitorData=SECRET_ECHO"}}"#,
            ));
        }
        // WebEmbeddedPlayer (5th in cascade after VisionOs, AndroidVr, Android, TvHtml5SimplyEmbeddedPlayer) succeeds and supports po_token.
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

        let web_embed_req = &reqs[5];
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
        assert_eq!(attempt_logs.len(), 5);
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
            // 3. POST /youtubei/v1/player (ANDROID_VR) -> cipher only
            // 4. POST /youtubei/v1/player (ANDROID) -> direct AAC URL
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

        let source = provider.resolve_stream(&track_id()).unwrap();
        let captured = handle.join().unwrap();

        assert_eq!(source.codec, AudioCodec::Aac);
        assert!(source.uri.contains("/media.m4a"));
        assert_eq!(captured.len(), 4);
        assert!(captured[0].starts_with("POST /youtubei/v1/visitor_id"));
        assert!(captured[1].starts_with("GET /sw.js_data"));
        assert!(captured[2].contains("ANDROID_VR"));
        assert!(captured[2]
            .to_ascii_lowercase()
            .contains("x-goog-visitor-id: cgtlocaltcpvisitor"));
        assert!(captured[2]
            .to_ascii_lowercase()
            .contains("cookie: sid=local_cookie"));
        assert!(!captured[2].to_ascii_lowercase().contains("origin:"));
        assert!(captured[3].contains("VISIONOS"));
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
        // 1. HTTP 400 with visitorData invalidates cached visitorData and retries same client without it.
        let http_bad_vd = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"responseContext":{"visitorData":"CgtBadVisitorToken"}}"#),
            Ok(HttpResponse {
                status: 400,
                headers: Vec::new(),
                body: r#"{"error":{"code":400,"status":"FAILED_PRECONDITION","message":"Precondition check failed."}}"#
                    .to_string(),
            }),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vr-no-vd?expire=1800000000",
            )),
        ]));
        let provider_vd = YouTubeAudioSourceProvider::new(http_bad_vd.clone())
            .with_clock(Arc::new(MockClock::new(1_700_000_000_000)))
            .with_sleeper(Arc::new(MockSleeper::new()))
            .with_base_url("https://yt.test");
        let (res_vd, logs_vd) = logging::capture_logs(|| provider_vd.resolve_stream(&track_id()));
        let source_vd = res_vd.unwrap();
        assert_eq!(source_vd.codec, AudioCodec::Aac);
        assert_eq!(stream_winning_client(&source_vd), Some("ANDROID_VR"));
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

        // 2. HTTP 400 then 404 without visitorData logs reason and continues cascade to next client (IOS).
        let http_400_404 = Arc::new(MockHttpClient::new(vec![
            Ok(HttpResponse {
                status: 400,
                headers: Vec::new(),
                body: r#"{"error":{"code":400,"message":"Invalid client"}}"#.to_string(),
            }),
            status_resp(404, vec![]),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/ios-after-400?expire=1800000000",
            )),
        ]));
        let (provider_cascade, sleeper) = make_provider(http_400_404.clone());
        provider_cascade.set_last_working_client(Some(InnerTubeClient::AndroidVr));
        let (res_cascade, logs_cascade) =
            logging::capture_logs(|| provider_cascade.resolve_stream(&track_id()));
        let source_cascade = res_cascade.unwrap();
        assert_eq!(source_cascade.codec, AudioCodec::Aac);
        assert_eq!(stream_winning_client(&source_cascade), Some("IOS"));
        assert_eq!(
            provider_cascade.last_working_client(),
            Some(InnerTubeClient::Ios)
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
            // 1. resolve_stream_excluding(vid-123, &["ANDROID_VR"]) -> hits VISIONOS
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-os?expire=1800000000",
            )),
            // 2. Subsequent resolve_stream(vid-123) within TTL still skips ANDROID_VR -> hits VISIONOS
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-os2?expire=1800000000",
            )),
            // 3. Another track vid-other tries last_working_client (VISIONOS) first -> hits VISIONOS
            ok_json(&player_ok_aac_json(
                "https://cdn.example/other-vision?expire=1800000000",
            )),
            // 4. After TTL expires, vid-123 also tries last_working_client (VISIONOS) first;
            //    if VISIONOS fails, falls back to ANDROID_VR!
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vr-after-ttl?expire=1800000000",
            )),
            // 5. Normal resolve_stream when ALL clients are blacklisted clears blacklist and tries full cascade (from ANDROID_VR).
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
            .resolve_stream_excluding(&track_id(), &["ANDROID_VR"])
            .unwrap();
        assert_eq!(stream_winning_client(&s1), Some("VISIONOS"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::VisionOs)
        );

        clock.advance(30_000);
        let s2 = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(stream_winning_client(&s2), Some("VISIONOS"));

        let other_track = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-other".to_string(),
        };
        let s_other = provider.resolve_stream(&other_track).unwrap();
        assert_eq!(stream_winning_client(&s_other), Some("VISIONOS"));

        clock.advance(30_000);
        let s3 = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(stream_winning_client(&s3), Some("ANDROID_VR"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::AndroidVr)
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
        assert_eq!(stream_winning_client(&s_cleared), Some("ANDROID_VR"));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 6);
        assert!(reqs[0].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[1].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[2].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[3].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[4].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[5].body.as_deref().unwrap().contains("ANDROID_VR"));
    }

    #[test]
    fn remembers_last_working_client_across_tracks_without_duplication_and_clears_on_exclusion() {
        let http = Arc::new(MockHttpClient::new(vec![
            // Track 1: ANDROID_VR fails, VISIONOS fails, IOS succeeds -> last_working_client = Ios.
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t1-ios?expire=1800000000",
            )),
            // Track 2: IOS is tried FIRST (before ANDROID_VR) and succeeds in 1 request!
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t2-ios?expire=1800000000",
            )),
            // Track 2 after 403 on IOS: resolve_stream_excluding(&["IOS"]) clears last_working_client
            // and tries ANDROID_VR first, then VISIONOS (without repeating IOS).
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t2-vision?expire=1800000000",
            )),
            // Track 3: verifies VISIONOS is now remembered and tried first.
            ok_json(&player_ok_aac_json(
                "https://cdn.example/t3-vision?expire=1800000000",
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
        assert_eq!(stream_winning_client(&s1), Some("IOS"));
        assert_eq!(provider.last_working_client(), Some(InnerTubeClient::Ios));

        let s2 = provider.resolve_stream(&t2).unwrap();
        assert_eq!(stream_winning_client(&s2), Some("IOS"));

        let s2_fallback = provider.resolve_stream_excluding(&t2, &["IOS"]).unwrap();
        assert_eq!(stream_winning_client(&s2_fallback), Some("VISIONOS"));
        assert_eq!(
            provider.last_working_client(),
            Some(InnerTubeClient::VisionOs)
        );

        let s3 = provider.resolve_stream(&t3).unwrap();
        assert_eq!(stream_winning_client(&s3), Some("VISIONOS"));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 7);
        assert!(reqs[0].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[1].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[2]
            .body
            .as_deref()
            .unwrap()
            .contains(r#""clientName":"IOS""#));
        assert!(reqs[3]
            .body
            .as_deref()
            .unwrap()
            .contains(r#""clientName":"IOS""#));
        assert!(reqs[4].body.as_deref().unwrap().contains("ANDROID_VR"));
        assert!(reqs[5].body.as_deref().unwrap().contains("VISIONOS"));
        assert!(reqs[6].body.as_deref().unwrap().contains("VISIONOS"));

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
        assert!(no_dup_reqs[1]
            .body
            .as_deref()
            .unwrap()
            .contains("ANDROID_VR"));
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
        provider3.set_last_working_client(Some(InnerTubeClient::AndroidVr));
        assert!(provider3
            .resolve_stream_excluding(&t1, &["ANDROID_VR"])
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
        // 1. Client 1 (ANDROID_VR) returns Opus only -> saved as fallback, continues to Client 2 (VISIONOS) which returns AAC!
        let http_prefer_aac = Arc::new(MockHttpClient::new(vec![
            ok_json(&player_ok_json(
                "https://cdn.example/vr-opus?expire=1800000000",
            )),
            ok_json(&player_ok_aac_json(
                "https://cdn.example/vision-aac?expire=1800000000",
            )),
        ]));
        let (provider_aac, _) = make_provider(http_prefer_aac.clone());
        let resolved_aac = provider_aac.resolve_stream(&track_id()).unwrap();
        assert_eq!(resolved_aac.codec, AudioCodec::Aac);
        assert_eq!(
            resolved_aac.uri,
            "https://cdn.example/vision-aac?expire=1800000000"
        );
        assert_eq!(stream_winning_client(&resolved_aac), Some("VISIONOS"));
        assert_eq!(
            provider_aac.last_working_client(),
            Some(InnerTubeClient::VisionOs)
        );
        assert_eq!(http_prefer_aac.recorded().len(), 2);

        // 2. Client 1 (ANDROID_VR) returns Opus only, all subsequent clients fail -> falls back to ANDROID_VR Opus!
        let mut fallback_responses = vec![ok_json(&player_ok_json(
            "https://cdn.example/vr-opus-fallback?expire=1800000000",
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
            "https://cdn.example/vr-opus-fallback?expire=1800000000"
        );
        assert_eq!(stream_winning_client(&resolved_opus), Some("ANDROID_VR"));
        assert_eq!(
            provider_opus.last_working_client(),
            Some(InnerTubeClient::AndroidVr)
        );
        assert_eq!(http_opus_fallback.recorded().len(), INNERTUBE_CASCADE.len());
    }
}
