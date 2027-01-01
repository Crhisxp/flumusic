use std::sync::Arc;

use serde::{Deserialize, Deserializer};

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{parse_ttml_lyrics, timestamps_fit_duration};
use super::lrclib::{percent_encode, LRCLIB_USER_AGENT};
use super::normalize::{
    fallback_non_empty, is_version_compatible, normalize_artist_for_enhanced_search,
    normalize_artist_for_lyrics, normalize_title_for_enhanced_search, normalize_title_for_lyrics,
    normalize_title_for_lyrics_with_artist, text_similarity_score,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Default base URL for the lrc.red TTML lyrics catalog.
pub const LRC_RED_BASE_URL: &str = "https://lrc.red";

/// Maximum allowed duration difference (ms) for lrc.red search candidates
/// (accommodates MV vs ATV intro/outro differences while still preferring <= 3s).
pub const LRC_RED_DURATION_TOLERANCE_MS: u64 = 12_000;

/// Preferred strict duration difference (ms) for lrc.red candidate ranking.
pub const LRC_RED_STRICT_DURATION_MS: u64 = 3_000;

#[derive(Deserialize)]
struct LrcRedSearchResponse {
    #[serde(default)]
    hits: Vec<LrcRedHit>,
}

#[derive(Deserialize)]
struct LrcRedHit {
    isrc: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    #[allow(dead_code)]
    album: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_duration_ms")]
    duration: Option<u64>,
}

fn deserialize_opt_duration_ms<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let num = match value {
        Some(serde_json::Value::Number(n)) => n.as_f64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    Ok(num.and_then(|raw| {
        if !raw.is_finite() || raw <= 0.0 {
            return None;
        }
        let ms = if raw > 10_000.0 { raw } else { raw * 1_000.0 };
        if ms >= u64::MAX as f64 {
            None
        } else {
            Some(ms.round() as u64)
        }
    }))
}

/// Western TTML lyrics provider backed by `lrc.red` (`/search.json` -> `/s/{ISRC}.ttml`).
pub struct LrcRedProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl LrcRedProvider {
    /// Creates an [`LrcRedProvider`] targeting [`LRC_RED_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, LRC_RED_BASE_URL)
    }

    /// Creates an [`LrcRedProvider`] targeting a custom `base_url`.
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

    fn build_search_url(&self, artist: &str, title: &str) -> String {
        let query = if artist.is_empty() {
            title.to_string()
        } else {
            format!("{artist} {title}")
        };
        format!("{}/search.json?q={}", self.base_url, percent_encode(&query))
    }

    fn build_ttml_url(&self, isrc: &str) -> String {
        format!("{}/s/{isrc}.ttml", self.base_url)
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
            detail: format!("lrc.red {endpoint}: {}", detail.into()),
            recoverable: true,
        }
    }

    fn search_best_isrc(
        &self,
        track: &Track,
        norm_title: &str,
        norm_artist: &str,
    ) -> Result<Option<String>, PlaybackError> {
        let url = self.build_search_url(norm_artist, norm_title);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            204 | 404 => Ok(None),
            200 => {
                let parsed: LrcRedSearchResponse =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::network_error("/search.json", format!("invalid JSON: {err}"))
                    })?;
                Ok(select_best_isrc(
                    &parsed.hits,
                    &track.title,
                    norm_title,
                    norm_artist,
                    track.duration_ms,
                ))
            }
            status if status >= 500 => Err(Self::network_error(
                "/search.json",
                format!("returned HTTP {status}"),
            )),
            _ => Ok(None),
        }
    }

    fn fetch_ttml_by_isrc(
        &self,
        track: &Track,
        isrc: &str,
    ) -> Result<LyricsPayload, PlaybackError> {
        let url = self.build_ttml_url(isrc);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            204 | 404 => Ok(empty_lyrics_payload()),
            200 => {
                let trimmed = response.body.trim();
                if trimmed.is_empty() {
                    return Ok(empty_lyrics_payload());
                }
                let lines = parse_ttml_lyrics(trimmed);
                if lines.is_empty() || !timestamps_fit_duration(&lines, track.duration_ms) {
                    return Ok(empty_lyrics_payload());
                }
                let kind = if lines
                    .iter()
                    .any(|line| line.words.as_ref().is_some_and(|w| !w.is_empty()))
                {
                    LyricsKind::Enhanced
                } else {
                    LyricsKind::Synced
                };
                Ok(LyricsPayload {
                    kind,
                    source: LyricsSource::Embedded,
                    lines,
                })
            }
            status if status >= 500 => Err(Self::network_error(
                "/s/{isrc}.ttml",
                format!("returned HTTP {status}"),
            )),
            _ => Ok(empty_lyrics_payload()),
        }
    }
}

impl LyricsProvider for LrcRedProvider {
    fn provider_name(&self) -> &'static str {
        "LrcRed"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching lyrics on lrc.red".to_string(),
                recoverable: true,
            });
        }
        Ok((payload.lines, payload.source))
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let norm_artist =
            fallback_non_empty(&normalize_artist_for_lyrics(&track.artist), &track.artist);
        let norm_title = fallback_non_empty(
            &normalize_title_for_lyrics_with_artist(&track.title, &norm_artist),
            &track.title,
        );
        if norm_title.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let mut best_isrc = self.search_best_isrc(track, &norm_title, &norm_artist)?;
        if best_isrc.is_none() {
            let primary_artist = fallback_non_empty(
                &normalize_artist_for_enhanced_search(&track.artist),
                &norm_artist,
            );
            let enhanced_title = fallback_non_empty(
                &normalize_title_for_enhanced_search(&norm_title),
                &norm_title,
            );
            if primary_artist != norm_artist || enhanced_title != norm_title {
                best_isrc = self.search_best_isrc(track, &enhanced_title, &primary_artist)?;
            }
        }

        let Some(isrc) = best_isrc else {
            return Ok(empty_lyrics_payload());
        };

        self.fetch_ttml_by_isrc(track, &isrc)
    }
}

fn empty_lyrics_payload() -> LyricsPayload {
    LyricsPayload {
        kind: LyricsKind::None,
        source: LyricsSource::None,
        lines: Vec::new(),
    }
}

/// Validates and normalizes an ISRC (`12` ASCII chars: `2` letters, `3` alphanumeric, `7` digits).
pub(crate) fn normalize_valid_isrc(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 12 {
        return None;
    }
    let prefix = bytes.get(..2)?;
    let registrant = bytes.get(2..5)?;
    let designation = bytes.get(5..12)?;
    if !prefix.iter().all(u8::is_ascii_alphabetic)
        || !registrant.iter().all(u8::is_ascii_alphanumeric)
        || !designation.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    Some(trimmed.to_ascii_uppercase())
}

fn select_best_isrc(
    hits: &[LrcRedHit],
    raw_requested_title: &str,
    norm_title: &str,
    norm_artist: &str,
    track_duration_ms: u64,
) -> Option<String> {
    let target_title_lower = norm_title.to_lowercase();
    let target_artist_lower = norm_artist.to_lowercase();
    let target_primary_artist_lower =
        normalize_artist_for_enhanced_search(norm_artist).to_lowercase();

    let mut best: Option<(String, i64, usize)> = None;

    for (idx, hit) in hits.iter().enumerate() {
        let Some(isrc) = hit.isrc.as_deref().and_then(normalize_valid_isrc) else {
            continue;
        };

        let raw_cand_title = hit.title.as_deref().map(str::trim).unwrap_or("");
        if raw_cand_title.is_empty() {
            continue;
        }

        if !is_version_compatible(raw_requested_title, raw_cand_title) {
            continue;
        }

        let cand_duration_ms = hit.duration.unwrap_or(0);
        if track_duration_ms > 0
            && cand_duration_ms > 0
            && track_duration_ms.abs_diff(cand_duration_ms) > LRC_RED_DURATION_TOLERANCE_MS
        {
            continue;
        }

        let norm_cand_title =
            fallback_non_empty(&normalize_title_for_lyrics(raw_cand_title), raw_cand_title)
                .to_lowercase();
        let title_score = text_similarity_score(&target_title_lower, &norm_cand_title);
        if title_score <= 0 {
            continue;
        }

        let artist_score = if target_artist_lower.is_empty() {
            0
        } else if let Some(cand_artist) = hit
            .artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let norm_full = normalize_artist_for_lyrics(cand_artist).to_lowercase();
            let norm_primary = normalize_artist_for_enhanced_search(cand_artist).to_lowercase();
            let score = text_similarity_score(&target_artist_lower, &norm_full)
                .max(text_similarity_score(&target_artist_lower, &norm_primary))
                .max(text_similarity_score(
                    &target_primary_artist_lower,
                    &norm_primary,
                ));
            if score <= 0 {
                continue;
            }
            score
        } else {
            0
        };

        let duration_bonus = if track_duration_ms > 0 && cand_duration_ms > 0 {
            let diff = track_duration_ms.abs_diff(cand_duration_ms);
            let strict_bonus = if diff <= LRC_RED_STRICT_DURATION_MS {
                25
            } else {
                0
            };
            let proximity =
                i64::try_from((LRC_RED_DURATION_TOLERANCE_MS - diff) / 500).unwrap_or(0);
            strict_bonus + proximity
        } else {
            0
        };

        let total_score = title_score * 2 + artist_score + duration_bonus;
        let replace = match &best {
            None => true,
            Some((_, best_score, best_idx)) => {
                total_score > *best_score || (total_score == *best_score && idx < *best_idx)
            }
        };
        if replace {
            best = Some((isrc, total_score, idx));
        }
    }

    best.map(|(isrc, _, _)| isrc)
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
                external_id: "yt-lr-1".to_string(),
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
    fn validates_isrc_format_and_normalizes_uppercase() {
        assert_eq!(
            normalize_valid_isrc(" usrc17607839 "),
            Some("USRC17607839".to_string())
        );
        assert_eq!(
            normalize_valid_isrc("GBAYE0601498"),
            Some("GBAYE0601498".to_string())
        );
        assert_eq!(normalize_valid_isrc("SHORT"), None);
        assert_eq!(normalize_valid_isrc("12RC17607839"), None);
        assert_eq!(normalize_valid_isrc("US-C17607839"), None);
        assert_eq!(normalize_valid_isrc("USRC1760783A"), None);
    }

    #[test]
    fn searches_selects_strict_duration_candidate_and_fetches_ttml() {
        let search_json = r#"{
            "hits": [
                {"isrc": "USRC10000001", "title": "Instant Crush", "artist": "Daft Punk", "album": "RAM", "duration": 332.5},
                {"isrc": "usrc10000002", "title": "Instant Crush", "artist": "Daft Punk", "album": "RAM", "duration": 338},
                {"isrc": "USRC10000003", "title": "Instant Crush", "artist": "Daft Punk", "album": "RAM", "duration": 350000}
            ]
        }"#;
        let ttml = r#"<tt><body><p begin="10s" end="12s"><span begin="10s" end="11s">Hello</span> <span begin="11s" end="12s">world</span></p></body></tt>"#;

        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(search_json),
            ok_response(ttml),
        ]));
        let provider = LrcRedProvider::new(http.clone());
        assert_eq!(provider.provider_name(), "LrcRed");

        let payload = provider.fetch_lyrics_payload(&sample_track()).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines[0].text, "Hello world");

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[0].url,
            "https://lrc.red/search.json?q=Daft%20Punk%20Instant%20Crush"
        );
        assert_eq!(reqs[1].url, "https://lrc.red/s/USRC10000002.ttml");
        assert_eq!(
            reqs[0].connect_timeout_ms,
            DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS
        );
        assert_eq!(reqs[1].read_timeout_ms, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS);
    }

    #[test]
    fn rejects_version_mismatches_and_accepts_matching_live_track() {
        let studio_track = Track {
            title: "Hotel California".to_string(),
            artist: "Eagles".to_string(),
            duration_ms: 390_000,
            ..sample_track()
        };

        // Candidate with live/remix/acoustic/instrumental/sped up/a cappella rejected for studio track
        let mismatch_search = r#"{
            "hits": [
                {"isrc": "USRC10000001", "title": "Hotel California (Live)", "artist": "Eagles", "duration": 390},
                {"isrc": "USRC10000002", "title": "Hotel California - Remix", "artist": "Eagles", "duration": 390},
                {"isrc": "USRC10000003", "title": "Hotel California (Acoustic)", "artist": "Eagles", "duration": 390},
                {"isrc": "USRC10000004", "title": "Hotel California (Instrumental)", "artist": "Eagles", "duration": 390},
                {"isrc": "USRC10000005", "title": "Hotel California [Sped Up]", "artist": "Eagles", "duration": 390},
                {"isrc": "USRC10000006", "title": "Hotel California (A Cappella)", "artist": "Eagles", "duration": 390}
            ]
        }"#;
        let http_mismatch = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            mismatch_search,
        )]));
        let res = LrcRedProvider::new(http_mismatch.clone())
            .fetch_lyrics_payload(&studio_track)
            .unwrap();
        assert_eq!(res.kind, LyricsKind::None);
        assert_eq!(http_mismatch.recorded_requests().len(), 1);

        // Live track rejects studio version, accepts matching live version
        let live_track = Track {
            title: "Hotel California (Live)".to_string(),
            artist: "Eagles".to_string(),
            duration_ms: 420_000,
            ..sample_track()
        };
        let live_search = r#"{
            "hits": [
                {"isrc": "USRC10000010", "title": "Hotel California", "artist": "Eagles", "duration": 420000},
                {"isrc": "USRC10000011", "title": "Hotel California (Live at Hell Freezes Over)", "artist": "Eagles", "duration": 421000}
            ]
        }"#;
        let live_ttml =
            r#"<tt><body><p begin="2s" end="5s">Welcome to the live show</p></body></tt>"#;
        let http_live = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(live_search),
            ok_response(live_ttml),
        ]));
        let live_payload = LrcRedProvider::with_base_url(http_live.clone(), "https://lrc.test/")
            .fetch_lyrics_payload(&live_track)
            .unwrap();
        assert_eq!(live_payload.kind, LyricsKind::Synced);
        assert_eq!(live_payload.lines[0].text, "Welcome to the live show");
        assert_eq!(
            http_live.recorded_requests()[1].url,
            "https://lrc.test/s/USRC10000011.ttml"
        );
    }

    #[test]
    fn rejects_invalid_isrc_duration_bounds_timestamps_fit_and_maps_http_statuses() {
        let track = sample_track();

        // Invalid ISRC and >12s duration delta rejected
        let bad_hits = r#"{
            "hits": [
                {"isrc": "BAD_ISRC", "title": "Instant Crush", "artist": "Daft Punk", "duration": 337},
                {"isrc": "USRC10000099", "title": "Instant Crush", "artist": "Daft Punk", "duration": 355},
                {"isrc": "USRC10000098", "title": "Instant Crush", "artist": "Other Band", "duration": 337}
            ]
        }"#;
        let http_bad_hits = Arc::new(MockHttpClient::with_responses(vec![ok_response(bad_hits)]));
        assert_eq!(
            LrcRedProvider::new(http_bad_hits)
                .fetch_lyrics_payload(&track)
                .unwrap()
                .kind,
            LyricsKind::None
        );

        // MV vs ATV 9s duration delta (within 12s tolerance) + primary artist collab retry
        let mv_search = r#"{"hits":[{"isrc":"NLM5S2400123","title":"Smile","artist":"Martin Garrix","duration":196}]}"#;
        let mv_ttml = r#"<tt><body><p begin="4s" end="6s"><span begin="4s" end="6s">Smile</span></p></body></tt>"#;
        let http_mv = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(r#"{"hits":[]}"#),
            ok_response(mv_search),
            ok_response(mv_ttml),
        ]));
        let mv_track = Track {
            title: "Smile (con Carolina Liar)".to_string(),
            artist: "Martin Garrix & Carolina Liar".to_string(),
            duration_ms: 205_000, // 9s longer MV intro/outro
            ..track.clone()
        };
        let mv_res = LrcRedProvider::new(http_mv.clone())
            .fetch_lyrics_payload(&mv_track)
            .unwrap();
        assert_eq!(mv_res.kind, LyricsKind::Enhanced);
        assert_eq!(
            http_mv.recorded_requests()[1].url,
            "https://lrc.red/search.json?q=Martin%20Garrix%20Smile"
        );

        // TTML failing timestamps_fit_duration is rejected cleanly
        let valid_search = r#"{"hits":[{"isrc":"USRC10000020","title":"Instant Crush","artist":"Daft Punk","duration":337}]}"#;
        let bad_ttml = r#"<tt><body><p begin="400s" end="410s"><span begin="400s" end="410s">Too late</span></p></body></tt>"#;
        let http_bad_ts = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(valid_search),
            ok_response(bad_ttml),
        ]));
        assert_eq!(
            LrcRedProvider::new(http_bad_ts)
                .fetch_lyrics_payload(&track)
                .unwrap()
                .kind,
            LyricsKind::None
        );

        // 404 / 204 on search or TTML -> LyricsKind::None
        let http_404 = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(204, vec![]),
            ok_response(valid_search),
            status_response(404, vec![]),
            ok_response(valid_search),
            status_response(204, vec![]),
        ]));
        let p_404 = LrcRedProvider::new(http_404);
        for _ in 0..4 {
            assert_eq!(
                p_404.fetch_lyrics_payload(&track).unwrap().kind,
                LyricsKind::None
            );
        }

        // 429 -> RateLimited (search & TTML)
        let http_429 = Arc::new(MockHttpClient::with_responses(vec![
            status_response(429, vec![("Retry-After", "20")]),
            ok_response(valid_search),
            status_response(429, vec![("Retry-After", "11")]),
        ]));
        let p_429 = LrcRedProvider::new(http_429);
        assert_eq!(
            p_429.fetch_lyrics_payload(&track).unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(20_000),
                recoverable: true,
            }
        );
        assert_eq!(
            p_429.fetch_lyrics_payload(&track).unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(11_000),
                recoverable: true,
            }
        );

        // 5xx & invalid JSON & transport error -> NetworkUnavailable
        let http_err = Arc::new(MockHttpClient::with_responses(vec![
            status_response(500, vec![]),
            ok_response("{bad"),
            ok_response(valid_search),
            status_response(503, vec![]),
            Err(PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            }),
        ]));
        let p_err = LrcRedProvider::new(http_err);
        for _ in 0..4 {
            assert!(matches!(
                p_err.fetch_lyrics_payload(&track),
                Err(PlaybackError::NetworkUnavailable { .. })
            ));
        }

        // fetch_lyrics bridge
        let http_bridge = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(valid_search),
            ok_response(r#"<tt><body><p begin="1s" end="2s">Synced line</p></body></tt>"#),
            status_response(404, vec![]),
        ]));
        let p_bridge = LrcRedProvider::new(http_bridge);
        let (lines, source) = p_bridge.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Embedded);
        assert_eq!(lines[0].text, "Synced line");
        assert!(matches!(
            p_bridge.fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));
    }
}
