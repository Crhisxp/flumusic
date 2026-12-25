use std::sync::Arc;

use crate::domain::{PlaybackError, ProviderId, SearchResult, StreamSource, TrackId};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse, IpMode};

use super::innertube::{
    build_innertube_request, build_player_payload, build_search_payload, parse_player_response,
    parse_search_response, InnerTubeClient, INNERTUBE_BASE_URL, INNERTUBE_CASCADE,
    INNERTUBE_PLAYER_PATH, INNERTUBE_SEARCH_PATH,
};
use super::resilience::{
    is_stream_usable, rate_limited_error, retry_with_backoff, send_with_backoff, Clock,
    DefaultJitter, JitterStrategy, ResolutionLimiter, Sleeper, StdSleeper, SystemClock,
    MAX_CONCURRENT_RESOLUTIONS,
};
use super::{AudioSourceProvider, PoTokenProvider};

/// YouTube InnerTube implementation of `AudioSourceProvider` with client cascade,
/// optional PO token injection, IPv6 -> IPv4 fallback, backoff, expiry checks,
/// and single reactive stream renewal.
pub struct YouTubeAudioSourceProvider {
    http: Arc<dyn HttpClient>,
    po_token_provider: Option<Arc<dyn PoTokenProvider>>,
    base_url: String,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    jitter: Arc<dyn JitterStrategy>,
    limiter: ResolutionLimiter,
}

impl YouTubeAudioSourceProvider {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self {
            http,
            po_token_provider: None,
            base_url: INNERTUBE_BASE_URL.to_string(),
            clock: Arc::new(SystemClock {}),
            sleeper: Arc::new(StdSleeper {}),
            jitter: Arc::new(DefaultJitter {}),
            limiter: ResolutionLimiter::new(MAX_CONCURRENT_RESOLUTIONS),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn with_po_token_provider(mut self, provider: Option<Arc<dyn PoTokenProvider>>) -> Self {
        self.po_token_provider = provider;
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

        let renewed = match self.resolve_stream(&source.track_id) {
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
    ) -> Result<HttpResponse, PlaybackError> {
        if request.ip_mode == IpMode::ForceIpv4 {
            return send_with_backoff(
                self.http.as_ref(),
                request,
                &ProviderId::YouTube,
                self.sleeper.as_ref(),
                self.jitter.as_ref(),
            );
        }

        let first = self.http.send(request);
        match first {
            Ok(response) if response.status == 429 => {
                Err(rate_limited_error(ProviderId::YouTube, &response))
            }
            Ok(response) if response.status == 403 => {
                let ipv4_request = request.clone().with_ip_mode(IpMode::ForceIpv4);
                send_with_backoff(
                    self.http.as_ref(),
                    &ipv4_request,
                    &ProviderId::YouTube,
                    self.sleeper.as_ref(),
                    self.jitter.as_ref(),
                )
            }
            Err(PlaybackError::NetworkUnavailable { .. }) => {
                let ipv4_request = request.clone().with_ip_mode(IpMode::ForceIpv4);
                send_with_backoff(
                    self.http.as_ref(),
                    &ipv4_request,
                    &ProviderId::YouTube,
                    self.sleeper.as_ref(),
                    self.jitter.as_ref(),
                )
            }
            other => retry_with_backoff(
                self.http.as_ref(),
                request,
                &ProviderId::YouTube,
                self.sleeper.as_ref(),
                self.jitter.as_ref(),
                0,
                other,
            ),
        }
    }

    fn fetch_po_token(&self, video_id: &str) -> Result<Option<String>, PlaybackError> {
        let Some(provider) = &self.po_token_provider else {
            return Ok(None);
        };
        match provider.fetch_po_token(video_id) {
            Ok(token) => Ok(token),
            Err(err @ PlaybackError::RateLimited { .. }) => Err(err),
            Err(_) => Ok(None),
        }
    }
}

impl AudioSourceProvider for YouTubeAudioSourceProvider {
    fn provider_id(&self) -> ProviderId {
        ProviderId::YouTube
    }

    fn search(&self, query: &str) -> Result<SearchResult, PlaybackError> {
        let payload = build_search_payload(query, InnerTubeClient::Web);
        let request = build_innertube_request(
            &self.base_url,
            INNERTUBE_SEARCH_PATH,
            InnerTubeClient::Web,
            payload,
        );
        let response = self.execute_with_ip_fallback(&request)?;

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
        let video_id = &track_id.external_id;
        let mut last_error = PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: "innertube client cascade exhausted".to_string(),
            recoverable: true,
        };

        for client in INNERTUBE_CASCADE {
            let po_token = if client == InnerTubeClient::Web {
                self.fetch_po_token(video_id)?
            } else {
                None
            };

            let payload = build_player_payload(video_id, client, po_token.as_deref());
            let request =
                build_innertube_request(&self.base_url, INNERTUBE_PLAYER_PATH, client, payload);
            let response = self.execute_with_ip_fallback(&request)?;

            match response.status {
                429 => return Err(rate_limited_error(ProviderId::YouTube, &response)),
                400 | 404 => {
                    return Err(PlaybackError::SourceResolutionFailed {
                        provider: ProviderId::YouTube,
                        detail: format!(
                            "innertube /player ({}) returned HTTP {}",
                            client.client_name(),
                            response.status
                        ),
                        recoverable: false,
                    });
                }
                200 => match parse_player_response(&response.body, track_id, client) {
                    Ok(source) => return Ok(source),
                    Err(err) => last_error = err,
                },
                status => {
                    last_error = PlaybackError::SourceResolutionFailed {
                        provider: ProviderId::YouTube,
                        detail: format!(
                            "innertube /player ({}) returned HTTP {status}",
                            client.client_name()
                        ),
                        recoverable: true,
                    };
                }
            }
        }

        Err(last_error)
    }
}

fn build_stream_request(source: &StreamSource, range_header: Option<&str>) -> HttpRequest {
    let mut request = HttpRequest::get(&source.uri);
    for (name, value) in &source.headers {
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::thread;
    use std::time::Duration;

    use crate::domain::{AudioCodec, AudioQuality};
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

    struct MockClock(u64);

    impl Clock for MockClock {
        fn now_epoch_ms(&self) -> u64 {
            self.0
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
            ok_json(&player_ok_json(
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

    fn make_provider(http: Arc<dyn HttpClient>) -> (YouTubeAudioSourceProvider, Arc<MockSleeper>) {
        let sleeper = Arc::new(MockSleeper::new());
        let provider = YouTubeAudioSourceProvider::new(http)
            .with_clock(Arc::new(MockClock(1_700_000_000_000)))
            .with_sleeper(sleeper.clone())
            .with_jitter(Arc::new(DefaultJitter {}))
            .with_base_url("https://yt.test/");
        (provider, sleeper)
    }

    #[test]
    fn web_client_succeeds_with_po_token_injected() {
        let http = Arc::new(MockHttpClient::new(vec![ok_json(&player_ok_json(
            "https://cdn.example/stream?expire=1800000000",
        ))]));
        let (provider, sleeper) = make_provider(http.clone());
        let provider = provider.with_po_token_provider(Some(Arc::new(MockPoTokenProvider(Ok(
            Some("token-xyz".to_string()),
        )))));

        assert_eq!(provider.provider_id(), ProviderId::YouTube);
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.codec, AudioCodec::Opus);
        assert_eq!(source.quality, AudioQuality::High);
        assert_eq!(source.expires_at_epoch_ms, Some(1_800_000_000_000));
        assert!(sleeper.recorded().is_empty());

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method, HttpMethod::Post);
        assert_eq!(reqs[0].url, "https://yt.test/youtubei/v1/player");
        assert_eq!(reqs[0].ip_mode, IpMode::Auto);
        let body = reqs[0].body.as_deref().unwrap();
        assert!(body.contains("WEB"));
        assert!(body.contains("token-xyz"));
    }

    #[test]
    fn cascades_web_to_tv_html5_simply_to_vision_os_and_reports_total_failure() {
        let http_tv = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED"}}"#),
            ok_json(&player_ok_json("https://cdn.example/tv?expire=1800000000")),
        ]));
        let (provider, _) = make_provider(http_tv.clone());
        let provider = provider.with_po_token_provider(Some(Arc::new(MockPoTokenProvider(Err(
            PlaybackError::NetworkUnavailable {
                detail: "po token service down".to_string(),
                recoverable: true,
            },
        )))));
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.uri, "https://cdn.example/tv?expire=1800000000");

        let reqs = http_tv.recorded();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].body.as_deref().unwrap().contains("WEB"));
        assert!(reqs[1].body.as_deref().unwrap().contains("TVHTML5_SIMPLY"));

        let http_vision = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(r#"{"playabilityStatus":{"status":"UNPLAYABLE"}}"#),
            ok_json(&player_ok_json(
                "https://cdn.example/vision?expire=1800000000",
            )),
        ]));
        let (provider, _) = make_provider(http_vision.clone());
        let source = provider.resolve_stream(&track_id()).unwrap();
        assert_eq!(source.uri, "https://cdn.example/vision?expire=1800000000");
        assert!(http_vision.recorded()[2]
            .body
            .as_deref()
            .unwrap()
            .contains("VISIONOS"));

        let http_fail = Arc::new(MockHttpClient::new(vec![
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
            ok_json(r#"{"playabilityStatus":{"status":"ERROR"}}"#),
        ]));
        let (provider, _) = make_provider(http_fail);
        let err = provider.resolve_stream(&track_id()).unwrap_err();
        assert!(matches!(err, PlaybackError::SourceResolutionFailed { .. }));
    }

    #[test]
    fn falls_back_from_ipv6_auto_to_force_ipv4_on_403_and_network_error() {
        let http_403 = Arc::new(MockHttpClient::new(vec![
            status_resp(403, vec![]),
            ok_json(&player_ok_json("https://cdn.example/v4?expire=1800000000")),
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
            ok_json(&player_ok_json(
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
    fn fails_fast_on_400_404_and_429_without_cascade_or_retry() {
        for status in [400_u16, 404_u16] {
            let http = Arc::new(MockHttpClient::new(vec![status_resp(status, vec![])]));
            let (provider, sleeper) = make_provider(http.clone());
            let err = provider.resolve_stream(&track_id()).unwrap_err();
            assert!(matches!(
                err,
                PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    recoverable: false,
                    ..
                }
            ));
            assert_eq!(http.recorded().len(), 1);
            assert!(sleeper.recorded().is_empty());
        }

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
        let http_refresh = Arc::new(MockHttpClient::new(vec![ok_json(&player_ok_json(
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
                ok_json(&player_ok_json(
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
            ok_json(&player_ok_json(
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

        // Renewal resolution fails -> StreamExpired
        let http_renew_fail = Arc::new(MockHttpClient::new(vec![
            status_resp(410, vec![]),
            status_resp(404, vec![]),
        ]));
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
            assert_eq!(handle.join().unwrap().codec, AudioCodec::Opus);
        }

        assert!(http.peak.load(Ordering::SeqCst) <= MAX_CONCURRENT_RESOLUTIONS);
        assert_eq!(http.active.load(Ordering::SeqCst), 0);
    }
}
