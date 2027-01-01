use std::sync::Arc;

use serde::Deserialize;

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{parse_ttml_lyrics, timestamps_fit_duration};
use super::lrclib::{percent_encode, LRCLIB_USER_AGENT};
use super::normalize::{
    fallback_non_empty, normalize_artist_for_enhanced_search, normalize_artist_for_lyrics,
    normalize_title_for_enhanced_search, normalize_title_for_lyrics_with_artist,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Default base URL for the BetterLyrics TTML API.
pub const BETTER_LYRICS_BASE_URL: &str = "https://lyrics-api.boidu.dev";

#[derive(Deserialize)]
struct BetterLyricsResponse {
    ttml: Option<String>,
}

/// Western word-by-word TTML lyrics provider backed by BetterLyrics (`/getLyrics`).
pub struct BetterLyricsProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl BetterLyricsProvider {
    /// Creates a [`BetterLyricsProvider`] targeting [`BETTER_LYRICS_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, BETTER_LYRICS_BASE_URL)
    }

    /// Creates a [`BetterLyricsProvider`] targeting a custom `base_url`.
    pub fn with_base_url(http: Arc<dyn HttpClient>, base_url: impl Into<String>) -> Self {
        let trimmed = base_url.into().trim_end_matches('/').to_string();
        Self {
            http,
            base_url: trimmed,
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

    fn build_get_lyrics_url(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
        include_album: bool,
    ) -> String {
        let duration_secs = (track.duration_ms as f64 / 1000.0).round() as u64;
        let mut url = format!(
            "{}/getLyrics?s={}&a={}&d={duration_secs}",
            self.base_url,
            percent_encode(title),
            percent_encode(artist),
        );

        if include_album {
            if let Some(album) = track.album.as_deref() {
                let trimmed = album.trim();
                if !trimmed.is_empty() {
                    url.push_str("&al=");
                    url.push_str(&percent_encode(trimmed));
                }
            }
        }

        url
    }

    fn query_once(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
        include_album: bool,
    ) -> Result<LyricsPayload, PlaybackError> {
        let url = self.build_get_lyrics_url(track, title, artist, include_album);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            204 | 404 => Ok(empty_lyrics_payload()),
            200 => Ok(parse_better_lyrics_body(&response.body, track.duration_ms)),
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
            detail: format!("betterlyrics /getLyrics: {}", detail.into()),
            recoverable: true,
        }
    }
}

impl LyricsProvider for BetterLyricsProvider {
    fn provider_name(&self) -> &'static str {
        "BetterLyrics"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching lyrics on BetterLyrics".to_string(),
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

        let first = self.query_once(track, &title, &artist, true)?;
        if first.kind != LyricsKind::None {
            return Ok(first);
        }

        let primary_artist = fallback_non_empty(
            &normalize_artist_for_enhanced_search(&track.artist),
            &artist,
        );
        let enhanced_title =
            fallback_non_empty(&normalize_title_for_enhanced_search(&title), &title);
        if primary_artist != artist || enhanced_title != title {
            return self.query_once(track, &enhanced_title, &primary_artist, false);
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

fn parse_better_lyrics_body(body: &str, track_duration_ms: u64) -> LyricsPayload {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return empty_lyrics_payload();
    }

    let raw_ttml = if trimmed.starts_with('{') {
        match serde_json::from_str::<BetterLyricsResponse>(trimmed) {
            Ok(parsed) => match parsed.ttml {
                Some(ttml) => ttml,
                None => return empty_lyrics_payload(),
            },
            Err(_) => return empty_lyrics_payload(),
        }
    } else {
        trimmed.to_string()
    };

    let lines = parse_ttml_lyrics(&raw_ttml);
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

    LyricsPayload {
        kind,
        source: LyricsSource::Embedded,
        lines,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use crate::domain::{ProviderId, TrackId};

    use super::*;

    struct MockHttpClient {
        responses: Mutex<VecDeque<Result<HttpResponse, PlaybackError>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl MockHttpClient {
        fn with_responses(responses: Vec<Result<HttpResponse, PlaybackError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn recorded_requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpClient for MockHttpClient {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra HTTP request")
        }
    }

    fn ok_response(body: &str) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: body.to_string(),
        })
    }

    fn status_response(
        status: u16,
        headers: Vec<(&str, &str)>,
    ) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status,
            headers: headers
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: String::new(),
        })
    }

    fn sample_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-bl-1".to_string(),
            },
            title: "Instant Crush (feat. Julian Casablancas) [Official Video]".to_string(),
            artist: "Daft Punk - Topic".to_string(),
            album: Some("Random Access Memories".to_string()),
            duration_ms: 337_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn builds_normalized_url_and_parses_json_envelope_with_spaces_and_backing_vocals() {
        let ttml = r#"<tt xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div>
            <p begin="10s" end="13s"><span begin="10s" end="11s">Hello</span> <span begin="11s" end="12s">world</span></p>
            <p begin="14s" end="16s" ttm:role="x-bg"><span begin="14s" end="15s">ooh</span> <span begin="15s" end="16s">yeah</span></p>
        </div></body></tt>"#;
        let json_body = serde_json::json!({ "ttml": ttml }).to_string();

        let http = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            &json_body,
        )]));
        let provider = BetterLyricsProvider::new(http.clone());
        assert_eq!(provider.provider_name(), "BetterLyrics");

        let payload = provider.fetch_lyrics_payload(&sample_track()).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines.len(), 2);
        assert_eq!(payload.lines[0].text, "Hello world");
        let w0: String = payload.lines[0]
            .words
            .as_ref()
            .unwrap()
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(w0, "Hello world");
        assert_eq!(payload.lines[1].text, "(ooh yeah)");
        let w1: String = payload.lines[1]
            .words
            .as_ref()
            .unwrap()
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(w1, "(ooh yeah)");

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].url,
            "https://lyrics-api.boidu.dev/getLyrics?s=Instant%20Crush&a=Daft%20Punk&d=337&al=Random%20Access%20Memories"
        );
        assert_eq!(
            reqs[0].connect_timeout_ms,
            DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS
        );
        assert_eq!(reqs[0].read_timeout_ms, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS);
    }

    #[test]
    fn parses_raw_ttml_synced_and_falls_back_to_raw_title_without_album() {
        let raw_ttml = r#"<tt><body><p begin="5s" end="9s">Line only synced</p></body></tt>"#;
        let http = Arc::new(MockHttpClient::with_responses(vec![ok_response(raw_ttml)]));
        let provider = BetterLyricsProvider::with_base_url(http.clone(), "https://bl.test/");
        let track = Track {
            title: "(Lyrics)".to_string(),
            artist: "   ".to_string(),
            album: None,
            duration_ms: 120_000,
            ..sample_track()
        };

        let payload = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(payload.kind, LyricsKind::Synced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines[0].text, "Line only synced");
        assert!(payload.lines[0].words.is_none());

        let reqs = http.recorded_requests();
        assert_eq!(
            reqs[0].url,
            "https://bl.test/getLyrics?s=%28Lyrics%29&a=&d=120"
        );
        assert!(!reqs[0].url.contains("&al="));
    }

    #[test]
    fn rejects_duration_mismatch_and_handles_empty_404_204_429_5xx_and_fetch_lyrics() {
        let track = sample_track();

        // Duration mismatch (> track_duration_ms + 30_000) -> LyricsKind::None
        let too_long_ttml = r#"<tt><body><p begin="400s" end="410s"><span begin="400s" end="410s">Late</span></p></body></tt>"#;
        let http_mismatch = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            too_long_ttml,
        )]));
        assert_eq!(
            BetterLyricsProvider::new(http_mismatch)
                .fetch_lyrics_payload(&track)
                .unwrap()
                .kind,
            LyricsKind::None
        );

        // 404, 204, empty body, invalid JSON, null ttml, invalid TTML -> LyricsKind::None
        let http_none = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(204, vec![]),
            ok_response("   "),
            ok_response("{not valid json"),
            ok_response(r#"{"ttml":null}"#),
            ok_response("<tt><body>not ttml lines</body></tt>"),
            status_response(400, vec![]),
        ]));
        let provider_none = BetterLyricsProvider::new(http_none);
        for _ in 0..7 {
            let p = provider_none.fetch_lyrics_payload(&track).unwrap();
            assert_eq!(p.kind, LyricsKind::None);
            assert_eq!(p.source, LyricsSource::None);
            assert!(p.lines.is_empty());
        }

        // 429 -> RateLimited
        let http_429 = Arc::new(MockHttpClient::with_responses(vec![status_response(
            429,
            vec![("Retry-After", "18")],
        )]));
        assert_eq!(
            BetterLyricsProvider::new(http_429)
                .fetch_lyrics_payload(&track)
                .unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(18_000),
                recoverable: true,
            }
        );

        // 500 & transport error -> NetworkUnavailable
        let http_500 = Arc::new(MockHttpClient::with_responses(vec![
            status_response(502, vec![]),
            Err(PlaybackError::NetworkUnavailable {
                detail: "dns failed".to_string(),
                recoverable: true,
            }),
        ]));
        let p_err = BetterLyricsProvider::new(http_500);
        assert!(matches!(
            p_err.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert!(matches!(
            p_err.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));

        // fetch_lyrics bridge: hit vs unavailable
        let hit_ttml = r#"<tt><body><p begin="1s" end="2s"><span begin="1s" end="2s">Hi</span></p></body></tt>"#;
        let http_bridge = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(hit_ttml),
            status_response(404, vec![]),
        ]));
        let bridge_provider = BetterLyricsProvider::new(http_bridge);
        let (lines, source) = bridge_provider.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Embedded);
        assert_eq!(lines[0].text, "Hi");
        assert!(matches!(
            bridge_provider.fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));

        // Empty title skips HTTP
        let empty_track = Track {
            title: "   ".to_string(),
            ..track
        };
        let http_unused = Arc::new(MockHttpClient::with_responses(Vec::new()));
        assert_eq!(
            BetterLyricsProvider::new(http_unused.clone())
                .fetch_lyrics_payload(&empty_track)
                .unwrap()
                .kind,
            LyricsKind::None
        );
        assert!(http_unused.recorded_requests().is_empty());
    }

    #[test]
    fn retries_with_primary_artist_on_collab_track_when_full_artist_returns_404() {
        let ttml = r#"<tt><body><p begin="4s" end="7s"><span begin="4s" end="5s">Smile</span> <span begin="5s" end="7s">again</span></p></body></tt>"#;
        let http = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_response(&serde_json::json!({ "ttml": ttml }).to_string()),
        ]));
        let provider = BetterLyricsProvider::new(http.clone());
        let collab = Track {
            title: "Smile (con Carolina Liar)".to_string(),
            artist: "Martin Garrix & Carolina Liar".to_string(),
            album: Some("Smile".to_string()),
            duration_ms: 196_000,
            ..sample_track()
        };

        let payload = provider.fetch_lyrics_payload(&collab).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.lines[0].text, "Smile again");

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0]
            .url
            .contains("a=Martin%20Garrix%20%26%20Carolina%20Liar"));
        assert!(reqs[0].url.contains("&al=Smile"));
        assert!(reqs[1].url.contains("s=Smile&a=Martin%20Garrix&d=196"));
        assert!(!reqs[1].url.contains("&al="));
    }
}
