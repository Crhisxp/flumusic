use std::sync::Arc;

use serde::Deserialize;

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{parse_lyrics_payload, parse_ttml_lyrics, timestamps_fit_duration};
use super::lrclib::{percent_encode, LRCLIB_USER_AGENT};
use super::normalize::{
    fallback_non_empty, normalize_artist_for_enhanced_search, normalize_artist_for_lyrics,
    normalize_title_for_enhanced_search, normalize_title_for_lyrics_with_artist,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Default base URL for the Unison community word-synced lyrics API (`aeri` / Better Lyrics).
pub const UNISON_BASE_URL: &str = "https://unison.betterlyrics.org/lyrics";

#[derive(Deserialize)]
struct UnisonEnvelope {
    success: Option<bool>,
    data: Option<UnisonData>,
}

#[derive(Deserialize)]
struct UnisonData {
    lyrics: Option<String>,
    format: Option<String>,
}

/// Community word-by-word (`richsync` TTML / LRC) lyrics provider backed by Unison
/// (`https://unison.betterlyrics.org/lyrics`), prioritizing direct YouTube `videoId` matching
/// plus normalized song/artist/album/duration metadata.
pub struct UnisonLyricsProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl UnisonLyricsProvider {
    /// Creates a [`UnisonLyricsProvider`] targeting [`UNISON_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, UNISON_BASE_URL)
    }

    /// Creates a [`UnisonLyricsProvider`] targeting a custom `base_url`.
    pub fn with_base_url(http: Arc<dyn HttpClient>, base_url: impl Into<String>) -> Self {
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    fn build_request(&self, url: String) -> HttpRequest {
        HttpRequest::get(url)
            .with_header("User-Agent", LRCLIB_USER_AGENT)
            .with_timeouts(
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
            )
    }

    fn build_lyrics_url(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
        include_video_id: bool,
        include_album: bool,
    ) -> String {
        let duration_secs = (track.duration_ms as f64 / 1000.0).round() as u64;
        let mut params = Vec::new();
        if include_video_id {
            params.push(format!("v={}", percent_encode(track.id.external_id.trim())));
        }
        params.push(format!("song={}", percent_encode(title)));
        params.push(format!("artist={}", percent_encode(artist)));
        params.push(format!("duration={duration_secs}"));

        if include_album {
            if let Some(album) = track.album.as_deref() {
                let trimmed = album.trim();
                if !trimmed.is_empty() {
                    params.push(format!("album={}", percent_encode(trimmed)));
                }
            }
        }

        format!("{}?{}", self.base_url, params.join("&"))
    }

    fn query_once(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
        include_video_id: bool,
        include_album: bool,
    ) -> Result<LyricsPayload, PlaybackError> {
        let url = self.build_lyrics_url(track, title, artist, include_video_id, include_album);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            204 | 404 => Ok(empty_lyrics_payload()),
            200 => Ok(parse_unison_body(&response.body, track.duration_ms)),
            status if status >= 500 => Err(Self::network_error(format!("returned HTTP {status}"))),
            _ => Ok(empty_lyrics_payload()),
        }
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
            detail: format!("unison /lyrics: {}", detail.into()),
            recoverable: true,
        }
    }
}

impl LyricsProvider for UnisonLyricsProvider {
    fn provider_name(&self) -> &'static str {
        "Unison"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching lyrics on Unison".to_string(),
                recoverable: true,
            });
        }
        Ok((payload.lines, payload.source))
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let artist = fallback_non_empty(&normalize_artist_for_lyrics(&track.artist), &track.artist);
        let title = fallback_non_empty(
            &normalize_title_for_lyrics_with_artist(&track.title, &artist),
            &track.title,
        );
        if title.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let first = self.query_once(track, &title, &artist, true, true)?;
        if first.kind != LyricsKind::None {
            return Ok(first);
        }

        // Progressive fallback: retry with primary artist (stripping &, ,, x, con, feat.)
        // and clean title without MV videoId/album when metadata differs or title carried
        // official-video / collaborator noise.
        let primary_artist = fallback_non_empty(
            &normalize_artist_for_enhanced_search(&track.artist),
            &artist,
        );
        let enhanced_title =
            fallback_non_empty(&normalize_title_for_enhanced_search(&title), &title);
        let title_had_noise = track.title.trim() != title;
        if primary_artist != artist || enhanced_title != title || title_had_noise {
            return self.query_once(track, &enhanced_title, &primary_artist, false, false);
        }

        Ok(first)
    }
}

fn empty_lyrics_payload() -> LyricsPayload {
    LyricsPayload {
        kind: LyricsKind::None,
        source: LyricsSource::None,
        lines: Vec::new(),
    }
}

fn parse_unison_body(body: &str, track_duration_ms: u64) -> LyricsPayload {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return empty_lyrics_payload();
    }

    let Ok(envelope) = serde_json::from_str::<UnisonEnvelope>(trimmed) else {
        return empty_lyrics_payload();
    };
    if envelope.success == Some(false) {
        return empty_lyrics_payload();
    }
    let Some(data) = envelope.data else {
        return empty_lyrics_payload();
    };
    let Some(raw_lyrics) = data
        .lyrics
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return empty_lyrics_payload();
    };

    let format = data
        .format
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_ttml = format == "ttml" || raw_lyrics.contains("<tt");
    if is_ttml {
        let lines = parse_ttml_lyrics(raw_lyrics);
        if lines.is_empty() || !timestamps_fit_duration(&lines, track_duration_ms) {
            return empty_lyrics_payload();
        }
        let kind = if lines
            .iter()
            .any(|line| line.words.as_ref().is_some_and(|w| !w.is_empty()))
        {
            LyricsKind::Enhanced
        } else {
            LyricsKind::Synced
        };
        return LyricsPayload {
            kind,
            source: LyricsSource::Embedded,
            lines,
        };
    }

    let payload = parse_lyrics_payload(Some(raw_lyrics), Some(raw_lyrics), LyricsSource::Embedded);
    if matches!(payload.kind, LyricsKind::Enhanced | LyricsKind::Synced)
        && !timestamps_fit_duration(&payload.lines, track_duration_ms)
    {
        return empty_lyrics_payload();
    }
    payload
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use crate::domain::{ProviderId, TrackId};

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
                .expect("unexpected extra HTTP request")
        }
    }

    #[test]
    fn unison_queries_by_video_id_and_parses_word_synced_ttml() {
        let ttml = r#"<tt><body><div><p begin="0:01.640" end="0:02.550"><span begin="0:01.640" end="0:02.100">Hey,</span> <span begin="0:02.100" end="0:02.550">boy</span></p></div></body></tt>"#;
        let json = serde_json::json!({
            "success": true,
            "data": {
                "videoId": "Xk_vH2uOb2c",
                "lyrics": ttml,
                "format": "ttml",
                "syncType": "richsync"
            }
        })
        .to_string();

        let http = Arc::new(MockHttp::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: json,
        })]));
        let provider = UnisonLyricsProvider::new(http.clone());
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "Xk_vH2uOb2c".to_string(),
            },
            title: "Slayyyter - hey boyyy (Official Video) | VEVO".to_string(),
            artist: "Slayyyter - Topic".to_string(),
            album: Some("wor$t man in america".to_string()),
            duration_ms: 278_000,
            artwork_url: None,
            explicit: false,
        };

        let payload = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.lines.len(), 1);
        assert_eq!(payload.lines[0].words.as_ref().unwrap().len(), 2);

        let reqs = http.requests.lock().unwrap();
        assert!(reqs[0].url.contains("v=Xk_vH2uOb2c"));
        assert!(reqs[0].url.contains("song=hey%20boyyy"));
        assert!(reqs[0].url.contains("artist=Slayyyter"));
        assert!(reqs[0].url.contains("duration=278"));
    }

    #[test]
    fn unison_rejects_out_of_duration_ttml_and_handles_404_and_429() {
        let too_long_ttml = r#"<tt><body><div><p begin="9:00.000" end="9:05.000"><span begin="9:00.000" end="9:05.000">Late</span></p></div></body></tt>"#;
        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": too_long_ttml, "format": "ttml" }
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "10".to_string())],
                body: String::new(),
            }),
        ]));
        let provider = UnisonLyricsProvider::new(http);
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-short".to_string(),
            },
            title: "Short Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        };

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
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(10_000),
                ..
            })
        ));
    }

    #[test]
    fn unison_provider_name_fetch_lyrics_and_empty_title_handling() {
        let ttml = r#"<tt><body><div><p begin="0:01.000" end="0:03.000">Line without spans</p></div></body></tt>"#;
        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": ttml, "format": "ttml" }
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 204,
                headers: Vec::new(),
                body: String::new(),
            }),
        ]));
        let provider = UnisonLyricsProvider::new(http.clone());
        assert_eq!(provider.provider_name(), "Unison");

        // Blank title returns empty payload without sending any HTTP request.
        let blank_track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-blank".to_string(),
            },
            title: "   ".to_string(),
            artist: "Artist".to_string(),
            album: Some("   ".to_string()),
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        };
        assert_eq!(
            provider.fetch_lyrics_payload(&blank_track).unwrap().kind,
            LyricsKind::None
        );
        assert!(http.requests.lock().unwrap().is_empty());

        // Non-empty track with whitespace album omits &album= and succeeds in fetch_lyrics.
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-sync".to_string(),
            },
            title: "Line Synced Song".to_string(),
            artist: "Artist".to_string(),
            album: Some("   ".to_string()),
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        };
        let (lines, source) = provider.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Embedded);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Line without spans");
        assert!(!http.requests.lock().unwrap()[0].url.contains("&album="));

        // 204 causes fetch_lyrics to return LyricsUnavailable.
        assert!(matches!(
            provider.fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));
    }

    #[test]
    fn unison_handles_http_status_codes_and_body_edge_cases() {
        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 503,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 400,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: "   ".to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: "{not json".to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": false,
                    "data": { "lyrics": "[00:01.00]Ignored" }
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({ "success": true }).to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": "   ", "format": "lrc" }
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": "[00:01.00]First line\n[00:05.00]Second line", "format": "lrc" }
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": "[09:00.00]Too late", "format": "lrc" }
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": "Plain line one\nPlain line two", "format": "plain" }
                })
                .to_string(),
            }),
        ]));
        let provider = UnisonLyricsProvider::new(http);
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-edge".to_string(),
            },
            title: "Edge Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        };

        // 503 -> NetworkUnavailable
        assert!(matches!(
            provider.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        // 400 -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // Empty body -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // Malformed JSON -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // success=false -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // missing data -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // blank lyrics -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // Valid LRC -> Synced
        let lrc_ok = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(lrc_ok.kind, LyricsKind::Synced);
        assert_eq!(lrc_ok.lines.len(), 2);
        // Out-of-duration LRC -> empty
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        // Plain lyrics -> Plain
        let plain = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(plain.kind, LyricsKind::Plain);
        assert_eq!(plain.lines.len(), 2);
    }

    #[test]
    fn unison_retries_with_primary_artist_and_clean_title_on_collaborations() {
        let ttml = r#"<tt><body><div><p begin="0:05.000" end="0:08.000"><span begin="0:05.000" end="0:06.500">Make</span> <span begin="0:06.500" end="0:08.000">me smile</span></p></div></body></tt>"#;
        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "success": true,
                    "data": { "lyrics": ttml, "format": "ttml" }
                })
                .to_string(),
            }),
        ]));
        let provider = UnisonLyricsProvider::new(http.clone());
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "mvSmile1234".to_string(),
            },
            title: "Smile (con Carolina Liar)".to_string(),
            artist: "Martin Garrix & Carolina Liar".to_string(),
            album: Some("Smile - Single".to_string()),
            duration_ms: 196_000,
            artwork_url: None,
            explicit: false,
        };

        let payload = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.lines[0].text, "Make me smile");

        let reqs = http.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        // Attempt 1: full videoId + album + full artist
        assert!(reqs[0].url.contains("v=mvSmile1234"));
        assert!(reqs[0].url.contains("song=Smile"));
        assert!(reqs[0].url.contains("album=Smile"));
        // Attempt 2: primary artist ("Martin Garrix") without MV videoId
        assert!(!reqs[1].url.contains("v="));
        assert!(reqs[1].url.contains("song=Smile"));
        assert!(reqs[1].url.contains("artist=Martin%20Garrix"));
    }
}
