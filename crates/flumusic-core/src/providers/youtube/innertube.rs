use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::{
    classify_playability_error, AudioCodec, AudioQuality, PlaybackError, PlaybackErrorCode,
    ProviderId, SearchResult, StreamSource, Track, TrackId,
};
use crate::logging;
use crate::providers::http::HttpRequest;

/// Default base URL for YouTube InnerTube requests.
pub const INNERTUBE_BASE_URL: &str = "https://www.youtube.com";

/// InnerTube `/player` endpoint path.
pub const INNERTUBE_PLAYER_PATH: &str = "/youtubei/v1/player";

/// InnerTube `/search` endpoint path.
pub const INNERTUBE_SEARCH_PATH: &str = "/youtubei/v1/search";

/// InnerTube `/visitor_id` endpoint path.
pub const INNERTUBE_VISITOR_ID_PATH: &str = "/youtubei/v1/visitor_id";

/// YouTube Service Worker JS data endpoint used as fallback for `visitorData`.
pub const YOUTUBE_SW_JS_DATA_PATH: &str = "/sw.js_data";

/// Default TTL (30 minutes) for cached `visitorData` tokens.
pub const DEFAULT_VISITOR_DATA_TTL_MS: u64 = 30 * 60 * 1_000;

/// Winning client identifier emitted when `VISIONOS` falls back to its HLS audio manifest.
pub const VISIONOS_HLS_CLIENT_NAME: &str = "VISIONOS_HLS";

/// Ordered fast-path cascade of direct-URL InnerTube client identities for stream resolution.
///
/// Cipher-only web clients (`WEB`, `MWEB`, `WEB_REMIX`, `WEB_EMBEDDED_PLAYER`, `TVHTML5_SIMPLY`,
/// `TVHTML5_SIMPLY_EMBEDDED_PLAYER`) are intentionally excluded from the anonymous hot cascade
/// because they return `signatureCipher` payloads without an embedded JS solver.
pub const INNERTUBE_CASCADE: [InnerTubeClient; 5] = [
    InnerTubeClient::VisionOs,
    InnerTubeClient::IosProducer,
    InnerTubeClient::AndroidVr,
    InnerTubeClient::Ios,
    InnerTubeClient::Android,
];

/// InnerTube client identity used to request player/search payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InnerTubeClient {
    VisionOs,
    IosProducer,
    AndroidVr,
    Ios,
    Android,
    TvHtml5SimplyEmbeddedPlayer,
    WebEmbeddedPlayer,
    Mweb,
    WebRemix,
    TvHtml5Simply,
    Web,
}

/// Codec selection options for parsing InnerTube `/player` responses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamSelectOptions {
    /// When `true` (e.g. Android Media3/ExoPlayer), prefers adaptive `Opus` (`itag 251`)
    /// over `AAC`. When `false` (pure-Rust Symphonia), prefers `AAC` over `Opus`.
    pub prefer_opus: bool,
}

impl StreamSelectOptions {
    /// Selection options for native players (Media3/ExoPlayer) with hardware/native Opus decoding.
    pub const fn native_player() -> Self {
        Self { prefer_opus: true }
    }
}

impl InnerTubeClient {
    pub fn client_name(self) -> &'static str {
        match self {
            Self::VisionOs => "VISIONOS",
            Self::IosProducer => "IOS_PRODUCER",
            Self::AndroidVr => "ANDROID_VR",
            Self::Ios => "IOS",
            Self::Android => "ANDROID",
            Self::TvHtml5SimplyEmbeddedPlayer => "TVHTML5_SIMPLY_EMBEDDED_PLAYER",
            Self::WebEmbeddedPlayer => "WEB_EMBEDDED_PLAYER",
            Self::Mweb => "MWEB",
            Self::WebRemix => "WEB_REMIX",
            Self::TvHtml5Simply => "TVHTML5_SIMPLY",
            Self::Web => "WEB",
        }
    }

    pub fn client_version(self) -> &'static str {
        match self {
            Self::VisionOs => "1.02",
            Self::IosProducer => "0.147.945",
            Self::AndroidVr => "1.65.10",
            Self::Ios => "20.10.4",
            Self::Android => "20.10.38",
            Self::TvHtml5SimplyEmbeddedPlayer => "2.0",
            Self::WebEmbeddedPlayer => "1.20250310.01.00",
            Self::Mweb => "2.20250311.03.00",
            Self::WebRemix => "1.20250310.01.00",
            Self::TvHtml5Simply => "1.0",
            Self::Web => "2.20250311.03.00",
        }
    }

    pub fn client_id_header(self) -> &'static str {
        match self {
            Self::VisionOs => "101",
            Self::IosProducer => "92",
            Self::AndroidVr => "28",
            Self::Ios => "5",
            Self::Android => "3",
            Self::TvHtml5SimplyEmbeddedPlayer => "85",
            Self::WebEmbeddedPlayer => "56",
            Self::Mweb => "2",
            Self::WebRemix => "67",
            Self::TvHtml5Simply => "75",
            Self::Web => "1",
        }
    }

    pub fn user_agent(self) -> &'static str {
        match self {
            Self::VisionOs => {
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15"
            }
            Self::IosProducer => {
                "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)"
            }
            Self::AndroidVr => {
                "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip"
            }
            Self::Ios => {
                "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)"
            }
            Self::Android => {
                "com.google.android.youtube/20.10.38 (Linux; U; Android 14; en_US; Pixel 8; Build/AP2A.240805.005) gzip"
            }
            Self::TvHtml5SimplyEmbeddedPlayer | Self::TvHtml5Simply => {
                "Mozilla/5.0 (SMART-TV; Linux; Tizen 6.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/94.0.4606.31 TV Safari/537.36"
            }
            Self::WebEmbeddedPlayer | Self::WebRemix | Self::Web => {
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36"
            }
            Self::Mweb => {
                "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Mobile Safari/537.36"
            }
        }
    }

    /// Returns the `Origin` URL for web/embedded clients, or `None` for native clients.
    pub fn origin_url(self) -> Option<&'static str> {
        match self {
            Self::TvHtml5SimplyEmbeddedPlayer
            | Self::WebEmbeddedPlayer
            | Self::TvHtml5Simply
            | Self::Web => Some(INNERTUBE_BASE_URL),
            Self::Mweb => Some("https://m.youtube.com"),
            Self::WebRemix => Some("https://music.youtube.com"),
            Self::AndroidVr | Self::Ios | Self::IosProducer | Self::Android | Self::VisionOs => {
                None
            }
        }
    }

    /// Returns `true` for web-family clients that accept `serviceIntegrityDimensions.poToken`.
    pub fn supports_po_token(self) -> bool {
        matches!(
            self,
            Self::Web | Self::Mweb | Self::WebRemix | Self::WebEmbeddedPlayer
        )
    }

    fn uses_playback_context(self) -> bool {
        matches!(
            self,
            Self::Web
                | Self::Mweb
                | Self::WebRemix
                | Self::WebEmbeddedPlayer
                | Self::TvHtml5Simply
                | Self::TvHtml5SimplyEmbeddedPlayer
        )
    }

    fn is_embedded_player(self) -> bool {
        matches!(
            self,
            Self::TvHtml5SimplyEmbeddedPlayer | Self::WebEmbeddedPlayer
        )
    }

    /// Deterministic headers attached to resolved `StreamSource` playback requests.
    pub fn stream_headers(self) -> Vec<(String, String)> {
        let mut headers = vec![("User-Agent".to_string(), self.user_agent().to_string())];
        if let Some(origin) = self.origin_url() {
            headers.push(("Origin".to_string(), origin.to_string()));
            headers.push(("Referer".to_string(), format!("{origin}/")));
        }
        headers
    }
}

/// Builds an InnerTube `/player` JSON payload, delegating to [`build_player_payload_with_context`].
pub fn build_player_payload(
    video_id: &str,
    client: InnerTubeClient,
    po_token: Option<&str>,
) -> String {
    build_player_payload_with_context(video_id, client, po_token, None)
}

/// Builds an InnerTube `/player` JSON payload with optional `poToken` and `visitorData`.
pub fn build_player_payload_with_context(
    video_id: &str,
    client: InnerTubeClient,
    po_token: Option<&str>,
    visitor_data: Option<&str>,
) -> String {
    build_player_payload_with_locale(video_id, client, po_token, visitor_data, "en", "US")
}

/// Builds an InnerTube `/player` JSON payload with explicit `(hl, gl)` locale, optional `poToken`,
/// and optional `visitorData`.
pub fn build_player_payload_with_locale(
    video_id: &str,
    client: InnerTubeClient,
    po_token: Option<&str>,
    visitor_data: Option<&str>,
    hl: &str,
    gl: &str,
) -> String {
    let normalized_hl = normalize_hl(hl);
    let normalized_gl = normalize_gl(gl);
    let mut client_map = serde_json::Map::new();
    client_map.insert("clientName".to_string(), json!(client.client_name()));
    client_map.insert("clientVersion".to_string(), json!(client.client_version()));
    client_map.insert("hl".to_string(), json!(normalized_hl));
    client_map.insert("gl".to_string(), json!(normalized_gl));

    match client {
        InnerTubeClient::AndroidVr => {
            client_map.insert("deviceMake".to_string(), json!("Oculus"));
            client_map.insert("deviceModel".to_string(), json!("Quest 3"));
            client_map.insert("osName".to_string(), json!("Android"));
            client_map.insert("osVersion".to_string(), json!("12L"));
            client_map.insert("androidSdkVersion".to_string(), json!(32));
        }
        InnerTubeClient::Ios | InnerTubeClient::IosProducer => {
            client_map.insert("deviceMake".to_string(), json!("Apple"));
            client_map.insert("deviceModel".to_string(), json!("iPhone16,2"));
            client_map.insert("osName".to_string(), json!("iPhone"));
            client_map.insert("osVersion".to_string(), json!("18.3.2.22D82"));
        }
        InnerTubeClient::Android => {
            client_map.insert("deviceMake".to_string(), json!("Google"));
            client_map.insert("deviceModel".to_string(), json!("Pixel 8"));
            client_map.insert("osName".to_string(), json!("Android"));
            client_map.insert("osVersion".to_string(), json!("14"));
            client_map.insert("androidSdkVersion".to_string(), json!(34));
        }
        _ => {}
    }

    if let Some(vd) = visitor_data.map(str::trim).filter(|v| !v.is_empty()) {
        client_map.insert("visitorData".to_string(), json!(vd));
    }

    let mut context_map = serde_json::Map::new();
    context_map.insert("client".to_string(), Value::Object(client_map));
    if client.is_embedded_player() {
        context_map.insert(
            "thirdParty".to_string(),
            json!({ "embedUrl": format!("{INNERTUBE_BASE_URL}/") }),
        );
    }

    let mut root_map = serde_json::Map::new();
    root_map.insert("videoId".to_string(), json!(video_id));
    root_map.insert("context".to_string(), Value::Object(context_map));
    root_map.insert("contentCheckOk".to_string(), json!(true));
    root_map.insert("racyCheckOk".to_string(), json!(true));

    if client.uses_playback_context() {
        root_map.insert(
            "playbackContext".to_string(),
            json!({
                "contentPlaybackContext": {
                    "html5Preference": "HTML5_PREF_WANTS"
                }
            }),
        );
    }

    if client.supports_po_token() {
        if let Some(token) = po_token.map(str::trim).filter(|t| !t.is_empty()) {
            root_map.insert(
                "serviceIntegrityDimensions".to_string(),
                json!({ "poToken": token }),
            );
        }
    }

    Value::Object(root_map).to_string()
}

/// Builds an InnerTube `/search` JSON payload.
pub fn build_search_payload(query: &str, client: InnerTubeClient) -> String {
    build_search_payload_with_locale(query, client, "en", "US")
}

/// Builds an InnerTube `/search` JSON payload with explicit `(hl, gl)` locale.
pub fn build_search_payload_with_locale(
    query: &str,
    client: InnerTubeClient,
    hl: &str,
    gl: &str,
) -> String {
    json!({
        "query": query,
        "context": {
            "client": {
                "clientName": client.client_name(),
                "clientVersion": client.client_version(),
                "hl": normalize_hl(hl),
                "gl": normalize_gl(gl)
            }
        }
    })
    .to_string()
}

pub(crate) fn normalize_hl(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        trimmed.to_ascii_lowercase()
    } else {
        "en".to_string()
    }
}

pub(crate) fn normalize_gl(raw: &str) -> String {
    let trimmed = raw.trim();
    let upper = trimmed.to_ascii_uppercase();
    // YouTube InnerTube `/search`, `/player`, and `/next` reject `gl: "ZZ"` with HTTP 400.
    // `"ZZ"` / `"GLOBAL"` is only valid on `FEmusic_charts` (handled in `home.rs`).
    if upper == "ZZ" || upper == "GLOBAL" {
        return "US".to_string();
    }
    if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        upper
    } else {
        "US".to_string()
    }
}

/// Builds an InnerTube `/visitor_id` JSON payload.
pub fn build_visitor_id_payload(client: InnerTubeClient) -> String {
    json!({
        "context": {
            "client": {
                "clientName": client.client_name(),
                "clientVersion": client.client_version(),
                "hl": "en",
                "gl": "US"
            }
        }
    })
    .to_string()
}

/// Parses `visitorData` from an InnerTube `/youtubei/v1/visitor_id` JSON response.
pub fn parse_visitor_id_response(body: &str) -> Option<String> {
    let root: Value = serde_json::from_str(body).ok()?;
    root.get("responseContext")
        .and_then(|ctx| ctx.get("visitorData"))
        .and_then(Value::as_str)
        .or_else(|| root.get("visitorData").and_then(Value::as_str))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToString::to_string)
}

/// Parses `visitorData` from YouTube `/sw.js_data` (handling the `")]}'"` XSSI prefix).
pub fn parse_sw_js_data_visitor_data(body: &str) -> Option<String> {
    let trimmed = body.trim_start();
    let json_text = trimmed
        .strip_prefix(")]}'")
        .map(str::trim_start)
        .unwrap_or(trimmed);
    let root: Value = serde_json::from_str(json_text).ok()?;

    if let Some(found) = find_visitor_data_key(&root) {
        return Some(found);
    }

    // Standard YouTube `/sw.js_data` slot: `root[0][2][0][0][13]`.
    if let Some(slot) = root
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_array)
        .and_then(|a| a.get(2))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_array)
        .and_then(|a| a.get(13))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(slot.to_string());
    }

    find_plausible_visitor_token(&root)
}

fn find_visitor_data_key(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(vd) = map
                .get("visitorData")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                return Some(vd.to_string());
            }
            for child in map.values() {
                if let Some(found) = find_visitor_data_key(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_visitor_data_key(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_plausible_visitor_token(value: &Value) -> Option<String> {
    match value {
        Value::String(raw) => {
            let s = raw.trim();
            if s.len() >= 10
                && s.starts_with("Cg")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'=' | b'%'))
            {
                Some(s.to_string())
            } else {
                None
            }
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_plausible_visitor_token(item) {
                    return Some(found);
                }
            }
            None
        }
        Value::Object(map) => {
            for child in map.values() {
                if let Some(found) = find_plausible_visitor_token(child) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// Constructs an HTTP POST request targeting an InnerTube endpoint.
pub fn build_innertube_request(
    base_url: &str,
    path: &str,
    client: InnerTubeClient,
    body: String,
) -> HttpRequest {
    build_innertube_request_with_options(base_url, path, client, body, None, None)
}

/// Constructs an HTTP POST request targeting an InnerTube endpoint with aligned profile headers,
/// optional `X-Goog-Visitor-Id`, and optional session `Cookie`.
pub fn build_innertube_request_with_options(
    base_url: &str,
    path: &str,
    client: InnerTubeClient,
    body: String,
    visitor_data: Option<&str>,
    cookie: Option<&str>,
) -> HttpRequest {
    let mut request = HttpRequest::post(format!("{base_url}{path}"), body)
        .with_header("Content-Type", "application/json")
        .with_header("User-Agent", client.user_agent())
        .with_header("X-YouTube-Client-Name", client.client_id_header())
        .with_header("X-YouTube-Client-Version", client.client_version());

    if let Some(origin) = client.origin_url() {
        request = request
            .with_header("Origin", origin)
            .with_header("Referer", format!("{origin}/"));
    }

    if let Some(vd) = visitor_data.map(str::trim).filter(|v| !v.is_empty()) {
        request = request.with_header("X-Goog-Visitor-Id", vd);
    }

    if let Some(c) = cookie.map(str::trim).filter(|v| !v.is_empty()) {
        request = request.with_header("Cookie", c);
    }

    request
}

#[derive(Deserialize)]
struct PlayerResponse {
    #[serde(rename = "playabilityStatus")]
    playability_status: Option<PlayabilityStatus>,
    #[serde(rename = "streamingData")]
    streaming_data: Option<StreamingData>,
}

#[derive(Deserialize)]
struct PlayabilityStatus {
    status: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct StreamingData {
    #[serde(rename = "adaptiveFormats", default)]
    adaptive_formats: Vec<RawFormat>,
    #[serde(default)]
    formats: Vec<RawFormat>,
    #[serde(rename = "hlsManifestUrl")]
    hls_manifest_url: Option<String>,
}

#[derive(Deserialize)]
struct RawFormat {
    itag: Option<u32>,
    url: Option<String>,
    #[serde(rename = "signatureCipher")]
    signature_cipher: Option<String>,
    cipher: Option<String>,
    #[serde(rename = "mimeType")]
    mime_type: Option<String>,
    bitrate: Option<u64>,
    #[serde(rename = "audioSampleRate")]
    audio_sample_rate: Option<String>,
    #[serde(rename = "audioChannels")]
    audio_channels: Option<u16>,
}

struct SelectedFormat {
    itag: Option<u32>,
    url: String,
    mime_type: String,
    codec: AudioCodec,
    bitrate_bps: u64,
    sample_rate_hz: u32,
    channels: u16,
}

/// Extracts a short, redacted diagnostic reason from a non-200 InnerTube JSON error body
/// (`error.status` and/or `error.message`), capped to 120 characters and never leaking secrets.
pub fn extract_http_error_summary(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    let root: Value = serde_json::from_str(trimmed).ok()?;
    let err = root.get("error")?;
    let status = err
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty());

    let raw = match (status, message) {
        (Some(s), Some(m)) => format!("{s}: {m}"),
        (Some(s), None) => s.to_string(),
        (None, Some(m)) => m.to_string(),
        (None, None) => return None,
    };

    let redacted = logging::redact_sensitive_text(&raw);
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let truncated: String = collapsed.chars().take(120).collect();
    Some(truncated)
}

/// Safe diagnostic metadata extracted from an InnerTube `/player` JSON response.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerResponseDiagnostics {
    pub playability_status: Option<String>,
    pub playability_reason: Option<String>,
    pub direct_url_count: usize,
    pub cipher_count: usize,
    pub selected_itag: Option<u32>,
    pub selected_mime: Option<String>,
    pub hls_manifest_url: Option<String>,
    pub playability_error_code: Option<PlaybackErrorCode>,
}

impl PlayerResponseDiagnostics {
    /// Returns `true` when the response indicates an antibot or reload challenge.
    pub fn is_antibot_rejection(&self) -> bool {
        let Some(reason) = self.playability_reason.as_deref() else {
            return false;
        };
        let normalized = reason.replace('\u{2019}', "'").to_ascii_lowercase();
        normalized.contains("not a bot")
            || normalized.contains("page needs to be reloaded")
            || normalized.contains("unusual traffic")
            || normalized.contains("captcha")
            || normalized.contains("verify you are human")
    }
}

/// Parses an InnerTube `/player` JSON response and selects the best Opus/AAC direct audio format.
pub fn parse_player_response(
    body: &str,
    track_id: &TrackId,
    client: InnerTubeClient,
) -> Result<StreamSource, PlaybackError> {
    parse_player_response_with_options(body, track_id, client, StreamSelectOptions::default()).0
}

/// Parses an InnerTube `/player` JSON response and returns both the resolution result and
/// redacted-safe diagnostics (`playability_status`, `playability_reason`, `direct_url_count`,
/// `cipher_count`, `hls_manifest_url`).
pub fn parse_player_response_with_diagnostics(
    body: &str,
    track_id: &TrackId,
    client: InnerTubeClient,
) -> (
    Result<StreamSource, PlaybackError>,
    PlayerResponseDiagnostics,
) {
    parse_player_response_with_options(body, track_id, client, StreamSelectOptions::default())
}

/// Parses an InnerTube `/player` JSON response with explicit codec preference options.
pub fn parse_player_response_with_options(
    body: &str,
    track_id: &TrackId,
    client: InnerTubeClient,
    options: StreamSelectOptions,
) -> (
    Result<StreamSource, PlaybackError>,
    PlayerResponseDiagnostics,
) {
    let parsed: PlayerResponse = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return (
                Err(PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    detail: format!(
                        "failed to parse {} /player JSON: {err}",
                        client.client_name()
                    ),
                    recoverable: true,
                }),
                PlayerResponseDiagnostics::default(),
            );
        }
    };

    let playability_status = parsed
        .playability_status
        .as_ref()
        .and_then(|s| s.status.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let playability_reason = parsed
        .playability_status
        .as_ref()
        .and_then(|s| s.reason.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let hls_manifest_url = parsed
        .streaming_data
        .as_ref()
        .and_then(|sd| sd.hls_manifest_url.as_deref())
        .map(str::trim)
        .filter(|u| u.starts_with("http"))
        .map(ToString::to_string);

    let (adaptive_selection, muxed_selection) = match parsed.streaming_data.as_ref() {
        Some(sd) => (
            select_best_audio_format(&sd.adaptive_formats, false, options.prefer_opus),
            select_best_audio_format(&sd.formats, true, options.prefer_opus),
        ),
        None => (
            FormatSelection {
                best: None,
                direct_url_count: 0,
                cipher_count: 0,
            },
            FormatSelection {
                best: None,
                direct_url_count: 0,
                cipher_count: 0,
            },
        ),
    };

    let mut diagnostics = PlayerResponseDiagnostics {
        playability_status: playability_status.clone(),
        playability_reason: playability_reason.clone(),
        direct_url_count: adaptive_selection
            .direct_url_count
            .saturating_add(muxed_selection.direct_url_count),
        cipher_count: adaptive_selection
            .cipher_count
            .saturating_add(muxed_selection.cipher_count),
        selected_itag: None,
        selected_mime: None,
        hls_manifest_url,
        playability_error_code: classify_playability_error(
            playability_status.as_deref(),
            playability_reason.as_deref(),
        ),
    };

    if let Some(status) = parsed.playability_status {
        if status.status.as_deref() != Some("OK") {
            let reason = status
                .reason
                .unwrap_or_else(|| status.status.unwrap_or_else(|| "UNKNOWN".to_string()));
            let safe_reason = logging::redact_sensitive_text(&reason);
            let detail = match diagnostics.playability_error_code {
                Some(code) => format!(
                    "{} playability rejected [code:{}]: {safe_reason}",
                    client.client_name(),
                    code.tag()
                ),
                None => format!(
                    "{} playability rejected: {safe_reason}",
                    client.client_name()
                ),
            };
            logging::warn(&format!(
                "innertube /player client={} playability_rejected code={:?} reason={} action=skip_client",
                client.client_name(),
                diagnostics.playability_error_code,
                safe_reason
            ));
            return (
                Err(PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    detail,
                    recoverable: true,
                }),
                diagnostics,
            );
        }
    } else {
        logging::warn(&format!(
            "innertube /player client={} missing_playability_status action=skip_client",
            client.client_name()
        ));
        return (
            Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!(
                    "{} response missing playabilityStatus",
                    client.client_name()
                ),
                recoverable: true,
            }),
            diagnostics,
        );
    }

    if parsed.streaming_data.is_none() {
        logging::warn(&format!(
            "innertube /player client={} missing_streaming_data action=skip_client",
            client.client_name()
        ));
        return (
            Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!("{} response missing streamingData", client.client_name()),
                recoverable: true,
            }),
            diagnostics,
        );
    }

    let best = match (adaptive_selection.best, muxed_selection.best) {
        (Some(adaptive), Some(muxed)) => {
            if options.prefer_opus {
                // Native Media3/ExoPlayer decodes adaptive Opus/AAC directly; never downgrade
                // an audio-only adaptive stream to a muxed video+audio format.
                adaptive
            } else if codec_priority(muxed.codec, false) > codec_priority(adaptive.codec, false) {
                // Pure-Rust Symphonia 0.5 decodes MP4/AAC while lacking an Opus decoder.
                muxed
            } else {
                adaptive
            }
        }
        (Some(adaptive), None) => adaptive,
        (None, Some(muxed)) => muxed,
        (None, None) => {
            let saw_cipher = diagnostics.cipher_count > 0;
            let detail = if saw_cipher {
                logging::warn(&format!(
                    "innertube /player client={} url_mode=signatureCipher action=skip_client",
                    client.client_name()
                ));
                format!(
                    "{} response returned signatureCipher without direct Opus/AAC audio URL",
                    client.client_name()
                )
            } else {
                logging::warn(&format!(
                    "innertube /player client={} url_mode=none action=skip_client",
                    client.client_name()
                ));
                format!(
                    "{} response had no direct Opus/AAC audio format",
                    client.client_name()
                )
            };
            return (
                Err(PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    detail,
                    recoverable: true,
                }),
                diagnostics,
            );
        }
    };

    let bitrate_kbps = u32::try_from(best.bitrate_bps / 1_000).unwrap_or(u32::MAX);
    let quality = if bitrate_kbps >= 128 {
        AudioQuality::High
    } else {
        AudioQuality::Standard
    };
    let expires_at_epoch_ms = extract_expire_epoch_ms(&best.url);
    diagnostics.selected_itag = best.itag;
    diagnostics.selected_mime = Some(best.mime_type.clone());

    logging::info(&format!(
        "innertube /player client={} url_mode=direct itag={:?} codec={:?} mime={} bitrate_kbps={} sample_rate={} ch={} target={}",
        client.client_name(),
        best.itag,
        best.codec,
        best.mime_type,
        bitrate_kbps,
        best.sample_rate_hz,
        best.channels,
        logging::summarize_url_for_log(&best.url),
    ));

    (
        Ok(StreamSource {
            track_id: track_id.clone(),
            uri: best.url,
            codec: best.codec,
            quality,
            bitrate_kbps,
            sample_rate_hz: best.sample_rate_hz,
            channels: best.channels,
            headers: client.stream_headers(),
            expires_at_epoch_ms,
            is_local: false,
        }),
        diagnostics,
    )
}

/// Parses a `VISIONOS` HLS master playlist (`m3u8`) and returns the audio media playlist URI,
/// preferring AAC-LC group `"234"` (`DEFAULT=YES` / `AUTOSELECT=YES` first) before falling back
/// to any `TYPE=AUDIO` media playlist URI.
pub fn parse_hls_audio_playlist_url(master_m3u8: &str) -> Option<String> {
    let mut best: Option<(u8, String)> = None;

    for raw_line in master_m3u8.lines() {
        let line = raw_line.trim();
        if !line.starts_with("#EXT-X-MEDIA:") {
            continue;
        }
        let attrs = &line["#EXT-X-MEDIA:".len()..];
        let media_type = extract_hls_attr(attrs, "TYPE");
        if !media_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("AUDIO"))
        {
            continue;
        }
        let Some(uri) = extract_hls_attr(attrs, "URI")
            .map(|u| u.trim().to_string())
            .filter(|u| u.starts_with("http"))
        else {
            continue;
        };

        let group_id = extract_hls_attr(attrs, "GROUP-ID");
        let is_group_234 = group_id.as_deref() == Some("234");
        let is_default = extract_hls_attr(attrs, "DEFAULT")
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("YES"));
        let is_autoselect = extract_hls_attr(attrs, "AUTOSELECT")
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("YES"));

        let rank = match (is_group_234, is_default, is_autoselect) {
            (true, true, _) => 4,
            (true, false, true) => 3,
            (true, false, false) => 2,
            (false, true, _) => 1,
            (false, false, _) => 0,
        };

        if best.as_ref().is_none_or(|(best_rank, _)| rank > *best_rank) {
            best = Some((rank, uri));
        }
    }

    best.map(|(_, uri)| uri)
}

fn extract_hls_attr(attrs: &str, key: &str) -> Option<String> {
    let mut rest = attrs;
    while !rest.is_empty() {
        rest = rest.trim_start_matches([',', ' ', '\t']);
        let (attr_key, after_eq) = rest.split_once('=')?;
        let (val, next) = if let Some(quoted) = after_eq.strip_prefix('"') {
            let end_quote = quoted.find('"')?;
            (&quoted[..end_quote], &quoted[end_quote + 1..])
        } else if let Some((unquoted, remainder)) = after_eq.split_once(',') {
            (unquoted, remainder)
        } else {
            (after_eq, "")
        };
        if attr_key.trim().eq_ignore_ascii_case(key) {
            return Some(val.to_string());
        }
        rest = next;
    }
    None
}

struct FormatSelection {
    best: Option<SelectedFormat>,
    direct_url_count: usize,
    cipher_count: usize,
}

fn select_best_audio_format(
    formats: &[RawFormat],
    allow_muxed: bool,
    prefer_opus: bool,
) -> FormatSelection {
    let mut best: Option<SelectedFormat> = None;
    let mut direct_url_count = 0usize;
    let mut cipher_count = 0usize;

    for raw in formats {
        let Some(codec) = detect_audio_codec(raw.mime_type.as_deref(), raw.itag, allow_muxed)
        else {
            continue;
        };
        let mime_type = raw.mime_type.as_deref().unwrap_or(match codec {
            AudioCodec::Mp3 => "audio/mpeg",
            AudioCodec::Opus => "audio/webm",
            _ => "audio/mp4",
        });

        let has_cipher = raw
            .signature_cipher
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
            || raw.cipher.as_deref().is_some_and(|c| !c.trim().is_empty());

        let Some(url) = raw
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| u.starts_with("http"))
        else {
            if has_cipher {
                cipher_count = cipher_count.saturating_add(1);
            }
            continue;
        };

        direct_url_count = direct_url_count.saturating_add(1);

        let bitrate_bps = raw.bitrate.unwrap_or(0);
        let default_sample_rate = match codec {
            AudioCodec::Opus => 48_000,
            _ => 44_100,
        };
        let sample_rate_hz = raw
            .audio_sample_rate
            .as_deref()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(default_sample_rate);
        let channels = raw.audio_channels.unwrap_or(2);

        let candidate_rank = (codec_priority(codec, prefer_opus), bitrate_bps);
        let replace = match &best {
            None => true,
            Some(current) => {
                candidate_rank
                    > (
                        codec_priority(current.codec, prefer_opus),
                        current.bitrate_bps,
                    )
            }
        };

        if replace {
            best = Some(SelectedFormat {
                itag: raw.itag,
                url: url.to_string(),
                mime_type: mime_type.to_string(),
                codec,
                bitrate_bps,
                sample_rate_hz,
                channels,
            });
        }
    }

    FormatSelection {
        best,
        direct_url_count,
        cipher_count,
    }
}

/// Ranks audio codecs for stream selection.
///
/// When `prefer_opus` is `true` (native Media3/ExoPlayer), `AudioCodec::Opus` (`itag 251`) is
/// ranked highest. Otherwise (`symphonia 0.5` pure-Rust backend), `AudioCodec::Aac` (`MP4/AAC`)
/// is preferred.
fn codec_priority(codec: AudioCodec, prefer_opus: bool) -> u8 {
    if prefer_opus {
        match codec {
            AudioCodec::Opus => 3,
            AudioCodec::Aac => 2,
            AudioCodec::Mp3 => 1,
            _ => 0,
        }
    } else {
        match codec {
            AudioCodec::Aac => 3,
            AudioCodec::Mp3 => 2,
            AudioCodec::Opus => 1,
            _ => 0,
        }
    }
}

fn detect_audio_codec(
    mime_type: Option<&str>,
    itag: Option<u32>,
    allow_muxed: bool,
) -> Option<AudioCodec> {
    let is_known_adaptive_aac_itag = matches!(itag, Some(139 | 140 | 141 | 256 | 258));
    let is_known_muxed_aac_itag = allow_muxed && matches!(itag, Some(18 | 22));

    let Some(raw_mime) = mime_type.map(str::trim).filter(|m| !m.is_empty()) else {
        if is_known_adaptive_aac_itag || is_known_muxed_aac_itag {
            return Some(AudioCodec::Aac);
        }
        return None;
    };

    let lower = raw_mime.to_ascii_lowercase();
    if !allow_muxed && !lower.starts_with("audio/") {
        return None;
    }

    if lower.contains("opus") {
        Some(AudioCodec::Opus)
    } else if lower.contains("mp4a") || lower.contains("aac") {
        Some(AudioCodec::Aac)
    } else if lower.starts_with("audio/mpeg") || lower.starts_with("audio/mp3") {
        Some(AudioCodec::Mp3)
    } else if lower.starts_with("audio/mp4") || lower.starts_with("audio/m4a") {
        Some(AudioCodec::Aac)
    } else if lower.starts_with("audio/webm") {
        Some(AudioCodec::Opus)
    } else if is_known_adaptive_aac_itag || is_known_muxed_aac_itag {
        Some(AudioCodec::Aac)
    } else {
        None
    }
}

/// Extracts the UNIX `expire` timestamp (seconds) from either query parameters (`?expire=...`)
/// or YouTube HLS path segments (`/expire/<secs>/...`) and converts it to epoch milliseconds.
pub fn extract_expire_epoch_ms(url: &str) -> Option<u64> {
    if let Some((_, query_with_frag)) = url.split_once('?') {
        let query = query_with_frag
            .split_once('#')
            .map_or(query_with_frag, |(q, _)| q);

        for pair in query.split('&') {
            if let Some((key, value)) = pair.split_once('=') {
                if key == "expire" {
                    let secs = value.trim().parse::<u64>().ok()?;
                    return secs.checked_mul(1_000);
                }
            }
        }
    }

    let path_only = url
        .split_once('?')
        .map_or(url, |(p, _)| p)
        .split_once('#')
        .map_or(url, |(p, _)| p);
    let mut segments = path_only.split('/');
    while let Some(seg) = segments.next() {
        if seg == "expire" {
            let secs = segments.next()?.trim().parse::<u64>().ok()?;
            return secs.checked_mul(1_000);
        }
    }

    None
}

/// Parses an InnerTube `/search` JSON response deterministically into a `SearchResult`.
pub fn parse_search_response(body: &str) -> Result<SearchResult, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse /search JSON: {err}"),
            recoverable: true,
        })?;

    let mut tracks = Vec::new();
    let mut artists = Vec::new();
    let mut albums = Vec::new();

    collect_tracks(&root, &mut tracks, &mut artists, &mut albums);

    Ok(SearchResult {
        tracks,
        artists,
        albums,
    })
}

fn collect_tracks(
    value: &Value,
    tracks: &mut Vec<Track>,
    artists: &mut Vec<String>,
    albums: &mut Vec<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map.get("videoRenderer").and_then(Value::as_object) {
                if let Some(track) = parse_video_renderer(renderer) {
                    push_unique(artists, &track.artist);
                    if let Some(album) = track.album.as_deref() {
                        push_unique(albums, album);
                    }
                    tracks.push(track);
                }
            }
            for child in map.values() {
                collect_tracks(child, tracks, artists, albums);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_tracks(item, tracks, artists, albums);
            }
        }
        _ => {}
    }
}

fn parse_video_renderer(renderer: &serde_json::Map<String, Value>) -> Option<Track> {
    let external_id = renderer
        .get("videoId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_string();

    let title = renderer
        .get("title")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let artist = renderer
        .get("ownerText")
        .and_then(extract_text)
        .or_else(|| renderer.get("shortBylineText").and_then(extract_text))
        .or_else(|| renderer.get("longBylineText").and_then(extract_text))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let album = renderer
        .get("album")
        .and_then(extract_text)
        .filter(|a| !a.is_empty());

    let duration_ms = renderer
        .get("lengthText")
        .and_then(extract_text)
        .and_then(|s| parse_duration_text_ms(&s))
        .unwrap_or(0);

    let artwork_url = renderer
        .get("thumbnail")
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|list| list.last())
        .and_then(|item| item.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToString::to_string);

    let explicit = renderer
        .get("badges")
        .and_then(Value::as_array)
        .is_some_and(|badges| {
            badges.iter().any(|badge| {
                badge
                    .get("metadataBadgeRenderer")
                    .and_then(|b| b.get("label"))
                    .and_then(Value::as_str)
                    .is_some_and(|label| label.eq_ignore_ascii_case("explicit"))
            })
        });

    Some(Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id,
        },
        title,
        artist,
        album,
        duration_ms,
        artwork_url,
        explicit,
    })
}

pub(crate) fn extract_text(value: &Value) -> Option<String> {
    if let Some(simple) = value.get("simpleText").and_then(Value::as_str) {
        return Some(simple.trim().to_string());
    }
    let runs = value.get("runs").and_then(Value::as_array)?;
    let mut out = String::new();
    for run in runs {
        if let Some(text) = run.get("text").and_then(Value::as_str) {
            out.push_str(text);
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn parse_duration_text_ms(text: &str) -> Option<u64> {
    let mut total_secs: u64 = 0;
    let mut count = 0_usize;
    for part in text.trim().split(':') {
        let number = part.trim().parse::<u64>().ok()?;
        total_secs = total_secs.checked_mul(60)?.checked_add(number)?;
        count = count.saturating_add(1);
    }
    if count < 2 {
        return None;
    }
    total_secs.checked_mul(1_000)
}

fn push_unique(target: &mut Vec<String>, value: &str) {
    let trimmed = value.trim();
    if !trimmed.is_empty() && !target.iter().any(|existing| existing == trimmed) {
        target.push(trimmed.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track_id() -> TrackId {
        TrackId {
            provider: ProviderId::YouTube,
            external_id: "dQw4w9WgXcQ".to_string(),
        }
    }

    #[test]
    fn payload_includes_po_token_only_for_web_client() {
        let web_with_token = build_player_payload("abc", InnerTubeClient::Web, Some("po-123"));
        assert!(web_with_token.contains("serviceIntegrityDimensions"));
        assert!(web_with_token.contains("po-123"));

        let web_blank_token = build_player_payload("abc", InnerTubeClient::Web, Some("   "));
        assert!(!web_blank_token.contains("serviceIntegrityDimensions"));

        let tv_with_token =
            build_player_payload("abc", InnerTubeClient::TvHtml5Simply, Some("po-123"));
        assert!(!tv_with_token.contains("serviceIntegrityDimensions"));
        assert!(tv_with_token.contains("TVHTML5_SIMPLY"));

        let vision_payload = build_player_payload("abc", InnerTubeClient::VisionOs, None);
        assert!(vision_payload.contains("VISIONOS"));
    }

    #[test]
    fn selects_highest_bitrate_aac_over_opus_and_extracts_expire() {
        let json = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "url": "https://cdn.example/video?expire=1800000000",
                        "mimeType": "video/webm; codecs=\"vp9\"",
                        "bitrate": 900000
                    },
                    {
                        "url": "https://cdn.example/aac-low?expire=1800000001",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 96000,
                        "audioSampleRate": "44100",
                        "audioChannels": 2
                    },
                    {
                        "url": "https://cdn.example/aac-high?itag=140&expire=1800000123#frag",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 256000,
                        "audioSampleRate": "44100",
                        "audioChannels": 2
                    },
                    {
                        "url": "https://cdn.example/opus-high?itag=251&expire=1800000002",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 160000,
                        "audioSampleRate": "48000",
                        "audioChannels": 2
                    }
                ]
            }
        }"#;

        let source = parse_player_response(json, &sample_track_id(), InnerTubeClient::Web).unwrap();
        assert_eq!(source.codec, AudioCodec::Aac);
        assert_eq!(source.quality, AudioQuality::High);
        assert_eq!(source.bitrate_kbps, 256);
        assert_eq!(source.sample_rate_hz, 44_100);
        assert_eq!(source.channels, 2);
        assert_eq!(source.expires_at_epoch_ms, Some(1_800_000_123_000));
        assert!(!source.is_local);
        assert!(!source.headers.is_empty());
    }

    #[test]
    fn falls_back_to_opus_aac_standard_quality_and_muxed_formats() {
        let json_opus = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "url": "https://cdn.example/opus-high?expire=1800000000",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 160000,
                        "audioSampleRate": "48000",
                        "audioChannels": 2
                    }
                ]
            }
        }"#;

        let opus =
            parse_player_response(json_opus, &sample_track_id(), InnerTubeClient::Web).unwrap();
        assert_eq!(opus.codec, AudioCodec::Opus);
        assert_eq!(opus.quality, AudioQuality::High);
        assert_eq!(opus.bitrate_kbps, 160);
        assert_eq!(opus.sample_rate_hz, 48_000);
        let json_aac = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "url": "https://cdn.example/aac-low?expire=1800000000",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 96000
                    }
                ]
            }
        }"#;

        let aac =
            parse_player_response(json_aac, &sample_track_id(), InnerTubeClient::TvHtml5Simply)
                .unwrap();
        assert_eq!(aac.codec, AudioCodec::Aac);
        assert_eq!(aac.quality, AudioQuality::Standard);
        assert_eq!(aac.bitrate_kbps, 96);
        assert_eq!(aac.sample_rate_hz, 44_100);
        assert_eq!(aac.channels, 2);

        let json_muxed = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {"mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160000}
                ],
                "formats": [
                    {
                        "url": "https://cdn.example/muxed",
                        "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                        "bitrate": 128000
                    }
                ]
            }
        }"#;

        let muxed =
            parse_player_response(json_muxed, &sample_track_id(), InnerTubeClient::VisionOs)
                .unwrap();
        assert_eq!(muxed.codec, AudioCodec::Aac);
        assert_eq!(muxed.quality, AudioQuality::High);
        assert_eq!(muxed.expires_at_epoch_ms, None);
    }

    #[test]
    fn rejects_invalid_player_responses() {
        let track_id = sample_track_id();

        assert!(parse_player_response("{bad", &track_id, InnerTubeClient::Web).is_err());
        assert!(parse_player_response("{}", &track_id, InnerTubeClient::Web).is_err());
        assert!(parse_player_response(
            r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in"}}"#,
            &track_id,
            InnerTubeClient::Web
        )
        .is_err());
        assert!(parse_player_response(
            r#"{"playabilityStatus":{"status":"OK"}}"#,
            &track_id,
            InnerTubeClient::Web
        )
        .is_err());
        assert!(parse_player_response(
            r#"{"playabilityStatus":{"status":"OK"},"streamingData":{"adaptiveFormats":[{"url":"https://x","mimeType":"audio/flac"}]}}"#,
            &track_id,
            InnerTubeClient::Web
        )
        .is_err());

        let cipher_err = parse_player_response(
            r#"{"playabilityStatus":{"status":"OK"},"streamingData":{"adaptiveFormats":[{"itag":140,"signatureCipher":"s=abc&sp=sig&url=https%3A%2F%2Fcdn.test","mimeType":"audio/mp4; codecs=\"mp4a.40.2\""}]}}"#,
            &track_id,
            InnerTubeClient::Web,
        )
        .unwrap_err();
        match cipher_err {
            PlaybackError::SourceResolutionFailed {
                detail,
                recoverable,
                ..
            } => {
                assert!(recoverable);
                assert!(detail.contains("signatureCipher"));
            }
            other => panic!("expected SourceResolutionFailed, got {other:?}"),
        }
    }

    #[test]
    fn prefers_muxed_aac_over_adaptive_opus_for_pure_rust_symphonia() {
        let json = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 251,
                        "url": "https://cdn.example/opus?expire=1800000000",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 160000
                    }
                ],
                "formats": [
                    {
                        "itag": 18,
                        "url": "https://cdn.example/muxed?expire=1800000000",
                        "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                        "bitrate": 96000
                    }
                ]
            }
        }"#;

        let source =
            parse_player_response(json, &sample_track_id(), InnerTubeClient::VisionOs).unwrap();
        assert_eq!(source.codec, AudioCodec::Aac);
        assert_eq!(source.uri, "https://cdn.example/muxed?expire=1800000000");
    }

    #[test]
    fn extract_expire_handles_edge_cases() {
        assert_eq!(
            extract_expire_epoch_ms("https://cdn.example/s?a=1&expire=42&b=2"),
            Some(42_000)
        );
        assert_eq!(extract_expire_epoch_ms("https://cdn.example/s"), None);
        assert_eq!(
            extract_expire_epoch_ms("https://cdn.example/s?expire=notnum"),
            None
        );
        assert_eq!(
            extract_expire_epoch_ms(&format!("https://cdn.example/s?expire={}", u64::MAX)),
            None
        );
    }

    #[test]
    fn parses_search_response_and_deduplicates_artists_and_albums() {
        let json = r#"{
            "contents": {
                "twoColumnSearchResultsRenderer": {
                    "primaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "itemSectionRenderer": {
                                    "contents": [
                                        {
                                            "videoRenderer": {
                                                "videoId": "vid-1",
                                                "title": {"runs": [{"text": "Track One"}]},
                                                "ownerText": {"runs": [{"text": "Daft Punk"}]},
                                                "album": {"simpleText": "Discovery"},
                                                "lengthText": {"simpleText": "3:45"},
                                                "thumbnail": {"thumbnails": [
                                                    {"url": "https://img/small.jpg"},
                                                    {"url": "https://img/large.jpg"}
                                                ]},
                                                "badges": [
                                                    {"metadataBadgeRenderer": {"label": "Explicit"}}
                                                ]
                                            }
                                        },
                                        {
                                            "videoRenderer": {
                                                "videoId": "vid-2",
                                                "title": {"simpleText": "Track Two"},
                                                "shortBylineText": {"simpleText": "Daft Punk"},
                                                "album": {"simpleText": "Discovery"},
                                                "lengthText": {"simpleText": "1:02:03"}
                                            }
                                        }
                                    ]
                                }
                            }]
                        }
                    }
                }
            }
        }"#;

        let result = parse_search_response(json).unwrap();
        assert_eq!(result.tracks.len(), 2);
        assert_eq!(result.artists, vec!["Daft Punk"]);
        assert_eq!(result.albums, vec!["Discovery"]);

        assert_eq!(result.tracks[0].id.provider, ProviderId::YouTube);
        assert_eq!(result.tracks[0].id.external_id, "vid-1");
        assert_eq!(result.tracks[0].title, "Track One");
        assert_eq!(result.tracks[0].duration_ms, 225_000);
        assert_eq!(
            result.tracks[0].artwork_url.as_deref(),
            Some("https://img/large.jpg")
        );
        assert!(result.tracks[0].explicit);

        assert_eq!(result.tracks[1].duration_ms, 3_723_000);
        assert!(!result.tracks[1].explicit);

        assert!(parse_search_response("not-json").is_err());
    }

    #[test]
    fn cascade_order_and_client_headers_match_fast_path_profiles() {
        assert_eq!(
            INNERTUBE_CASCADE,
            [
                InnerTubeClient::VisionOs,
                InnerTubeClient::IosProducer,
                InnerTubeClient::AndroidVr,
                InnerTubeClient::Ios,
                InnerTubeClient::Android,
            ]
        );

        assert_eq!(InnerTubeClient::IosProducer.client_name(), "IOS_PRODUCER");
        assert_eq!(InnerTubeClient::IosProducer.client_id_header(), "92");
        assert_eq!(InnerTubeClient::IosProducer.client_version(), "0.147.945");
        assert!(InnerTubeClient::IosProducer
            .user_agent()
            .contains("youtubeproducer/0.147.945"));
        assert_eq!(InnerTubeClient::IosProducer.origin_url(), None);

        assert_eq!(InnerTubeClient::AndroidVr.client_id_header(), "28");
        assert_eq!(InnerTubeClient::AndroidVr.client_version(), "1.65.10");
        assert_eq!(
            InnerTubeClient::AndroidVr.user_agent(),
            "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip"
        );
        assert_eq!(InnerTubeClient::Ios.client_id_header(), "5");
        assert_eq!(InnerTubeClient::Ios.client_version(), "20.10.4");
        assert_eq!(
            InnerTubeClient::Ios.user_agent(),
            "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)"
        );
        assert_eq!(InnerTubeClient::Android.client_id_header(), "3");
        assert_eq!(InnerTubeClient::Android.client_version(), "20.10.38");
        assert_eq!(
            InnerTubeClient::Android.user_agent(),
            "com.google.android.youtube/20.10.38 (Linux; U; Android 14; en_US; Pixel 8; Build/AP2A.240805.005) gzip"
        );
        assert_eq!(
            InnerTubeClient::TvHtml5SimplyEmbeddedPlayer.client_id_header(),
            "85"
        );
        assert_eq!(InnerTubeClient::WebEmbeddedPlayer.client_id_header(), "56");
        assert_eq!(InnerTubeClient::Mweb.client_id_header(), "2");
        assert_eq!(InnerTubeClient::WebRemix.client_id_header(), "67");
        assert_eq!(InnerTubeClient::TvHtml5Simply.client_id_header(), "75");
        assert_eq!(InnerTubeClient::VisionOs.client_id_header(), "101");
        assert_eq!(InnerTubeClient::VisionOs.client_version(), "1.02");
        assert_eq!(InnerTubeClient::Web.client_id_header(), "1");
        assert_eq!(InnerTubeClient::Web.client_version(), "2.20250311.03.00");

        assert_eq!(
            extract_http_error_summary(
                r#"{"error":{"code":400,"status":"FAILED_PRECONDITION","message":"Precondition check failed."}}"#
            ),
            Some("FAILED_PRECONDITION: Precondition check failed.".to_string())
        );
        assert_eq!(
            extract_http_error_summary(
                r#"{"error":{"message":"Bad token https://example.com/p?sig=SECRET123"}}"#
            )
            .as_deref()
            .map(|s| !s.contains("SECRET123")),
            Some(true)
        );
        assert_eq!(
            extract_http_error_summary(r#"{"error":{"status":"INVALID_ARGUMENT"}}"#),
            Some("INVALID_ARGUMENT".to_string())
        );
        assert_eq!(extract_http_error_summary(r#"{"error":{}}"#), None);
        assert_eq!(extract_http_error_summary("not-json"), None);
        assert_eq!(extract_http_error_summary("   "), None);

        for native in [
            InnerTubeClient::VisionOs,
            InnerTubeClient::IosProducer,
            InnerTubeClient::AndroidVr,
            InnerTubeClient::Ios,
            InnerTubeClient::Android,
        ] {
            assert_eq!(native.origin_url(), None);
            let stream_headers = native.stream_headers();
            assert_eq!(stream_headers.len(), 1);
            assert_eq!(stream_headers[0].0, "User-Agent");

            let req = build_innertube_request(
                "https://www.youtube.com",
                INNERTUBE_PLAYER_PATH,
                native,
                "{}".to_string(),
            );
            assert!(!req.headers.iter().any(|(k, _)| k == "Origin"));
            assert!(!req.headers.iter().any(|(k, _)| k == "Referer"));
        }

        for (web_client, expected_origin) in [
            (
                InnerTubeClient::TvHtml5SimplyEmbeddedPlayer,
                "https://www.youtube.com",
            ),
            (
                InnerTubeClient::WebEmbeddedPlayer,
                "https://www.youtube.com",
            ),
            (InnerTubeClient::Mweb, "https://m.youtube.com"),
            (InnerTubeClient::WebRemix, "https://music.youtube.com"),
            (InnerTubeClient::TvHtml5Simply, "https://www.youtube.com"),
            (InnerTubeClient::Web, "https://www.youtube.com"),
        ] {
            assert_eq!(web_client.origin_url(), Some(expected_origin));
            let stream_headers = web_client.stream_headers();
            assert!(stream_headers
                .iter()
                .any(|(k, v)| k == "Origin" && v == expected_origin));
            assert!(stream_headers
                .iter()
                .any(|(k, v)| k == "Referer" && v == &format!("{expected_origin}/")));

            let req = build_innertube_request_with_options(
                "https://www.youtube.com",
                INNERTUBE_PLAYER_PATH,
                web_client,
                "{}".to_string(),
                Some("CgtVisitor123"),
                Some("SID=abc"),
            );
            assert!(req
                .headers
                .iter()
                .any(|(k, v)| k == "Origin" && v == expected_origin));
            assert!(req
                .headers
                .iter()
                .any(|(k, v)| k == "Referer" && v == &format!("{expected_origin}/")));
            assert!(req
                .headers
                .iter()
                .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "CgtVisitor123"));
            assert!(req
                .headers
                .iter()
                .any(|(k, v)| k == "Cookie" && v == "SID=abc"));
        }
    }

    #[test]
    fn player_payload_includes_device_fields_embed_url_playback_context_and_visitor_data() {
        let avr: Value = serde_json::from_str(&build_player_payload_with_context(
            "vid",
            InnerTubeClient::AndroidVr,
            Some("po-ignored"),
            Some("CgtVr"),
        ))
        .unwrap();
        assert_eq!(avr["context"]["client"]["deviceMake"], "Oculus");
        assert_eq!(avr["context"]["client"]["deviceModel"], "Quest 3");
        assert_eq!(avr["context"]["client"]["osVersion"], "12L");
        assert_eq!(avr["context"]["client"]["androidSdkVersion"], 32);
        assert_eq!(avr["context"]["client"]["visitorData"], "CgtVr");
        assert!(avr.get("playbackContext").is_none());
        assert!(avr.get("serviceIntegrityDimensions").is_none());

        let ios: Value = serde_json::from_str(&build_player_payload_with_context(
            "vid",
            InnerTubeClient::Ios,
            None,
            None,
        ))
        .unwrap();
        assert_eq!(ios["context"]["client"]["deviceMake"], "Apple");
        assert_eq!(ios["context"]["client"]["deviceModel"], "iPhone16,2");
        assert_eq!(ios["context"]["client"]["osVersion"], "18.3.2.22D82");

        let android: Value = serde_json::from_str(&build_player_payload_with_context(
            "vid",
            InnerTubeClient::Android,
            None,
            None,
        ))
        .unwrap();
        assert_eq!(android["context"]["client"]["deviceMake"], "Google");
        assert_eq!(android["context"]["client"]["deviceModel"], "Pixel 8");
        assert_eq!(android["context"]["client"]["osName"], "Android");
        assert_eq!(android["context"]["client"]["osVersion"], "14");
        assert_eq!(android["context"]["client"]["androidSdkVersion"], 34);

        let tv_embed: Value = serde_json::from_str(&build_player_payload_with_context(
            "vid",
            InnerTubeClient::TvHtml5SimplyEmbeddedPlayer,
            Some("po-ignored"),
            None,
        ))
        .unwrap();
        assert_eq!(
            tv_embed["context"]["thirdParty"]["embedUrl"],
            "https://www.youtube.com/"
        );
        assert_eq!(
            tv_embed["playbackContext"]["contentPlaybackContext"]["html5Preference"],
            "HTML5_PREF_WANTS"
        );
        assert!(tv_embed.get("serviceIntegrityDimensions").is_none());

        for web_client in [
            InnerTubeClient::WebEmbeddedPlayer,
            InnerTubeClient::Mweb,
            InnerTubeClient::WebRemix,
            InnerTubeClient::Web,
        ] {
            let parsed: Value = serde_json::from_str(&build_player_payload_with_context(
                "vid",
                web_client,
                Some("po-web"),
                Some("CgtWeb"),
            ))
            .unwrap();
            assert_eq!(parsed["serviceIntegrityDimensions"]["poToken"], "po-web");
            assert_eq!(parsed["context"]["client"]["visitorData"], "CgtWeb");
            assert_eq!(
                parsed["playbackContext"]["contentPlaybackContext"]["html5Preference"],
                "HTML5_PREF_WANTS"
            );
        }
    }

    #[test]
    fn visitor_id_and_sw_js_data_parsers_handle_valid_and_invalid_inputs() {
        let payload: Value =
            serde_json::from_str(&build_visitor_id_payload(InnerTubeClient::Web)).unwrap();
        assert_eq!(payload["context"]["client"]["clientName"], "WEB");

        assert_eq!(
            parse_visitor_id_response(r#"{"responseContext":{"visitorData":"CgtVisitor01"}}"#),
            Some("CgtVisitor01".to_string())
        );
        assert_eq!(
            parse_visitor_id_response(r#"{"visitorData":"CgtTopLevel"}"#),
            Some("CgtTopLevel".to_string())
        );
        assert_eq!(parse_visitor_id_response("{bad"), None);
        assert_eq!(parse_visitor_id_response(r#"{"responseContext":{}}"#), None);

        let sw_slot = concat!(
            ")]}'\n",
            r#"[[null,null,[[["a","b","c","d","e","f","g","h","i","j","k","l","m","CgtSlot13Value"]]]]]"#
        );
        assert_eq!(
            parse_sw_js_data_visitor_data(sw_slot),
            Some("CgtSlot13Value".to_string())
        );

        let sw_obj = ")]}'\n{\"nested\":{\"visitorData\":\"CgtObjVal\"}}";
        assert_eq!(
            parse_sw_js_data_visitor_data(sw_obj),
            Some("CgtObjVal".to_string())
        );

        let sw_token = ")]}'\n[{\"k\": [\"CgtFallbackToken123\"]}]";
        assert_eq!(
            parse_sw_js_data_visitor_data(sw_token),
            Some("CgtFallbackToken123".to_string())
        );

        assert_eq!(parse_sw_js_data_visitor_data(")]}'\n[]"), None);
        assert_eq!(parse_sw_js_data_visitor_data("not json"), None);
    }

    #[test]
    fn player_response_diagnostics_counts_urls_ciphers_and_detects_antibot() {
        let body = r#"{
            "playabilityStatus": {
                "status": "LOGIN_REQUIRED",
                "reason": "Sign in to confirm you\u2019re not a bot"
            },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 140,
                        "signatureCipher": "s=enc&sp=sig&url=https%3A%2F%2Fcdn.test",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\""
                    },
                    {
                        "itag": 251,
                        "url": "https://cdn.test/opus",
                        "mimeType": "audio/webm; codecs=\"opus\""
                    }
                ]
            }
        }"#;
        let (res, diag) =
            parse_player_response_with_diagnostics(body, &sample_track_id(), InnerTubeClient::Web);
        assert!(res.is_err());
        assert_eq!(diag.playability_status.as_deref(), Some("LOGIN_REQUIRED"));
        assert!(diag.is_antibot_rejection());
        assert_eq!(diag.direct_url_count, 1);
        assert_eq!(diag.cipher_count, 1);

        let reload_diag = PlayerResponseDiagnostics {
            playability_status: Some("ERROR".to_string()),
            playability_reason: Some("The page needs to be reloaded.".to_string()),
            direct_url_count: 0,
            cipher_count: 0,
            ..Default::default()
        };
        assert!(reload_diag.is_antibot_rejection());

        let age_diag = PlayerResponseDiagnostics {
            playability_status: Some("LOGIN_REQUIRED".to_string()),
            playability_reason: Some("Sign in to confirm your age".to_string()),
            direct_url_count: 0,
            cipher_count: 0,
            ..Default::default()
        };
        assert!(!age_diag.is_antibot_rejection());
        assert!(!PlayerResponseDiagnostics::default().is_antibot_rejection());
    }

    #[test]
    fn detects_audio_mp4_and_muxed_itags_without_explicit_codecs_param() {
        // itag 140 with bare "audio/mp4" (no codecs=)
        let json_140 = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 140,
                        "url": "https://cdn.example/aac140?expire=1800000000",
                        "mimeType": "audio/mp4",
                        "bitrate": 128000
                    }
                ]
            }
        }"#;
        let src_140 =
            parse_player_response(json_140, &sample_track_id(), InnerTubeClient::Android).unwrap();
        assert_eq!(src_140.codec, AudioCodec::Aac);

        // itag 18 muxed with bare "video/mp4" (no codecs=) beats adaptive opus
        let json_18 = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 251,
                        "url": "https://cdn.example/opus?expire=1800000000",
                        "mimeType": "audio/webm",
                        "bitrate": 160000
                    }
                ],
                "formats": [
                    {
                        "itag": 18,
                        "url": "https://cdn.example/muxed18?expire=1800000000",
                        "mimeType": "video/mp4",
                        "bitrate": 96000
                    }
                ]
            }
        }"#;
        let src_18 =
            parse_player_response(json_18, &sample_track_id(), InnerTubeClient::VisionOs).unwrap();
        assert_eq!(src_18.codec, AudioCodec::Aac);
        assert_eq!(src_18.uri, "https://cdn.example/muxed18?expire=1800000000");

        // audio/mpeg -> Mp3, video/mp4 without muxed AAC itag is rejected
        assert_eq!(
            detect_audio_codec(Some("audio/mpeg"), None, false),
            Some(AudioCodec::Mp3)
        );
        assert_eq!(detect_audio_codec(Some("video/mp4"), Some(137), true), None);
        assert_eq!(
            detect_audio_codec(None, Some(140), false),
            Some(AudioCodec::Aac)
        );
        assert_eq!(detect_audio_codec(None, Some(18), false), None);
        assert_eq!(
            detect_audio_codec(None, Some(18), true),
            Some(AudioCodec::Aac)
        );
    }

    #[test]
    fn patch1_visionos_first_and_no_cipher_web_clients_in_hot_cascade() {
        assert_eq!(INNERTUBE_CASCADE[0], InnerTubeClient::VisionOs);
        assert_eq!(INNERTUBE_CASCADE[1], InnerTubeClient::IosProducer);
        assert!(!INNERTUBE_CASCADE.contains(&InnerTubeClient::Web));
        assert!(!INNERTUBE_CASCADE.contains(&InnerTubeClient::WebRemix));
        assert!(!INNERTUBE_CASCADE.contains(&InnerTubeClient::Mweb));
        assert!(!INNERTUBE_CASCADE.contains(&InnerTubeClient::WebEmbeddedPlayer));
        assert!(!INNERTUBE_CASCADE.contains(&InnerTubeClient::TvHtml5Simply));
        assert!(!INNERTUBE_CASCADE.contains(&InnerTubeClient::TvHtml5SimplyEmbeddedPlayer));
    }

    #[test]
    fn patch1_native_options_prefer_opus_and_parse_hls_group_234_and_path_expire() {
        let json = r#"{
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "hlsManifestUrl": "https://manifest.googlevideo.com/api/manifest/hls_variant/expire/1800000999/id/abc/file/index.m3u8",
                "adaptiveFormats": [
                    {
                        "itag": 140,
                        "url": "https://cdn.example/aac140?expire=1800000000",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 128000
                    },
                    {
                        "itag": 251,
                        "url": "https://cdn.example/opus251?expire=1800000000",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 160000
                    }
                ],
                "formats": [
                    {
                        "itag": 18,
                        "url": "https://cdn.example/muxed18?expire=1800000000",
                        "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                        "bitrate": 96000
                    }
                ]
            }
        }"#;

        let (res, diag) = parse_player_response_with_options(
            json,
            &sample_track_id(),
            InnerTubeClient::VisionOs,
            StreamSelectOptions::native_player(),
        );
        let source = res.unwrap();
        assert_eq!(source.codec, AudioCodec::Opus);
        assert_eq!(source.uri, "https://cdn.example/opus251?expire=1800000000");
        assert!(diag
            .hls_manifest_url
            .as_deref()
            .unwrap()
            .contains("hls_variant"));
        assert_eq!(
            extract_expire_epoch_ms(diag.hls_manifest_url.as_deref().unwrap()),
            Some(1_800_000_999_000)
        );

        let master = concat!(
            "#EXTM3U\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"233\",NAME=\"English\",DEFAULT=YES,URI=\"https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1800000500/itag/233/index.m3u8\"\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"English\",DEFAULT=NO,AUTOSELECT=YES,URI=\"https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1800000600/itag/234/index.m3u8\"\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"Original\",DEFAULT=YES,AUTOSELECT=YES,URI=\"https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1800000700/itag/234-default/index.m3u8\"\n",
        );
        assert_eq!(
            parse_hls_audio_playlist_url(master).as_deref(),
            Some("https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1800000700/itag/234-default/index.m3u8")
        );
    }

    #[test]
    fn patch3_playability_rejections_classify_exact_error_codes_not_generic() {
        let cases = [
            (
                r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#,
                "bot",
            ),
            (
                r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm your age"}}"#,
                "age",
            ),
            (
                r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"This video is available to Music Premium members only"}}"#,
                "premium",
            ),
            (
                r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"The uploader has not made this video available in your country"}}"#,
                "geo",
            ),
            (
                r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to watch this video"}}"#,
                "login",
            ),
        ];

        for (body, expected_tag) in cases {
            let err = parse_player_response(body, &sample_track_id(), InnerTubeClient::VisionOs)
                .unwrap_err();
            let err_str = err.to_string().to_ascii_lowercase();
            assert!(
                err_str.contains(&format!("[code:{expected_tag}]")),
                "expected classified error tag [code:{expected_tag}] in: {err_str}"
            );
        }
    }
}
