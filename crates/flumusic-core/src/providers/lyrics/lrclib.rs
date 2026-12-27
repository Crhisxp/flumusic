use std::sync::Arc;

use serde::Deserialize;

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{parse_lrc, parse_lyrics_payload};
use super::normalize::{
    is_duration_within_tolerance, normalize_artist_for_lyrics, normalize_title_for_lyrics,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// User-Agent sent on every request to LRCLIB.
pub const LRCLIB_USER_AGENT: &str = "Flumusic/0.1.0";

/// Default base URL for the LRCLIB API.
pub const LRCLIB_BASE_URL: &str = "https://lrclib.net";

#[derive(Deserialize)]
struct LrclibEntry {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
    duration: Option<f64>,
}

/// Synchronized lyrics provider backed by LRCLIB (`/api/get` with `/api/search` fallback).
pub struct LrclibProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl LrclibProvider {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, LRCLIB_BASE_URL)
    }

    pub fn with_base_url(http: Arc<dyn HttpClient>, base_url: impl Into<String>) -> Self {
        let raw = base_url.into();
        let trimmed = raw.trim_end_matches('/').to_string();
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

    fn build_get_url(&self, track: &Track, title: &str, artist: &str) -> String {
        let duration_secs = (track.duration_ms as f64 / 1000.0).round() as u64;
        let mut url = format!(
            "{}/api/get?track_name={}&artist_name={}&duration={duration_secs}",
            self.base_url,
            percent_encode(title),
            percent_encode(artist),
        );

        if let Some(album) = track.album.as_deref() {
            let trimmed = album.trim();
            if !trimmed.is_empty() {
                url.push_str("&album_name=");
                url.push_str(&percent_encode(trimmed));
            }
        }

        url
    }

    fn build_search_url(&self, title: &str, artist: &str) -> String {
        format!(
            "{}/api/search?track_name={}&artist_name={}",
            self.base_url,
            percent_encode(title),
            percent_encode(artist),
        )
    }

    fn rate_limited_error(track: &Track, response: &HttpResponse) -> PlaybackError {
        PlaybackError::RateLimited {
            provider: track.id.provider.clone(),
            retry_after_ms: parse_retry_after_ms(response),
            recoverable: true,
        }
    }

    fn unavailable_error(track: &Track, reason: impl Into<String>) -> PlaybackError {
        PlaybackError::LyricsUnavailable {
            track_id: track.id.clone(),
            reason: reason.into(),
            recoverable: true,
        }
    }

    fn transient_http_error(endpoint: &str, detail: impl Into<String>) -> PlaybackError {
        PlaybackError::NetworkUnavailable {
            detail: format!("lrclib /api/{endpoint}: {}", detail.into()),
            recoverable: true,
        }
    }

    fn search_fallback_payload(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
    ) -> Result<LyricsPayload, PlaybackError> {
        let url = self.build_search_url(title, artist);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            404 => Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
            200 => {
                let entries: Vec<LrclibEntry> =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::transient_http_error("search", format!("invalid JSON: {err}"))
                    })?;

                let mut first_plain: Option<LyricsPayload> = None;
                for entry in &entries {
                    if let Some(payload) = extract_valid_payload(entry, track.duration_ms) {
                        match payload.kind {
                            LyricsKind::Enhanced | LyricsKind::Synced => return Ok(payload),
                            LyricsKind::Plain => {
                                if first_plain.is_none() {
                                    first_plain = Some(payload);
                                }
                            }
                            LyricsKind::None => {}
                        }
                    }
                }

                Ok(first_plain.unwrap_or(LyricsPayload {
                    kind: LyricsKind::None,
                    source: LyricsSource::None,
                    lines: Vec::new(),
                }))
            }
            status => Err(Self::transient_http_error(
                "search",
                format!("returned HTTP {status}"),
            )),
        }
    }

    fn search_fallback(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let url = self.build_search_url(title, artist);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            404 => Err(Self::unavailable_error(
                track,
                "lrclib /api/search returned 404",
            )),
            200 => {
                let entries: Vec<LrclibEntry> =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::unavailable_error(
                            track,
                            format!("failed to parse lrclib /api/search JSON: {err}"),
                        )
                    })?;

                for entry in &entries {
                    if let Some(lines) = extract_valid_lines(entry, track.duration_ms) {
                        return Ok((lines, LyricsSource::Lrclib));
                    }
                }

                Err(Self::unavailable_error(
                    track,
                    "no matching synced lyrics in lrclib /api/search results",
                ))
            }
            status => Err(Self::unavailable_error(
                track,
                format!("lrclib /api/search returned HTTP {status}"),
            )),
        }
    }
}

impl LyricsProvider for LrclibProvider {
    fn provider_name(&self) -> &'static str {
        "LRCLIB"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let title = normalize_title_for_lyrics(&track.title);
        let artist = normalize_artist_for_lyrics(&track.artist);

        let get_url = self.build_get_url(track, &title, &artist);
        let response = self.http.get(&self.build_request(get_url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            200 => {
                let entry: LrclibEntry = serde_json::from_str(&response.body).map_err(|err| {
                    Self::unavailable_error(
                        track,
                        format!("failed to parse lrclib /api/get JSON: {err}"),
                    )
                })?;

                if let Some(lines) = extract_valid_lines(&entry, track.duration_ms) {
                    Ok((lines, LyricsSource::Lrclib))
                } else {
                    self.search_fallback(track, &title, &artist)
                }
            }
            404 => self.search_fallback(track, &title, &artist),
            status => Err(Self::unavailable_error(
                track,
                format!("lrclib /api/get returned HTTP {status}"),
            )),
        }
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let title = normalize_title_for_lyrics(&track.title);
        let artist = normalize_artist_for_lyrics(&track.artist);

        let get_url = self.build_get_url(track, &title, &artist);
        let response = self.http.get(&self.build_request(get_url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            200 => {
                let entry: LrclibEntry = serde_json::from_str(&response.body).map_err(|err| {
                    Self::transient_http_error("get", format!("invalid JSON: {err}"))
                })?;

                if let Some(payload) = extract_valid_payload(&entry, track.duration_ms) {
                    Ok(payload)
                } else {
                    self.search_fallback_payload(track, &title, &artist)
                }
            }
            404 => self.search_fallback_payload(track, &title, &artist),
            status => Err(Self::transient_http_error(
                "get",
                format!("returned HTTP {status}"),
            )),
        }
    }
}

fn extract_valid_payload(entry: &LrclibEntry, track_duration_ms: u64) -> Option<LyricsPayload> {
    if let Some(duration_secs) = entry.duration {
        if !is_duration_within_tolerance(track_duration_ms, duration_secs) {
            return None;
        }
    }

    let payload = parse_lyrics_payload(
        entry.synced_lyrics.as_deref(),
        entry.plain_lyrics.as_deref(),
        LyricsSource::Lrclib,
    );
    if payload.kind == LyricsKind::None {
        None
    } else {
        Some(payload)
    }
}

fn extract_valid_lines(entry: &LrclibEntry, track_duration_ms: u64) -> Option<Vec<LyricsLine>> {
    if let Some(duration_secs) = entry.duration {
        if !is_duration_within_tolerance(track_duration_ms, duration_secs) {
            return None;
        }
    }

    let raw_lrc = entry.synced_lyrics.as_deref()?;
    let lines = parse_lrc(raw_lrc);
    if lines.is_empty() {
        None
    } else {
        Some(lines)
    }
}

pub(crate) fn percent_encode(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            let hex = format!("{byte:02X}");
            encoded.push_str(&hex);
        }
    }
    encoded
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

    fn sample_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-1".to_string(),
            },
            title: "Instant Crush (Official Video)".to_string(),
            artist: "Daft Punk - Topic".to_string(),
            album: Some("Random Access Memories".to_string()),
            duration_ms: 337_000,
            artwork_url: None,
            explicit: false,
        }
    }

    fn ok_json(body: &str) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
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

    #[test]
    fn api_get_hit_sends_user_agent_and_normalized_query() {
        let http = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            r#"{"syncedLyrics":"[00:10.00]Hello\n[00:15.00]World","duration":337.0}"#,
        )]));
        let provider = LrclibProvider::new(http.clone());
        assert_eq!(provider.provider_name(), "LRCLIB");
        let track = sample_track();

        let (lines, source) = provider.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Lrclib);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start_ms, 10_000);
        assert_eq!(lines[0].end_ms, Some(15_000));
        assert_eq!(lines[1].text, "World");

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].url,
            "https://lrclib.net/api/get?track_name=Instant%20Crush&artist_name=Daft%20Punk&duration=337&album_name=Random%20Access%20Memories"
        );
        assert!(reqs[0]
            .headers
            .contains(&("User-Agent".to_string(), LRCLIB_USER_AGENT.to_string())));
        assert_eq!(
            reqs[0].connect_timeout_ms,
            DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS
        );
        assert_eq!(reqs[0].read_timeout_ms, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS);
    }

    #[test]
    fn api_get_404_falls_back_to_search_with_duration_tolerance() {
        let http = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json(
                r#"[
                    {"syncedLyrics":"[00:01.00]Too short","duration":300.0},
                    {"syncedLyrics":null,"duration":337.0},
                    {"syncedLyrics":"[00:05.00]Matched line","duration":339.5}
                ]"#,
            ),
        ]));
        let provider = LrclibProvider::with_base_url(http.clone(), "https://mirror.example/");
        let mut track = sample_track();
        track.album = None;

        let (lines, source) = provider.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Lrclib);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Matched line");

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        assert!(!reqs[0].url.contains("album_name"));
        assert!(reqs[0].url.starts_with("https://mirror.example/api/get?"));
        assert_eq!(
            reqs[1].url,
            "https://mirror.example/api/search?track_name=Instant%20Crush&artist_name=Daft%20Punk"
        );
    }

    #[test]
    fn api_get_without_usable_lyrics_falls_back_to_search() {
        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(r#"{"syncedLyrics":"","duration":337.0}"#),
            ok_json(r#"[{"syncedLyrics":"[00:02.00]Fallback","duration":337.0}]"#),
        ]));
        let provider = LrclibProvider::new(http);
        let (lines, source) = provider.fetch_lyrics(&sample_track()).unwrap();
        assert_eq!(source, LyricsSource::Lrclib);
        assert_eq!(lines[0].text, "Fallback");
    }

    #[test]
    fn api_get_404_and_search_empty_or_404_returns_lyrics_unavailable() {
        let track = sample_track();

        let http_empty = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json("[]"),
        ]));
        let err = LrclibProvider::new(http_empty)
            .fetch_lyrics(&track)
            .unwrap_err();
        assert!(matches!(
            err,
            PlaybackError::LyricsUnavailable {
                recoverable: true,
                ..
            }
        ));

        let http_404 = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(404, vec![]),
        ]));
        let err = LrclibProvider::new(http_404)
            .fetch_lyrics(&track)
            .unwrap_err();
        assert!(matches!(
            err,
            PlaybackError::LyricsUnavailable {
                recoverable: true,
                ..
            }
        ));
    }

    #[test]
    fn http_429_returns_rate_limited_immediately_without_fallback_or_retry() {
        let http_with_header = Arc::new(MockHttpClient::with_responses(vec![status_response(
            429,
            vec![("retry-after", "45")],
        )]));
        let err = LrclibProvider::new(http_with_header.clone())
            .fetch_lyrics(&sample_track())
            .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(45_000),
                recoverable: true,
            }
        );
        assert_eq!(http_with_header.recorded_requests().len(), 1);

        let http_no_header = Arc::new(MockHttpClient::with_responses(vec![status_response(
            429,
            vec![],
        )]));
        let err = LrclibProvider::new(http_no_header.clone())
            .fetch_lyrics(&sample_track())
            .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: None,
                recoverable: true,
            }
        );
        assert_eq!(http_no_header.recorded_requests().len(), 1);

        let http_search_429 = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(429, vec![("Retry-After", "12")]),
        ]));
        let err = LrclibProvider::new(http_search_429)
            .fetch_lyrics(&sample_track())
            .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(12_000),
                recoverable: true,
            }
        );
    }

    #[test]
    fn handles_malformed_json_and_500_errors() {
        let track = sample_track();

        let http_bad_get = Arc::new(MockHttpClient::with_responses(vec![ok_json("{not json")]));
        let err = LrclibProvider::new(http_bad_get)
            .fetch_lyrics(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::LyricsUnavailable { .. }));

        let http_500_get = Arc::new(MockHttpClient::with_responses(vec![status_response(
            500,
            vec![],
        )]));
        let err = LrclibProvider::new(http_500_get)
            .fetch_lyrics(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::LyricsUnavailable { .. }));

        let http_bad_search = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json("not-an-array"),
        ]));
        let err = LrclibProvider::new(http_bad_search)
            .fetch_lyrics(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::LyricsUnavailable { .. }));

        let http_500_search = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(503, vec![]),
        ]));
        let err = LrclibProvider::new(http_500_search)
            .fetch_lyrics(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::LyricsUnavailable { .. }));
    }

    #[test]
    fn fetch_lyrics_payload_handles_enhanced_synced_plain_none_and_normalization() {
        let mut track = sample_track();
        track.title = "Instant Crush (feat. Julian Casablancas) - Official Video".to_string();
        track.artist = "Daft Punk ft. Someone - Topic".to_string();

        // /api/get returns Enhanced LRC
        let http_enhanced = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            r#"{"syncedLyrics":"[00:10.00]<00:10.00>Hello <00:10.50>world","plainLyrics":"Plain text","duration":337.0}"#,
        )]));
        let payload = LrclibProvider::new(http_enhanced.clone())
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.source, LyricsSource::Lrclib);
        assert_eq!(payload.lines[0].text, "Hello world");
        assert!(payload.lines[0].words.is_some());
        assert_eq!(
            http_enhanced.recorded_requests()[0].url,
            "https://lrclib.net/api/get?track_name=Instant%20Crush&artist_name=Daft%20Punk&duration=337&album_name=Random%20Access%20Memories"
        );

        // /api/get returns Plain only when syncedLyrics is null
        let http_plain = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            r#"{"syncedLyrics":null,"plainLyrics":"Line 1\n\nLine 2","duration":337.0}"#,
        )]));
        let payload = LrclibProvider::new(http_plain)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(payload.kind, LyricsKind::Plain);
        assert_eq!(payload.source, LyricsSource::Lrclib);
        assert_eq!(payload.lines.len(), 2);

        // /api/get 404 -> /api/search prioritizes synced over plain (respecting tolerance)
        let http_search_priority = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json(
                r#"[
                    {"syncedLyrics":"[00:01.00]Wrong duration","plainLyrics":null,"duration":250.0},
                    {"syncedLyrics":null,"plainLyrics":"Plain option","duration":337.0},
                    {"syncedLyrics":"[00:05.00]Synced option","plainLyrics":"Plain","duration":338.0}
                ]"#,
            ),
        ]));
        let payload = LrclibProvider::new(http_search_priority)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(payload.kind, LyricsKind::Synced);
        assert_eq!(payload.lines[0].text, "Synced option");

        // /api/get 200 empty -> /api/search returns Plain when only plain matches
        let http_search_plain = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(r#"{"syncedLyrics":null,"plainLyrics":null,"duration":337.0}"#),
            ok_json(r#"[{"syncedLyrics":null,"plainLyrics":"Only plain","duration":337.0}]"#),
        ]));
        let payload = LrclibProvider::new(http_search_plain)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(payload.kind, LyricsKind::Plain);
        assert_eq!(payload.lines[0].text, "Only plain");

        // /api/get 404 + /api/search 404 or empty -> LyricsKind::None
        for second in [status_response(404, vec![]), ok_json("[]")] {
            let http_none = Arc::new(MockHttpClient::with_responses(vec![
                status_response(404, vec![]),
                second,
            ]));
            let payload = LrclibProvider::new(http_none)
                .fetch_lyrics_payload(&track)
                .unwrap();
            assert_eq!(payload.kind, LyricsKind::None);
            assert_eq!(payload.source, LyricsSource::None);
            assert!(payload.lines.is_empty());
        }
    }

    #[test]
    fn fetch_lyrics_payload_propagates_rate_limit_network_and_5xx_errors() {
        let track = sample_track();

        let http_429 = Arc::new(MockHttpClient::with_responses(vec![status_response(
            429,
            vec![("Retry-After", "9")],
        )]));
        let err = LrclibProvider::new(http_429)
            .fetch_lyrics_payload(&track)
            .unwrap_err();
        assert!(matches!(
            err,
            PlaybackError::RateLimited {
                retry_after_ms: Some(9_000),
                ..
            }
        ));

        let http_500 = Arc::new(MockHttpClient::with_responses(vec![status_response(
            500,
            vec![],
        )]));
        let err = LrclibProvider::new(http_500)
            .fetch_lyrics_payload(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::NetworkUnavailable { .. }));

        let http_503_search = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(503, vec![]),
        ]));
        let err = LrclibProvider::new(http_503_search)
            .fetch_lyrics_payload(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::NetworkUnavailable { .. }));

        let http_transport_err = Arc::new(MockHttpClient::with_responses(vec![Err(
            PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            },
        )]));
        let err = LrclibProvider::new(http_transport_err)
            .fetch_lyrics_payload(&track)
            .unwrap_err();
        assert!(matches!(err, PlaybackError::NetworkUnavailable { .. }));

        let http_bad_get_json = Arc::new(MockHttpClient::with_responses(vec![ok_json("{bad")]));
        assert!(matches!(
            LrclibProvider::new(http_bad_get_json).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));

        let http_bad_search_json = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json("{bad"),
        ]));
        assert!(matches!(
            LrclibProvider::new(http_bad_search_json).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));

        // Out-of-tolerance duration on /api/get falls back to /api/search
        let http_wrong_dur = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(r#"{"syncedLyrics":"[00:01.00]Wrong","plainLyrics":null,"duration":100.0}"#),
            ok_json(
                r#"[{"syncedLyrics":"[00:02.00]Right","plainLyrics":"Plain","duration":337.0}]"#,
            ),
        ]));
        let res = LrclibProvider::new(http_wrong_dur)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(res.kind, LyricsKind::Synced);
        assert_eq!(res.lines[0].text, "Right");
    }
}
