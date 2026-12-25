use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::{
    AudioCodec, AudioQuality, PlaybackError, ProviderId, SearchResult, StreamSource, Track, TrackId,
};
use crate::providers::http::HttpRequest;

/// Default base URL for YouTube InnerTube requests.
pub const INNERTUBE_BASE_URL: &str = "https://www.youtube.com";

/// InnerTube `/player` endpoint path.
pub const INNERTUBE_PLAYER_PATH: &str = "/youtubei/v1/player";

/// InnerTube `/search` endpoint path.
pub const INNERTUBE_SEARCH_PATH: &str = "/youtubei/v1/search";

/// Ordered cascade of InnerTube client identities for stream resolution.
pub const INNERTUBE_CASCADE: [InnerTubeClient; 3] = [
    InnerTubeClient::Web,
    InnerTubeClient::TvHtml5Simply,
    InnerTubeClient::VisionOs,
];

/// InnerTube client identity used to request player/search payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InnerTubeClient {
    Web,
    TvHtml5Simply,
    VisionOs,
}

impl InnerTubeClient {
    pub fn client_name(self) -> &'static str {
        match self {
            Self::Web => "WEB",
            Self::TvHtml5Simply => "TVHTML5_SIMPLY",
            Self::VisionOs => "VISIONOS",
        }
    }

    pub fn client_version(self) -> &'static str {
        match self {
            Self::Web => "2.20250201.00.00",
            Self::TvHtml5Simply => "1.0",
            Self::VisionOs => "0.1",
        }
    }

    pub fn client_id_header(self) -> &'static str {
        match self {
            Self::Web => "1",
            Self::TvHtml5Simply => "75",
            Self::VisionOs => "101",
        }
    }

    pub fn user_agent(self) -> &'static str {
        match self {
            Self::Web => {
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36"
            }
            Self::TvHtml5Simply => {
                "Mozilla/5.0 (SMART-TV; Linux; Tizen 6.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/94.0.4606.31 TV Safari/537.36"
            }
            Self::VisionOs => {
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15"
            }
        }
    }

    /// Deterministic headers attached to resolved `StreamSource` playback requests.
    pub fn stream_headers(self) -> Vec<(String, String)> {
        vec![
            ("User-Agent".to_string(), self.user_agent().to_string()),
            ("Origin".to_string(), INNERTUBE_BASE_URL.to_string()),
            ("Referer".to_string(), format!("{INNERTUBE_BASE_URL}/")),
        ]
    }
}

/// Builds an InnerTube `/player` JSON payload, attaching `serviceIntegrityDimensions.poToken`
/// for `InnerTubeClient::Web` when a non-empty token is supplied.
pub fn build_player_payload(
    video_id: &str,
    client: InnerTubeClient,
    po_token: Option<&str>,
) -> String {
    let mut payload = json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": client.client_name(),
                "clientVersion": client.client_version(),
                "hl": "en",
                "gl": "US"
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true
    });

    if client == InnerTubeClient::Web {
        if let Some(token) = po_token.map(str::trim).filter(|t| !t.is_empty()) {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "serviceIntegrityDimensions".to_string(),
                    json!({ "poToken": token }),
                );
            }
        }
    }

    payload.to_string()
}

/// Builds an InnerTube `/search` JSON payload.
pub fn build_search_payload(query: &str, client: InnerTubeClient) -> String {
    json!({
        "query": query,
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

/// Constructs an HTTP POST request targeting an InnerTube endpoint.
pub fn build_innertube_request(
    base_url: &str,
    path: &str,
    client: InnerTubeClient,
    body: String,
) -> HttpRequest {
    HttpRequest::post(format!("{base_url}{path}"), body)
        .with_header("Content-Type", "application/json")
        .with_header("User-Agent", client.user_agent())
        .with_header("X-YouTube-Client-Name", client.client_id_header())
        .with_header("X-YouTube-Client-Version", client.client_version())
        .with_header("Origin", INNERTUBE_BASE_URL)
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
}

#[derive(Deserialize)]
struct RawFormat {
    url: Option<String>,
    #[serde(rename = "mimeType")]
    mime_type: Option<String>,
    bitrate: Option<u64>,
    #[serde(rename = "audioSampleRate")]
    audio_sample_rate: Option<String>,
    #[serde(rename = "audioChannels")]
    audio_channels: Option<u16>,
}

struct SelectedFormat {
    url: String,
    codec: AudioCodec,
    bitrate_bps: u64,
    sample_rate_hz: u32,
    channels: u16,
}

/// Parses an InnerTube `/player` JSON response and selects the best Opus/AAC direct audio format.
pub fn parse_player_response(
    body: &str,
    track_id: &TrackId,
    client: InnerTubeClient,
) -> Result<StreamSource, PlaybackError> {
    let parsed: PlayerResponse =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!(
                "failed to parse {} /player JSON: {err}",
                client.client_name()
            ),
            recoverable: true,
        })?;

    if let Some(status) = parsed.playability_status {
        if status.status.as_deref() != Some("OK") {
            let reason = status
                .reason
                .unwrap_or_else(|| status.status.unwrap_or_else(|| "UNKNOWN".to_string()));
            return Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!("{} playability rejected: {reason}", client.client_name()),
                recoverable: true,
            });
        }
    } else {
        return Err(PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!(
                "{} response missing playabilityStatus",
                client.client_name()
            ),
            recoverable: true,
        });
    }

    let streaming_data =
        parsed
            .streaming_data
            .ok_or_else(|| PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!("{} response missing streamingData", client.client_name()),
                recoverable: true,
            })?;

    let best = select_best_audio_format(&streaming_data.adaptive_formats, false)
        .or_else(|| select_best_audio_format(&streaming_data.formats, true))
        .ok_or_else(|| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!(
                "{} response had no direct Opus/AAC audio format",
                client.client_name()
            ),
            recoverable: true,
        })?;

    let bitrate_kbps = u32::try_from(best.bitrate_bps / 1_000).unwrap_or(u32::MAX);
    let quality = if bitrate_kbps >= 128 {
        AudioQuality::High
    } else {
        AudioQuality::Standard
    };
    let expires_at_epoch_ms = extract_expire_epoch_ms(&best.url);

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
    })
}

fn select_best_audio_format(formats: &[RawFormat], allow_muxed: bool) -> Option<SelectedFormat> {
    let mut best: Option<SelectedFormat> = None;

    for raw in formats {
        let Some(url) = raw
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| u.starts_with("http"))
        else {
            continue;
        };
        let Some(mime_type) = raw.mime_type.as_deref() else {
            continue;
        };
        let Some(codec) = detect_audio_codec(mime_type, allow_muxed) else {
            continue;
        };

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

        let candidate_rank = (codec_priority(codec), bitrate_bps);
        let replace = match &best {
            None => true,
            Some(current) => candidate_rank > (codec_priority(current.codec), current.bitrate_bps),
        };

        if replace {
            best = Some(SelectedFormat {
                url: url.to_string(),
                codec,
                bitrate_bps,
                sample_rate_hz,
                channels,
            });
        }
    }

    best
}

/// Ranks audio codecs for stream selection.
///
/// `AudioCodec::Aac` (`MP4/AAC`) is preferred over `AudioCodec::Opus` because `symphonia 0.5`
/// decodes `MP4/AAC` in pure Rust on Android NDK (`arm64-v8a` / `armeabi-v7a`) without
/// requiring a C `libopus` toolchain.
fn codec_priority(codec: AudioCodec) -> u8 {
    match codec {
        AudioCodec::Aac => 2,
        AudioCodec::Opus => 1,
        _ => 0,
    }
}

fn detect_audio_codec(mime_type: &str, allow_muxed: bool) -> Option<AudioCodec> {
    let lower = mime_type.trim().to_ascii_lowercase();
    if !allow_muxed && !lower.starts_with("audio/") {
        return None;
    }
    if lower.contains("opus") {
        Some(AudioCodec::Opus)
    } else if lower.contains("mp4a") || lower.contains("aac") {
        Some(AudioCodec::Aac)
    } else {
        None
    }
}

/// Extracts the UNIX `expire` query parameter (seconds) and converts it to epoch milliseconds.
pub fn extract_expire_epoch_ms(url: &str) -> Option<u64> {
    let (_, query_with_frag) = url.split_once('?')?;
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

fn extract_text(value: &Value) -> Option<String> {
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

fn parse_duration_text_ms(text: &str) -> Option<u64> {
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
}
