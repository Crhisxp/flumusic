use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;

use crate::domain::{
    LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, ProviderId, Track,
};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::innertube::{
    InnerTubeClient, INNERTUBE_BASE_URL, INNERTUBE_PLAYER_PATH,
};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::timestamps_fit_duration;
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Non-vocal caption cues emitted by YouTube captions/ASR that should be stripped.
const NON_VOCAL_CUES: &[&str] = &[
    "[music]",
    "[música]",
    "[applause]",
    "[aplausos]",
    "[laughter]",
    "[risas]",
    "[instrumental]",
    "[cheering]",
    "[silence]",
    "(music)",
    "(música)",
    "(applause)",
    "(instrumental)",
];

#[derive(Deserialize)]
struct PlayerCaptionsEnvelope {
    captions: Option<PlayerCaptionsSection>,
}

#[derive(Deserialize)]
struct PlayerCaptionsSection {
    #[serde(rename = "playerCaptionsTracklistRenderer")]
    tracklist: Option<CaptionTracklistRenderer>,
}

#[derive(Deserialize)]
struct CaptionTracklistRenderer {
    #[serde(rename = "captionTracks", default)]
    caption_tracks: Vec<CaptionTrack>,
}

#[derive(Deserialize)]
struct CaptionTrack {
    #[serde(rename = "baseUrl")]
    base_url: Option<String>,
    kind: Option<String>,
    #[serde(rename = "languageCode")]
    #[allow(dead_code)]
    language_code: Option<String>,
}

#[derive(Deserialize)]
struct Json3Transcript {
    #[serde(default)]
    events: Vec<Json3Event>,
}

#[derive(Deserialize)]
struct Json3Event {
    #[serde(rename = "tStartMs")]
    t_start_ms: Option<u64>,
    #[serde(rename = "dDurationMs")]
    d_duration_ms: Option<u64>,
    #[serde(default)]
    segs: Vec<Json3Seg>,
}

#[derive(Deserialize)]
struct Json3Seg {
    utf8: Option<String>,
}

/// Last-resort `Line Synced` lyrics provider backed by YouTube InnerTube `/player`
/// captions (`fmt=json3`), prioritizing manual captions over auto-generated ASR.
pub struct YouTubeTranscriptProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl YouTubeTranscriptProvider {
    /// Creates a [`YouTubeTranscriptProvider`] targeting [`INNERTUBE_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, INNERTUBE_BASE_URL)
    }

    /// Creates a [`YouTubeTranscriptProvider`] targeting a custom `base_url`.
    pub fn with_base_url(http: Arc<dyn HttpClient>, base_url: impl Into<String>) -> Self {
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    fn build_player_request(&self, video_id: &str) -> HttpRequest {
        let client = InnerTubeClient::Android;
        let url = format!("{}{INNERTUBE_PLAYER_PATH}?prettyPrint=false", self.base_url);
        let body = json!({
            "videoId": video_id,
            "context": {
                "client": {
                    "clientName": client.client_name(),
                    "clientVersion": client.client_version(),
                    "hl": "en",
                    "gl": "US"
                }
            }
        })
        .to_string();

        HttpRequest::post(url, body)
            .with_header("Content-Type", "application/json")
            .with_header("User-Agent", client.user_agent())
            .with_header("X-YouTube-Client-Name", client.client_id_header())
            .with_header("X-YouTube-Client-Version", client.client_version())
            .with_timeouts(
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
            )
    }

    fn build_caption_request(&self, base_url: &str) -> HttpRequest {
        let url = if base_url.contains("fmt=") {
            base_url.to_string()
        } else if base_url.contains('?') {
            format!("{base_url}&fmt=json3")
        } else {
            format!("{base_url}?fmt=json3")
        };
        HttpRequest::get(url)
            .with_header("User-Agent", InnerTubeClient::Android.user_agent())
            .with_timeouts(
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
            )
    }

    fn rate_limited_error(track: &Track, response: &HttpResponse) -> PlaybackError {
        PlaybackError::RateLimited {
            provider: track.id.provider.clone(),
            retry_after_ms: parse_retry_after_ms(response),
            recoverable: true,
        }
    }

    fn network_error(detail: impl Into<String>) -> PlaybackError {
        PlaybackError::NetworkUnavailable {
            detail: format!("youtube_transcript: {}", detail.into()),
            recoverable: true,
        }
    }
}

impl LyricsProvider for YouTubeTranscriptProvider {
    fn provider_name(&self) -> &'static str {
        "YouTubeTranscript"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching captions on YouTube".to_string(),
                recoverable: true,
            });
        }
        Ok((payload.lines, payload.source))
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let video_id = track.id.external_id.trim();
        if track.id.provider != ProviderId::YouTube || !is_youtube_video_id(video_id) {
            return Ok(empty_lyrics_payload());
        }

        let player_resp = self.http.send(&self.build_player_request(video_id))?;
        match player_resp.status {
            429 => return Err(Self::rate_limited_error(track, &player_resp)),
            204 | 404 => return Ok(empty_lyrics_payload()),
            200 => {}
            status if status >= 500 => {
                return Err(Self::network_error(format!(
                    "/player returned HTTP {status}"
                )));
            }
            _ => return Ok(empty_lyrics_payload()),
        }

        let Some(caption_url) = select_caption_track_url(&player_resp.body) else {
            return Ok(empty_lyrics_payload());
        };

        let caption_resp = self.http.get(&self.build_caption_request(&caption_url))?;
        match caption_resp.status {
            429 => Err(Self::rate_limited_error(track, &caption_resp)),
            204 | 404 => Ok(empty_lyrics_payload()),
            200 => {
                let lines = parse_json3_transcript(&caption_resp.body);
                if lines.is_empty() || !timestamps_fit_duration(&lines, track.duration_ms) {
                    return Ok(empty_lyrics_payload());
                }
                Ok(LyricsPayload {
                    kind: LyricsKind::Synced,
                    source: LyricsSource::Embedded,
                    lines,
                })
            }
            status if status >= 500 => Err(Self::network_error(format!(
                "timedtext returned HTTP {status}"
            ))),
            _ => Ok(empty_lyrics_payload()),
        }
    }
}

fn empty_lyrics_payload() -> LyricsPayload {
    LyricsPayload {
        kind: LyricsKind::None,
        source: LyricsSource::None,
        lines: Vec::new(),
    }
}

fn is_youtube_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn select_caption_track_url(player_body: &str) -> Option<String> {
    let parsed: PlayerCaptionsEnvelope = serde_json::from_str(player_body).ok()?;
    let tracks = parsed.captions?.tracklist?.caption_tracks;
    if tracks.is_empty() {
        return None;
    }

    let mut manual_candidate: Option<String> = None;
    let mut asr_candidate: Option<String> = None;

    for ct in tracks {
        let Some(url) = ct
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        if url.contains("tlang=") {
            continue;
        }
        let is_asr = ct
            .kind
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("asr"));
        if !is_asr {
            if manual_candidate.is_none() {
                manual_candidate = Some(url.to_string());
            }
        } else if asr_candidate.is_none() {
            asr_candidate = Some(url.to_string());
        }
    }

    manual_candidate.or(asr_candidate)
}

/// Parses a YouTube `fmt=json3` caption payload into line-synced [`LyricsLine`]s,
/// filtering out non-vocal cues (`[Music]`, `[Applause]`, etc.) and empty events.
pub fn parse_json3_transcript(body: &str) -> Vec<LyricsLine> {
    let Ok(parsed) = serde_json::from_str::<Json3Transcript>(body) else {
        return Vec::new();
    };

    let mut lines: Vec<LyricsLine> = Vec::new();
    for event in parsed.events {
        let Some(start_ms) = event.t_start_ms else {
            continue;
        };
        let mut raw = String::new();
        for seg in event.segs {
            if let Some(piece) = seg.utf8 {
                raw.push_str(&piece);
            }
        }
        let cleaned = clean_caption_text(&raw);
        if cleaned.is_empty() {
            continue;
        }
        let end_ms = event
            .d_duration_ms
            .filter(|&d| d > 0)
            .map(|d| start_ms.saturating_add(d));
        if let Some(prev) = lines.last() {
            if prev.start_ms == start_ms && prev.text == cleaned {
                continue;
            }
        }
        lines.push(LyricsLine {
            start_ms,
            end_ms,
            text: cleaned,
            words: None,
        });
    }

    lines.sort_by_key(|l| l.start_ms);
    lines
}

fn clean_caption_text(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut trimmed = collapsed.trim().to_string();
    if trimmed.is_empty() {
        return String::new();
    }

    // Strip standalone non-vocal tags like "[Music]", "[Applause]", "♪ [Music] ♪"
    let without_notes = trimmed.replace(['♪', '♫'], "").trim().to_string();
    if without_notes.is_empty() {
        return String::new();
    }
    let lower = without_notes.to_ascii_lowercase();
    if NON_VOCAL_CUES.contains(&lower.as_str()) {
        return String::new();
    }

    // Strip inline "[Music]" / "[Applause]" tags while keeping surrounding vocals
    for cue in NON_VOCAL_CUES {
        if let Some(idx) = trimmed.to_ascii_lowercase().find(cue) {
            let end = idx + cue.len();
            if idx <= trimmed.len() && end <= trimmed.len() {
                trimmed.replace_range(idx..end, " ");
            }
        }
    }

    let final_clean = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if !final_clean.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    final_clean
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use crate::domain::TrackId;

    use super::*;

    struct MockHttp {
        responses: Mutex<VecDeque<Result<HttpResponse, PlaybackError>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl MockHttp {
        fn new(responses: Vec<Result<HttpResponse, PlaybackError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                requests: Mutex::new(Vec::new()),
            }
        }
    }

    impl HttpClient for MockHttp {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected GET request")
        }

        fn post(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected POST request")
        }
    }

    fn yt_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "dQw4w9WgXcQ".to_string(),
            },
            title: "Never Gonna Give You Up".to_string(),
            artist: "Rick Astley".to_string(),
            album: None,
            duration_ms: 213_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn prioritizes_manual_captions_over_asr_and_parses_json3_filtering_non_vocal_cues() {
        let player_json = serde_json::json!({
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": [
                        {
                            "baseUrl": "https://www.youtube.com/api/timedtext?v=dQw4w9WgXcQ&lang=en&kind=asr",
                            "kind": "asr",
                            "languageCode": "en"
                        },
                        {
                            "baseUrl": "https://www.youtube.com/api/timedtext?v=dQw4w9WgXcQ&lang=en",
                            "languageCode": "en"
                        }
                    ]
                }
            }
        })
        .to_string();

        let json3 = serde_json::json!({
            "events": [
                {
                    "tStartMs": 500,
                    "dDurationMs": 2000,
                    "segs": [{ "utf8": "[Music]" }]
                },
                {
                    "tStartMs": 3000,
                    "dDurationMs": 1500,
                    "segs": [{ "utf8": "♪ ♪" }]
                },
                {
                    "tStartMs": 18000,
                    "dDurationMs": 3200,
                    "segs": [
                        { "utf8": "We're no strangers " },
                        { "utf8": "to love\n" }
                    ]
                },
                {
                    "tStartMs": 22000,
                    "dDurationMs": 2800,
                    "segs": [{ "utf8": "[Applause] You know the rules" }]
                }
            ]
        })
        .to_string();

        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_json,
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: json3,
            }),
        ]));

        let provider = YouTubeTranscriptProvider::new(http.clone());
        assert_eq!(provider.provider_name(), "YouTubeTranscript");

        let payload = provider.fetch_lyrics_payload(&yt_track()).unwrap();
        assert_eq!(payload.kind, LyricsKind::Synced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines.len(), 2);
        assert_eq!(payload.lines[0].start_ms, 18_000);
        assert_eq!(payload.lines[0].end_ms, Some(21_200));
        assert_eq!(payload.lines[0].text, "We're no strangers to love");
        assert_eq!(payload.lines[1].text, "You know the rules");

        let reqs = http.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        // Must pick manual caption track (without kind=asr) and append &fmt=json3
        assert!(!reqs[1].url.contains("kind=asr"));
        assert!(reqs[1].url.contains("fmt=json3"));
    }

    #[test]
    fn falls_back_to_asr_when_no_manual_track_and_skips_non_youtube_ids() {
        let player_json = serde_json::json!({
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": [
                        {
                            "baseUrl": "https://www.youtube.com/api/timedtext?v=dQw4w9WgXcQ&lang=en&kind=asr",
                            "kind": "asr",
                            "languageCode": "en"
                        }
                    ]
                }
            }
        })
        .to_string();
        let json3 = serde_json::json!({
            "events": [
                {
                    "tStartMs": 5000,
                    "dDurationMs": 2000,
                    "segs": [{ "utf8": "ASR line" }]
                }
            ]
        })
        .to_string();

        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_json,
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: json3,
            }),
        ]));
        let provider = YouTubeTranscriptProvider::new(http.clone());

        let non_yt = Track {
            id: TrackId {
                provider: ProviderId::LocalFile,
                external_id: "local-1".to_string(),
            },
            ..yt_track()
        };
        assert_eq!(
            provider.fetch_lyrics_payload(&non_yt).unwrap().kind,
            LyricsKind::None
        );
        assert!(http.requests.lock().unwrap().is_empty());

        let res = provider.fetch_lyrics_payload(&yt_track()).unwrap();
        assert_eq!(res.kind, LyricsKind::Synced);
        assert_eq!(res.lines[0].text, "ASR line");
    }

    #[test]
    fn covers_fetch_lyrics_http_errors_caption_selection_and_parser_edge_cases() {
        let player_ok = serde_json::json!({
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": [
                        { "baseUrl": "   " },
                        { "baseUrl": "https://www.youtube.com/api/timedtext?v=dQw4w9WgXcQ&tlang=es" },
                        { "baseUrl": "https://www.youtube.com/api/timedtext" }
                    ]
                }
            }
        })
        .to_string();
        let player_fmt_present = serde_json::json!({
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": [
                        { "baseUrl": "https://www.youtube.com/api/timedtext?v=dQw4w9WgXcQ&fmt=json3" }
                    ]
                }
            }
        })
        .to_string();
        let player_empty_tracks = serde_json::json!({
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": []
                }
            }
        })
        .to_string();
        let json3_ok = serde_json::json!({
            "events": [
                { "segs": [{ "utf8": "Missing timestamp" }] },
                { "tStartMs": 1000, "dDurationMs": 1000, "segs": [{ "utf8": "   " }] },
                { "tStartMs": 2000, "dDurationMs": 1000, "segs": [{ "utf8": "... !!!" }] },
                { "tStartMs": 5000, "dDurationMs": 2000, "segs": [{ "utf8": "Valid line" }] },
                { "tStartMs": 5000, "dDurationMs": 2000, "segs": [{ "utf8": "Valid line" }] }
            ]
        })
        .to_string();
        let json3_empty = serde_json::json!({ "events": [] }).to_string();

        let http = Arc::new(MockHttp::new(vec![
            // 1. fetch_lyrics success (and base_url without `?` -> `?fmt=json3`)
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_ok.clone(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: json3_ok,
            }),
            // 2. fetch_lyrics empty -> LyricsUnavailable
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 3. /player 429 -> RateLimited
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "3".to_string())],
                body: String::new(),
            }),
            // 4. /player 503 -> NetworkUnavailable
            Ok(HttpResponse {
                status: 503,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 5. /player 418 -> empty payload
            Ok(HttpResponse {
                status: 418,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 6. /player 200 with empty captionTracks -> empty payload
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_empty_tracks,
            }),
            // 7. timedtext 429 -> RateLimited (with fmt= already present)
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_fmt_present.clone(),
            }),
            Ok(HttpResponse {
                status: 429,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 8. timedtext 404 -> empty payload
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_fmt_present.clone(),
            }),
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 9. timedtext 502 -> NetworkUnavailable
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_fmt_present.clone(),
            }),
            Ok(HttpResponse {
                status: 502,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 10. timedtext 418 -> empty payload
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_fmt_present.clone(),
            }),
            Ok(HttpResponse {
                status: 418,
                headers: Vec::new(),
                body: String::new(),
            }),
            // 11. timedtext 200 empty events -> empty payload
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: player_ok,
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: json3_empty,
            }),
        ]));

        let provider = YouTubeTranscriptProvider::new(http.clone());
        let track = yt_track();

        let (lines, source) = provider.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Embedded);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Valid line");

        assert!(matches!(
            provider.fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));
        assert!(matches!(
            provider.fetch_lyrics_payload(&track),
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(3_000),
                ..
            })
        ));
        assert!(matches!(
            provider.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert!(matches!(
            provider.fetch_lyrics_payload(&track),
            Err(PlaybackError::RateLimited { .. })
        ));
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert!(matches!(
            provider.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );

        assert!(parse_json3_transcript("not-valid-json").is_empty());

        let reqs = http.requests.lock().unwrap();
        assert_eq!(
            reqs[1].url,
            "https://www.youtube.com/api/timedtext?fmt=json3"
        );
        assert_eq!(
            reqs[8].url,
            "https://www.youtube.com/api/timedtext?v=dQw4w9WgXcQ&fmt=json3"
        );
    }
}
