use std::sync::Arc;

use serde::Deserialize;

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{lyrics_kind_rank, parse_lrc, parse_plain_lyrics, parse_yrc_lyrics};
use super::lrclib::percent_encode;
use super::normalize::{
    fallback_non_empty, normalize_artist_for_enhanced_search, normalize_artist_for_lyrics,
    normalize_title_for_enhanced_search, normalize_title_for_lyrics_with_artist,
    text_similarity_score,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Default base URL for the open NetEase Cloud Music lyrics API.
pub const NETEASE_BASE_URL: &str = "https://music.163.com";

/// Maximum allowed duration difference (ms) for NetEase search matches.
pub const NETEASE_DURATION_TOLERANCE_MS: u64 = 8_000;

const NETEASE_MAX_CANDIDATES_TO_INSPECT: usize = 3;

const NETEASE_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

#[derive(Deserialize)]
struct NetEaseSearchResponse {
    result: Option<NetEaseSearchResult>,
}

#[derive(Deserialize)]
struct NetEaseSearchResult {
    songs: Option<Vec<NetEaseSong>>,
}

#[derive(Deserialize)]
struct NetEaseSong {
    id: u64,
    name: Option<String>,
    duration: Option<u64>,
    dt: Option<u64>,
    artists: Option<Vec<NetEaseArtist>>,
    ar: Option<Vec<NetEaseArtist>>,
}

#[derive(Deserialize)]
struct NetEaseArtist {
    name: Option<String>,
}

#[derive(Deserialize)]
struct NetEaseLyricResponse {
    yrc: Option<NetEaseLyricBlock>,
    lrc: Option<NetEaseLyricBlock>,
}

#[derive(Deserialize)]
struct NetEaseLyricBlock {
    lyric: Option<String>,
}

/// Open NetEase Cloud Music lyrics provider supporting word-by-word YRC,
/// standard LRC, and plain lyrics fallback without requiring a private API key.
pub struct NetEaseLyricsProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl NetEaseLyricsProvider {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, NETEASE_BASE_URL)
    }

    pub fn with_base_url(http: Arc<dyn HttpClient>, base_url: impl Into<String>) -> Self {
        let trimmed = base_url.into().trim_end_matches('/').to_string();
        Self {
            http,
            base_url: trimmed,
        }
    }

    fn build_request(&self, url: String) -> HttpRequest {
        HttpRequest::get(url)
            .with_header("User-Agent", NETEASE_USER_AGENT)
            .with_header("Referer", format!("{}/", self.base_url))
            .with_timeouts(
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
            )
    }

    fn build_search_url(&self, artist: &str, title: &str) -> String {
        let query = match (artist.is_empty(), title.is_empty()) {
            (false, false) => format!("{}+{}", percent_encode(artist), percent_encode(title)),
            (true, false) => percent_encode(title),
            (false, true) => percent_encode(artist),
            (true, true) => String::new(),
        };
        format!("{}/api/search/get?s={query}&type=1&limit=10", self.base_url)
    }

    fn build_lyric_url(&self, song_id: u64) -> String {
        format!("{}/api/song/lyric?id={song_id}&lv=1&yv=1", self.base_url)
    }

    fn rate_limited_error(track: &Track, response: &HttpResponse) -> PlaybackError {
        PlaybackError::RateLimited {
            provider: track.id.provider.clone(),
            retry_after_ms: parse_retry_after_ms(response),
            recoverable: true,
        }
    }

    fn network_error(endpoint: &str, detail: impl Into<String>) -> PlaybackError {
        PlaybackError::NetworkUnavailable {
            detail: format!("netease {endpoint}: {}", detail.into()),
            recoverable: true,
        }
    }

    fn search_candidate_song_ids(
        &self,
        track: &Track,
        norm_title: &str,
        norm_artist: &str,
    ) -> Result<Vec<u64>, PlaybackError> {
        let url = self.build_search_url(norm_artist, norm_title);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            404 => Ok(Vec::new()),
            200 => {
                let parsed: NetEaseSearchResponse =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::network_error("/api/search/get", format!("invalid JSON: {err}"))
                    })?;
                let songs = parsed.result.and_then(|res| res.songs).unwrap_or_default();
                Ok(rank_candidate_song_ids(
                    &songs,
                    norm_title,
                    norm_artist,
                    track.duration_ms,
                    NETEASE_MAX_CANDIDATES_TO_INSPECT,
                ))
            }
            status => Err(Self::network_error(
                "/api/search/get",
                format!("returned HTTP {status}"),
            )),
        }
    }

    fn fetch_song_lyric_payload(
        &self,
        track: &Track,
        song_id: u64,
    ) -> Result<LyricsPayload, PlaybackError> {
        let url = self.build_lyric_url(song_id);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            404 => Ok(empty_lyrics_payload()),
            200 => {
                let parsed: NetEaseLyricResponse =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::network_error("/api/song/lyric", format!("invalid JSON: {err}"))
                    })?;
                Ok(extract_netease_lyrics_payload(&parsed))
            }
            status => Err(Self::network_error(
                "/api/song/lyric",
                format!("returned HTTP {status}"),
            )),
        }
    }
}

impl LyricsProvider for NetEaseLyricsProvider {
    fn provider_name(&self) -> &'static str {
        "NetEase"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching lyrics on NetEase".to_string(),
                recoverable: true,
            });
        }
        Ok((payload.lines, payload.source))
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let norm_artist = fallback_non_empty(
            &normalize_artist_for_enhanced_search(&track.artist),
            &track.artist,
        );
        let stripped_title = normalize_title_for_lyrics_with_artist(&track.title, &norm_artist);
        let norm_title = fallback_non_empty(
            &normalize_title_for_enhanced_search(&stripped_title),
            &stripped_title,
        );
        if norm_title.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let candidate_ids = self.search_candidate_song_ids(track, &norm_title, &norm_artist)?;
        if candidate_ids.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let mut best_payload: Option<LyricsPayload> = None;
        let mut last_error: Option<PlaybackError> = None;

        for song_id in candidate_ids {
            match self.fetch_song_lyric_payload(track, song_id) {
                Ok(payload) if payload.kind == LyricsKind::Enhanced => return Ok(payload),
                Ok(payload) if payload.kind != LyricsKind::None => {
                    let rank = lyrics_kind_rank(payload.kind);
                    let best_rank = best_payload
                        .as_ref()
                        .map_or(0, |existing| lyrics_kind_rank(existing.kind));
                    if rank > best_rank {
                        best_payload = Some(payload);
                    }
                }
                Ok(_) => {}
                Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
                Err(err) => last_error = Some(err),
            }
        }

        if let Some(payload) = best_payload {
            return Ok(payload);
        }
        if let Some(err) = last_error {
            return Err(err);
        }
        Ok(empty_lyrics_payload())
    }
}

fn empty_lyrics_payload() -> LyricsPayload {
    LyricsPayload {
        kind: LyricsKind::None,
        source: LyricsSource::None,
        lines: Vec::new(),
    }
}

fn extract_netease_lyrics_payload(parsed: &NetEaseLyricResponse) -> LyricsPayload {
    if let Some(yrc_raw) = parsed.yrc.as_ref().and_then(|b| b.lyric.as_deref()) {
        let lines = parse_yrc_lyrics(yrc_raw);
        if !lines.is_empty() {
            let kind = if lines
                .iter()
                .any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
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
    }

    if let Some(lrc_raw) = parsed.lrc.as_ref().and_then(|b| b.lyric.as_deref()) {
        let synced_lines = parse_lrc(lrc_raw);
        if !synced_lines.is_empty() {
            let kind = if synced_lines
                .iter()
                .any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
            {
                LyricsKind::Enhanced
            } else {
                LyricsKind::Synced
            };
            return LyricsPayload {
                kind,
                source: LyricsSource::Embedded,
                lines: synced_lines,
            };
        }

        let plain_lines = parse_plain_lyrics_filtering_tags(lrc_raw);
        if !plain_lines.is_empty() {
            return LyricsPayload {
                kind: LyricsKind::Plain,
                source: LyricsSource::Embedded,
                lines: plain_lines,
            };
        }
    }

    empty_lyrics_payload()
}

pub(super) fn parse_plain_lyrics_filtering_tags(raw: &str) -> Vec<LyricsLine> {
    let filtered: String = raw
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !(line.starts_with('[') && line.ends_with(']'))
                && !(line.starts_with('{') && line.ends_with('}'))
        })
        .collect::<Vec<_>>()
        .join("\n");
    parse_plain_lyrics(&filtered)
}

fn rank_candidate_song_ids(
    songs: &[NetEaseSong],
    target_title: &str,
    target_artist: &str,
    target_duration_ms: u64,
    limit: usize,
) -> Vec<u64> {
    let target_title_lower = target_title.to_lowercase();
    let target_artist_lower = target_artist.to_lowercase();

    let mut scored: Vec<(u64, i64, usize)> = Vec::new();

    for (idx, song) in songs.iter().enumerate() {
        let song_duration_ms = song.duration.or(song.dt).unwrap_or(0);
        if target_duration_ms > 0
            && song_duration_ms > 0
            && target_duration_ms.abs_diff(song_duration_ms) > NETEASE_DURATION_TOLERANCE_MS
        {
            continue;
        }

        let cand_title = song
            .name
            .as_deref()
            .map(normalize_title_for_enhanced_search)
            .unwrap_or_default()
            .to_lowercase();
        let title_score = text_similarity_score(&target_title_lower, &cand_title);
        if title_score <= 0 {
            continue;
        }

        let artist_names = song
            .artists
            .as_deref()
            .or(song.ar.as_deref())
            .unwrap_or(&[]);
        let artist_score = if target_artist_lower.is_empty() {
            0
        } else {
            artist_names
                .iter()
                .filter_map(|a| a.name.as_deref())
                .map(|name| {
                    let norm_full = normalize_artist_for_lyrics(name).to_lowercase();
                    let norm_primary = normalize_artist_for_enhanced_search(name).to_lowercase();
                    text_similarity_score(&target_artist_lower, &norm_full)
                        .max(text_similarity_score(&target_artist_lower, &norm_primary))
                })
                .max()
                .unwrap_or(0)
        };

        let duration_bonus = if target_duration_ms > 0 && song_duration_ms > 0 {
            let diff = target_duration_ms.abs_diff(song_duration_ms);
            i64::try_from((NETEASE_DURATION_TOLERANCE_MS - diff) / 1_000).unwrap_or(0)
        } else {
            0
        };

        let total_score = title_score * 2 + artist_score + duration_bonus;
        scored.push((song.id, total_score, idx));
    }

    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    scored.truncate(limit);
    scored.into_iter().map(|(id, _, _)| id).collect()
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

    fn sample_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-1".to_string(),
            },
            title: "Instant Crush (Official Video)".to_string(),
            artist: "Daft Punk - Topic".to_string(),
            album: Some("Random Access Memories".to_string()),
            duration_ms: 337_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn prioritizes_yrc_enhanced_lyrics_and_applies_short_timeouts() {
        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{
                    "result": {
                        "songs": [
                            {
                                "id": 111,
                                "name": "Instant Crush",
                                "duration": 300000,
                                "artists": [{"name": "Daft Punk"}]
                            },
                            {
                                "id": 222,
                                "name": "Instant Crush",
                                "duration": 339000,
                                "artists": [{"name": "Daft Punk"}]
                            }
                        ]
                    }
                }"#,
            ),
            ok_json(
                r#"{
                    "yrc": {"lyric": "[10000,2000](10000,500,0)Hello (10500,500,0)world"},
                    "lrc": {"lyric": "[00:10.00]Synced fallback"}
                }"#,
            ),
        ]));

        let provider = NetEaseLyricsProvider::new(http.clone());
        assert_eq!(provider.provider_name(), "NetEase");
        let payload = provider.fetch_lyrics_payload(&sample_track()).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines.len(), 1);
        assert_eq!(payload.lines[0].text, "Hello world");
        assert_eq!(payload.lines[0].words.as_ref().map(Vec::len), Some(2));

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[0].url,
            "https://music.163.com/api/search/get?s=Daft%20Punk+Instant%20Crush&type=1&limit=10"
        );
        assert_eq!(reqs[0].connect_timeout_ms, 4_000);
        assert_eq!(reqs[0].read_timeout_ms, 4_000);
        assert_eq!(
            reqs[1].url,
            "https://music.163.com/api/song/lyric?id=222&lv=1&yv=1"
        );
        assert_eq!(reqs[1].connect_timeout_ms, 4_000);
        assert_eq!(reqs[1].read_timeout_ms, 4_000);
    }

    #[test]
    fn falls_back_to_lrc_synced_then_plain_then_none() {
        let track = sample_track();

        // Synced LRC when YRC absent
        let http_synced = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"result":{"songs":[{"id":10,"name":"Instant Crush","dt":337000,"ar":[{"name":"Daft Punk"}]}]}}"#,
            ),
            ok_json(r#"{"lrc":{"lyric":"[00:05.00]Line one\n[00:10.00]Line two"}}"#),
        ]));
        let synced = NetEaseLyricsProvider::with_base_url(http_synced, "https://netease.test/")
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(synced.kind, LyricsKind::Synced);
        assert_eq!(synced.lines.len(), 2);
        assert!(synced.lines[0].words.is_none());

        // Plain fallback when LRC has no timestamps
        let http_plain = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"result":{"songs":[{"id":11,"name":"Instant Crush","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            ok_json(
                r#"{"lrc":{"lyric":"[ti:Instant Crush]\nPlain first line\nPlain second line"}}"#,
            ),
        ]));
        let plain = NetEaseLyricsProvider::new(http_plain)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(plain.kind, LyricsKind::Plain);
        assert_eq!(plain.lines.len(), 2);
        assert_eq!(plain.lines[0].text, "Plain first line");

        // None when no song matches duration tolerance or no lyric content
        let http_no_match = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            r#"{"result":{"songs":[{"id":12,"name":"Instant Crush","duration":250000,"artists":[{"name":"Daft Punk"}]}]}}"#,
        )]));
        let none_payload = NetEaseLyricsProvider::new(http_no_match)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(none_payload.kind, LyricsKind::None);
        assert_eq!(none_payload.source, LyricsSource::None);
        assert!(none_payload.lines.is_empty());

        // fetch_lyrics maps None to LyricsUnavailable
        let http_empty_lyric = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"result":{"songs":[{"id":13,"name":"Instant Crush","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            ok_json(r#"{"yrc":{"lyric":""},"lrc":{"lyric":""}}"#),
        ]));
        assert!(matches!(
            NetEaseLyricsProvider::new(http_empty_lyric).fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));
    }

    #[test]
    fn maps_429_to_rate_limited_and_5xx_or_network_to_network_unavailable() {
        let track = sample_track();

        let http_429_search = Arc::new(MockHttpClient::with_responses(vec![status_response(
            429,
            vec![("Retry-After", "15")],
        )]));
        assert_eq!(
            NetEaseLyricsProvider::new(http_429_search)
                .fetch_lyrics_payload(&track)
                .unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(15_000),
                recoverable: true,
            }
        );

        let http_429_lyric = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"result":{"songs":[{"id":20,"name":"Instant Crush","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            status_response(429, vec![("Retry-After", "7")]),
        ]));
        assert_eq!(
            NetEaseLyricsProvider::new(http_429_lyric)
                .fetch_lyrics_payload(&track)
                .unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(7_000),
                recoverable: true,
            }
        );

        let http_500 = Arc::new(MockHttpClient::with_responses(vec![status_response(
            502,
            vec![],
        )]));
        assert!(matches!(
            NetEaseLyricsProvider::new(http_500).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable {
                recoverable: true,
                ..
            })
        ));

        let http_500_lyric = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"result":{"songs":[{"id":21,"name":"Instant Crush","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            status_response(503, vec![]),
        ]));
        assert!(matches!(
            NetEaseLyricsProvider::new(http_500_lyric).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable {
                recoverable: true,
                ..
            })
        ));

        let http_net_err = Arc::new(MockHttpClient::with_responses(vec![Err(
            PlaybackError::NetworkUnavailable {
                detail: "timeout".to_string(),
                recoverable: true,
            },
        )]));
        assert!(matches!(
            NetEaseLyricsProvider::new(http_net_err).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));

        // 404 on search / lyric -> LyricsKind::None; invalid JSON -> NetworkUnavailable; fetch_lyrics hit
        let http_404 = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json(
                r#"{"result":{"songs":[{"id":30,"name":"Instant Crush Remix","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            status_response(404, vec![]),
            ok_json("{bad"),
            ok_json(
                r#"{"result":{"songs":[{"id":31,"name":"Instant Crush","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            ok_json("{bad"),
            ok_json(
                r#"{"result":{"songs":[{"id":32,"name":"Instant Crush","duration":337000,"artists":[{"name":"Daft Punk"}]}]}}"#,
            ),
            ok_json(r#"{"lrc":{"lyric":"[00:05.00]<00:05.00>Word <00:05.50>two"}}"#),
        ]));
        let provider = NetEaseLyricsProvider::new(http_404);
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
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert!(matches!(
            provider.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        let (lines, source) = provider.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Embedded);
        assert_eq!(lines[0].text, "Word two");
        assert!(lines[0].words.is_some());

        // Empty title skips network
        let empty_track = Track {
            title: "   ".to_string(),
            artist: "   ".to_string(),
            ..track
        };
        let http_empty = Arc::new(MockHttpClient::with_responses(Vec::new()));
        assert_eq!(
            NetEaseLyricsProvider::new(http_empty.clone())
                .fetch_lyrics_payload(&empty_track)
                .unwrap()
                .kind,
            LyricsKind::None
        );
        assert!(http_empty.recorded_requests().is_empty());
    }

    #[test]
    fn inspects_top_three_candidates_for_yrc_enhanced_and_cleans_remix_and_multi_artist() {
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-remix".to_string(),
            },
            title: "Instant Crush (Radio Edit) [Club Remix]".to_string(),
            artist: "Daft Punk, Julian Casablancas - Topic".to_string(),
            album: None,
            duration_ms: 337_000,
            artwork_url: None,
            explicit: false,
        };

        // Top 1 (337s) has only Synced LRC; Top 2 (338s) has YRC Enhanced; Top 3 (339s) is not called!
        // Candidate 4 (346s) is outside NETEASE_DURATION_TOLERANCE_MS (8_000 ms).
        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{
                    "result": {
                        "songs": [
                            {"id": 100, "name": "Instant Crush", "duration": 337000, "artists": [{"name": "Daft Punk"}]},
                            {"id": 200, "name": "Instant Crush", "duration": 338000, "artists": [{"name": "Daft Punk"}]},
                            {"id": 300, "name": "Instant Crush", "duration": 339000, "artists": [{"name": "Daft Punk"}]},
                            {"id": 400, "name": "Instant Crush", "duration": 346000, "artists": [{"name": "Daft Punk"}]}
                        ]
                    }
                }"#,
            ),
            ok_json(r#"{"lrc":{"lyric":"[00:05.00]Synced first"}}"#),
            ok_json(r#"{"yrc":{"lyric":"[5000,1000](5000,400,0)Word (5500,400,0)two"}}"#),
        ]));

        let provider = NetEaseLyricsProvider::new(http.clone());
        let payload = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.lines[0].text, "Word two");

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].url,
            "https://music.163.com/api/search/get?s=Daft%20Punk+Instant%20Crush&type=1&limit=10"
        );
        assert!(reqs[1].url.contains("id=100"));
        assert!(reqs[2].url.contains("id=200"));

        // When top 3 only have Plain and Synced (no Enhanced), keeps best (Synced > Plain)
        let http_best_synced = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{
                    "result": {
                        "songs": [
                            {"id": 101, "name": "Instant Crush", "duration": 337000, "artists": [{"name": "Daft Punk"}]},
                            {"id": 102, "name": "Instant Crush", "duration": 338000, "artists": [{"name": "Daft Punk"}]},
                            {"id": 103, "name": "Instant Crush", "duration": 339000, "artists": [{"name": "Daft Punk"}]},
                            {"id": 104, "name": "Instant Crush", "duration": 340000, "artists": [{"name": "Daft Punk"}]}
                        ]
                    }
                }"#,
            ),
            ok_json(r#"{"lrc":{"lyric":"Plain only line"}}"#),
            ok_json(r#"{"lrc":{"lyric":"[00:02.00]Synced winner"}}"#),
            ok_json(r#"{"lrc":{"lyric":"Another plain"}}"#),
        ]));
        let synced_payload = NetEaseLyricsProvider::new(http_best_synced.clone())
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(synced_payload.kind, LyricsKind::Synced);
        assert_eq!(synced_payload.lines[0].text, "Synced winner");
        // Only 3 candidates inspected (+1 search = 4 requests, 104 not fetched)
        assert_eq!(http_best_synced.recorded_requests().len(), 4);
    }
}
