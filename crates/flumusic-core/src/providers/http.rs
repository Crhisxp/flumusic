use crate::domain::{AudioCodec, PlaybackError, ResolvedStreamSource, StreamSource};

/// Internal `StreamSource.headers` key carrying the effective [`IpMode`] used to resolve it.
pub const INTERNAL_IP_MODE_HEADER: &str = "X-Flumusic-Ip-Mode";

/// Internal `StreamSource.headers` key carrying the winning InnerTube client name.
pub const INTERNAL_CLIENT_HEADER: &str = "X-Flumusic-Client";

const INTERNAL_HEADER_PREFIX: &str = "x-flumusic-";
const IP_MODE_AUTO_VALUE: &str = "auto";
const IP_MODE_FORCE_IPV4_VALUE: &str = "force_ipv4";

/// Returns `true` for internal Flumusic metadata headers that must never be sent over HTTP.
pub fn is_internal_stream_header(name: &str) -> bool {
    name.trim()
        .get(..INTERNAL_HEADER_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(INTERNAL_HEADER_PREFIX))
}

/// Stores the effective [`IpMode`] inside `source.headers` without changing `StreamSource` ABI.
pub fn set_stream_ip_mode(source: &mut StreamSource, ip_mode: IpMode) {
    source
        .headers
        .retain(|(k, _)| !k.eq_ignore_ascii_case(INTERNAL_IP_MODE_HEADER));
    let value = match ip_mode {
        IpMode::Auto => IP_MODE_AUTO_VALUE,
        IpMode::ForceIpv4 => IP_MODE_FORCE_IPV4_VALUE,
    };
    source
        .headers
        .push((INTERNAL_IP_MODE_HEADER.to_string(), value.to_string()));
}

/// Reads the internal [`IpMode`] stored in `source.headers`, defaulting to [`IpMode::Auto`].
pub fn stream_ip_mode(source: &StreamSource) -> IpMode {
    let raw = source
        .headers
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(INTERNAL_IP_MODE_HEADER))
        .map(|(_, v)| v.trim().to_ascii_lowercase());
    match raw.as_deref() {
        Some("force_ipv4" | "forceipv4" | "ipv4") => IpMode::ForceIpv4,
        _ => IpMode::Auto,
    }
}

/// Stores the winning InnerTube client name inside `source.headers` without changing `StreamSource` ABI.
pub fn set_stream_winning_client(source: &mut StreamSource, client_name: &str) {
    source
        .headers
        .retain(|(k, _)| !k.eq_ignore_ascii_case(INTERNAL_CLIENT_HEADER));
    let trimmed = client_name.trim();
    if !trimmed.is_empty() {
        source
            .headers
            .push((INTERNAL_CLIENT_HEADER.to_string(), trimmed.to_string()));
    }
}

/// Reads the winning InnerTube client name stored in `source.headers`, if present.
pub fn stream_winning_client(source: &StreamSource) -> Option<&str> {
    source
        .headers
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(INTERNAL_CLIENT_HEADER))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
}

/// Maps an [`AudioCodec`] to its canonical MIME type for platform-native media players.
pub fn mime_type_for_codec(codec: AudioCodec) -> &'static str {
    match codec {
        AudioCodec::Aac => "audio/mp4",
        AudioCodec::Opus => "audio/webm",
        AudioCodec::Mp3 => "audio/mpeg",
        AudioCodec::Flac => "audio/flac",
        AudioCodec::Pcm => "audio/wav",
    }
}

/// Returns `true` when `url` points to an HLS playlist (`m3u8` / YouTube HLS manifest).
pub fn is_hls_stream_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains(".m3u8")
        || lower.contains("/manifest/hls_playlist/")
        || lower.contains("/manifest/hls_variant/")
}

impl ResolvedStreamSource {
    /// Converts a provider [`StreamSource`] into a [`ResolvedStreamSource`] with a mapped MIME type,
    /// extracted winning InnerTube client, and internal `X-Flumusic-*` headers stripped.
    pub fn from_stream_source(source: StreamSource, duration_ms: u64) -> Self {
        let winning_client = stream_winning_client(&source).map(str::to_string);
        let ip_mode = match stream_ip_mode(&source) {
            IpMode::Auto => IP_MODE_AUTO_VALUE.to_string(),
            IpMode::ForceIpv4 => IP_MODE_FORCE_IPV4_VALUE.to_string(),
        };
        let mime_type = if winning_client.as_deref() == Some("VISIONOS_HLS")
            || is_hls_stream_url(&source.uri)
        {
            "application/x-mpegURL".to_string()
        } else {
            mime_type_for_codec(source.codec).to_string()
        };
        let headers = source
            .headers
            .into_iter()
            .filter(|(name, _)| !is_internal_stream_header(name))
            .collect();

        Self {
            track_id: source.track_id,
            url: source.uri,
            mime_type,
            headers,
            codec: source.codec,
            quality: source.quality,
            bitrate_kbps: source.bitrate_kbps,
            sample_rate_hz: source.sample_rate_hz,
            channels: source.channels,
            duration_ms,
            expires_at_epoch_ms: source.expires_at_epoch_ms,
            winning_client,
            ip_mode,
        }
    }
}

/// Default connection timeout in milliseconds (`ADR-003` §5.2).
pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 8_000;

/// Default read timeout in milliseconds (`ADR-003` §5.2).
pub const DEFAULT_READ_TIMEOUT_MS: u64 = 12_000;

/// IP selection strategy for outgoing HTTP requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IpMode {
    #[default]
    Auto,
    ForceIpv4,
}

/// Supported HTTP methods for provider transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

/// Outgoing HTTP request descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub ip_mode: IpMode,
    pub connect_timeout_ms: u64,
    pub read_timeout_ms: u64,
}

impl HttpRequest {
    /// Creates an HTTP GET request with default timeouts and `IpMode::Auto`.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            ip_mode: IpMode::Auto,
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            read_timeout_ms: DEFAULT_READ_TIMEOUT_MS,
        }
    }

    /// Creates an HTTP POST request with a payload, default timeouts, and `IpMode::Auto`.
    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Some(body.into()),
            ip_mode: IpMode::Auto,
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            read_timeout_ms: DEFAULT_READ_TIMEOUT_MS,
        }
    }

    /// Appends a header pair to the request.
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Overrides the IP selection strategy for the request.
    pub fn with_ip_mode(mut self, ip_mode: IpMode) -> Self {
        self.ip_mode = ip_mode;
        self
    }

    /// Overrides connection and read timeouts (clamped to at least 1 ms).
    pub fn with_timeouts(mut self, connect_timeout_ms: u64, read_timeout_ms: u64) -> Self {
        self.connect_timeout_ms = connect_timeout_ms.max(1);
        self.read_timeout_ms = read_timeout_ms.max(1);
        self
    }
}

/// Incoming HTTP response payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponse {
    /// Looks up the first header matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Incoming binary HTTP response payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpBytesResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpBytesResponse {
    /// Looks up the first header matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Synchronous HTTP transport abstraction for providers.
pub trait HttpClient: Send + Sync {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError>;

    fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
        let resp = self.get(request)?;
        Ok(HttpBytesResponse {
            status: resp.status,
            headers: resp.headers,
            body: resp.body.into_bytes(),
        })
    }

    fn post(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        Err(PlaybackError::NetworkUnavailable {
            detail: "HTTP POST is not supported by this client".to_string(),
            recoverable: false,
        })
    }

    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        match request.method {
            HttpMethod::Get => self.get(request),
            HttpMethod::Post => self.post(request),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GetOnlyClient;

    impl HttpClient for GetOnlyClient {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: "ok".to_string(),
            })
        }
    }

    #[test]
    fn header_lookup_is_case_insensitive() {
        let response = HttpResponse {
            status: 429,
            headers: vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("Retry-After".to_string(), "45".to_string()),
            ],
            body: String::new(),
        };

        assert_eq!(response.header("retry-after"), Some("45"));
        assert_eq!(response.header("RETRY-AFTER"), Some("45"));
        assert_eq!(response.header("Content-Type"), Some("application/json"));
        assert_eq!(response.header("X-Missing"), None);
    }

    #[test]
    fn request_builders_set_defaults_and_overrides() {
        let get_req = HttpRequest::get("https://example.com/a")
            .with_header("User-Agent", "Flumusic")
            .with_ip_mode(IpMode::ForceIpv4)
            .with_timeouts(0, 5_000);

        assert_eq!(get_req.method, HttpMethod::Get);
        assert_eq!(get_req.url, "https://example.com/a");
        assert_eq!(get_req.body, None);
        assert_eq!(get_req.ip_mode, IpMode::ForceIpv4);
        assert_eq!(get_req.connect_timeout_ms, 1);
        assert_eq!(get_req.read_timeout_ms, 5_000);
        assert_eq!(
            get_req.headers,
            vec![("User-Agent".to_string(), "Flumusic".to_string())]
        );

        let post_req = HttpRequest::post("https://example.com/b", "{\"k\":1}");
        assert_eq!(post_req.method, HttpMethod::Post);
        assert_eq!(post_req.body.as_deref(), Some("{\"k\":1}"));
        assert_eq!(post_req.ip_mode, IpMode::default());
        assert_eq!(post_req.ip_mode, IpMode::Auto);
        assert_eq!(post_req.connect_timeout_ms, DEFAULT_CONNECT_TIMEOUT_MS);
        assert_eq!(post_req.read_timeout_ms, DEFAULT_READ_TIMEOUT_MS);
    }

    #[test]
    fn send_dispatches_get_and_default_post_errors() {
        let client = GetOnlyClient;

        let get_res = client
            .send(&HttpRequest::get("https://example.com"))
            .unwrap();
        assert_eq!(get_res.status, 200);
        assert_eq!(get_res.body, "ok");

        let post_err = client
            .send(&HttpRequest::post("https://example.com", "{}"))
            .unwrap_err();
        assert!(matches!(
            post_err,
            PlaybackError::NetworkUnavailable {
                recoverable: false,
                ..
            }
        ));
    }

    #[test]
    fn default_get_bytes_falls_back_to_get_and_supports_header_lookup() {
        let client = GetOnlyClient;
        let bytes_resp = client
            .get_bytes(&HttpRequest::get("https://example.com"))
            .unwrap();
        assert_eq!(bytes_resp.status, 200);
        assert_eq!(bytes_resp.body, b"ok");
        assert_eq!(bytes_resp.header("X-Missing"), None);

        let with_headers = HttpBytesResponse {
            status: 206,
            headers: vec![("Content-Range".to_string(), "bytes 0-1/10".to_string())],
            body: vec![1, 2],
        };
        assert_eq!(with_headers.header("content-range"), Some("bytes 0-1/10"));
    }

    #[test]
    fn internal_stream_headers_round_trip_ip_mode_and_winning_client() {
        use crate::domain::{AudioCodec, AudioQuality, ProviderId, TrackId};

        assert!(is_internal_stream_header("X-Flumusic-Ip-Mode"));
        assert!(is_internal_stream_header(" x-flumusic-client "));
        assert!(is_internal_stream_header("X-FLUMUSIC-CUSTOM"));
        assert!(!is_internal_stream_header("User-Agent"));
        assert!(!is_internal_stream_header("X-Flumusic"));

        let mut source = StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid".to_string(),
            },
            uri: "https://cdn.test/a".to_string(),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: vec![("User-Agent".to_string(), "UA".to_string())],
            expires_at_epoch_ms: None,
            is_local: false,
        };

        assert_eq!(stream_ip_mode(&source), IpMode::Auto);
        assert_eq!(stream_winning_client(&source), None);

        set_stream_ip_mode(&mut source, IpMode::ForceIpv4);
        set_stream_winning_client(&mut source, "ANDROID");
        assert_eq!(stream_ip_mode(&source), IpMode::ForceIpv4);
        assert_eq!(stream_winning_client(&source), Some("ANDROID"));

        set_stream_ip_mode(&mut source, IpMode::Auto);
        set_stream_winning_client(&mut source, "IOS");
        assert_eq!(stream_ip_mode(&source), IpMode::Auto);
        assert_eq!(stream_winning_client(&source), Some("IOS"));
        assert_eq!(
            source
                .headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(INTERNAL_IP_MODE_HEADER))
                .count(),
            1
        );
        assert_eq!(
            source
                .headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(INTERNAL_CLIENT_HEADER))
                .count(),
            1
        );
    }

    #[test]
    fn mime_type_for_codec_maps_all_codecs() {
        assert_eq!(mime_type_for_codec(AudioCodec::Aac), "audio/mp4");
        assert_eq!(mime_type_for_codec(AudioCodec::Opus), "audio/webm");
        assert_eq!(mime_type_for_codec(AudioCodec::Mp3), "audio/mpeg");
        assert_eq!(mime_type_for_codec(AudioCodec::Flac), "audio/flac");
        assert_eq!(mime_type_for_codec(AudioCodec::Pcm), "audio/wav");
    }

    #[test]
    fn resolved_stream_source_strips_internal_headers_and_extracts_winning_client() {
        use crate::domain::{AudioCodec, AudioQuality, ProviderId, TrackId};

        let track_id = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-exo".to_string(),
        };
        let mut source = StreamSource {
            track_id: track_id.clone(),
            uri: "https://cdn.test/videoplayback?id=1".to_string(),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 256,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: vec![
                ("User-Agent".to_string(), "Dalvik/2.1.0".to_string()),
                (
                    "Origin".to_string(),
                    "https://music.youtube.com".to_string(),
                ),
                (
                    "Referer".to_string(),
                    "https://music.youtube.com/".to_string(),
                ),
                (" x-flumusic-custom ".to_string(), "secret".to_string()),
            ],
            expires_at_epoch_ms: Some(1_800_000_000_000),
            is_local: false,
        };
        set_stream_ip_mode(&mut source, IpMode::ForceIpv4);
        set_stream_winning_client(&mut source, "WEB_REMIX");

        let resolved = ResolvedStreamSource::from_stream_source(source, 215_000);
        assert_eq!(resolved.track_id, track_id);
        assert_eq!(resolved.url, "https://cdn.test/videoplayback?id=1");
        assert_eq!(resolved.mime_type, "audio/mp4");
        assert_eq!(resolved.codec, AudioCodec::Aac);
        assert_eq!(resolved.quality, AudioQuality::High);
        assert_eq!(resolved.bitrate_kbps, 256);
        assert_eq!(resolved.sample_rate_hz, 44_100);
        assert_eq!(resolved.channels, 2);
        assert_eq!(resolved.duration_ms, 215_000);
        assert_eq!(resolved.expires_at_epoch_ms, Some(1_800_000_000_000));
        assert_eq!(resolved.winning_client.as_deref(), Some("WEB_REMIX"));
        assert_eq!(resolved.ip_mode, "force_ipv4");
        assert_eq!(
            resolved.headers,
            vec![
                ("User-Agent".to_string(), "Dalvik/2.1.0".to_string()),
                (
                    "Origin".to_string(),
                    "https://music.youtube.com".to_string()
                ),
                (
                    "Referer".to_string(),
                    "https://music.youtube.com/".to_string()
                ),
            ]
        );
    }

    #[test]
    fn resolved_stream_source_handles_missing_winning_client() {
        use crate::domain::{AudioCodec, AudioQuality, ProviderId, TrackId};

        let source = StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-opus".to_string(),
            },
            uri: "https://cdn.test/opus".to_string(),
            codec: AudioCodec::Opus,
            quality: AudioQuality::Standard,
            bitrate_kbps: 128,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: vec![("User-Agent".to_string(), "AndroidVR".to_string())],
            expires_at_epoch_ms: None,
            is_local: false,
        };

        let resolved = ResolvedStreamSource::from_stream_source(source, 0);
        assert_eq!(resolved.mime_type, "audio/webm");
        assert_eq!(resolved.duration_ms, 0);
        assert_eq!(resolved.winning_client, None);
        assert_eq!(resolved.ip_mode, "auto");
        assert_eq!(
            resolved.headers,
            vec![("User-Agent".to_string(), "AndroidVR".to_string())]
        );
    }
}
