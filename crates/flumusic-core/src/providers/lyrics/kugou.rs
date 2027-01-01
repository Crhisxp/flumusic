use std::sync::Arc;

use serde::{Deserialize, Deserializer};

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{lyrics_kind_rank, parse_krc_lyrics, parse_lrc, parse_ttml_lyrics};
use super::lrclib::percent_encode;
use super::netease::parse_plain_lyrics_filtering_tags;
use super::normalize::{
    fallback_non_empty, normalize_artist_for_enhanced_search, normalize_artist_for_lyrics,
    normalize_title_for_enhanced_search, normalize_title_for_lyrics_with_artist,
    text_similarity_score,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Default base URL for the public KuGou lyrics API.
pub const KUGOU_BASE_URL: &str = "https://lyrics.kugou.com";

/// Maximum allowed duration difference (ms) for KuGou search matches.
pub const KUGOU_DURATION_TOLERANCE_MS: u64 = 8_000;

const KUGOU_MAX_CANDIDATES_TO_INSPECT: usize = 2;

const KUGOU_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

#[derive(Deserialize)]
struct KuGouSearchResponse {
    #[serde(default)]
    candidates: Vec<KuGouCandidate>,
}

#[derive(Deserialize)]
struct KuGouCandidate {
    #[serde(default, deserialize_with = "deserialize_opt_string_or_u64")]
    id: Option<String>,
    accesskey: Option<String>,
    song: Option<String>,
    singer: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u64_flexible")]
    duration: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_flexible")]
    score: Option<i64>,
}

#[derive(Deserialize)]
struct KuGouDownloadResponse {
    content: Option<String>,
}

fn deserialize_opt_string_or_u64<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

fn deserialize_opt_u64_flexible<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Number(n)) => n.as_u64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    })
}

fn deserialize_opt_i64_flexible<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Number(n)) => n.as_i64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    })
}

/// Public KuGou lyrics provider without API key requirements, supporting
/// Enhanced LRC, KRC, TTML, standard LRC, and plain lyrics fallback.
pub struct KuGouLyricsProvider {
    http: Arc<dyn HttpClient>,
    base_url: String,
}

impl KuGouLyricsProvider {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, KUGOU_BASE_URL)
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
            .with_header("User-Agent", KUGOU_USER_AGENT)
            .with_timeouts(
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
                DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS,
            )
    }

    fn build_search_url(&self, artist: &str, title: &str, duration_ms: u64) -> String {
        let keyword = if artist.is_empty() {
            percent_encode(title)
        } else {
            percent_encode(&format!("{artist}-{title}"))
        };
        format!(
            "{}/search?ver=1&man=yes&client=pc&keyword={keyword}&duration={duration_ms}",
            self.base_url
        )
    }

    fn build_download_url(&self, id: &str, accesskey: &str) -> String {
        format!(
            "{}/download?ver=1&client=pc&id={}&accesskey={}&fmt=lrc&charset=utf8",
            self.base_url,
            percent_encode(id),
            percent_encode(accesskey)
        )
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
            detail: format!("kugou {endpoint}: {}", detail.into()),
            recoverable: true,
        }
    }

    fn search_candidates(
        &self,
        track: &Track,
        norm_title: &str,
        norm_artist: &str,
    ) -> Result<Vec<(String, String)>, PlaybackError> {
        let url = self.build_search_url(norm_artist, norm_title, track.duration_ms);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            404 => Ok(Vec::new()),
            200 => {
                let parsed: KuGouSearchResponse =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::network_error("/search", format!("invalid JSON: {err}"))
                    })?;
                Ok(rank_kugou_candidates(
                    &parsed.candidates,
                    norm_title,
                    norm_artist,
                    track.duration_ms,
                    KUGOU_MAX_CANDIDATES_TO_INSPECT,
                ))
            }
            status => Err(Self::network_error(
                "/search",
                format!("returned HTTP {status}"),
            )),
        }
    }

    fn download_candidate_payload(
        &self,
        track: &Track,
        id: &str,
        accesskey: &str,
    ) -> Result<LyricsPayload, PlaybackError> {
        let url = self.build_download_url(id, accesskey);
        let response = self.http.get(&self.build_request(url))?;

        match response.status {
            429 => Err(Self::rate_limited_error(track, &response)),
            404 => Ok(empty_lyrics_payload()),
            200 => {
                let parsed: KuGouDownloadResponse =
                    serde_json::from_str(&response.body).map_err(|err| {
                        Self::network_error("/download", format!("invalid JSON: {err}"))
                    })?;
                let Some(encoded) = parsed.content.as_deref() else {
                    return Ok(empty_lyrics_payload());
                };
                let Some(decoded) = decode_base64_utf8(encoded) else {
                    return Ok(empty_lyrics_payload());
                };
                Ok(parse_kugou_content(&decoded))
            }
            status => Err(Self::network_error(
                "/download",
                format!("returned HTTP {status}"),
            )),
        }
    }
}

impl LyricsProvider for KuGouLyricsProvider {
    fn provider_name(&self) -> &'static str {
        "KuGou"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching lyrics on KuGou".to_string(),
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

        let candidates = self.search_candidates(track, &norm_title, &norm_artist)?;
        if candidates.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let mut best_payload: Option<LyricsPayload> = None;
        let mut last_error: Option<PlaybackError> = None;

        for (id, accesskey) in candidates {
            match self.download_candidate_payload(track, &id, &accesskey) {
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

fn rank_kugou_candidates(
    candidates: &[KuGouCandidate],
    target_title: &str,
    target_artist: &str,
    target_duration_ms: u64,
    limit: usize,
) -> Vec<(String, String)> {
    let target_title_lower = target_title.to_lowercase();
    let target_artist_lower = target_artist.to_lowercase();

    let mut scored: Vec<(String, String, i64, usize)> = Vec::new();

    for (idx, cand) in candidates.iter().enumerate() {
        let Some(id) = cand.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(accesskey) = cand
            .accesskey
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let cand_duration_ms = cand.duration.unwrap_or(0);
        if target_duration_ms > 0
            && cand_duration_ms > 0
            && target_duration_ms.abs_diff(cand_duration_ms) > KUGOU_DURATION_TOLERANCE_MS
        {
            continue;
        }

        let cand_title = cand
            .song
            .as_deref()
            .map(normalize_title_for_enhanced_search)
            .unwrap_or_default()
            .to_lowercase();
        let title_score = text_similarity_score(&target_title_lower, &cand_title);
        if title_score <= 0 {
            continue;
        }

        let artist_score = if target_artist_lower.is_empty() {
            0
        } else if let Some(singer) = cand.singer.as_deref() {
            let norm_full = normalize_artist_for_lyrics(singer).to_lowercase();
            let norm_primary = normalize_artist_for_enhanced_search(singer).to_lowercase();
            text_similarity_score(&target_artist_lower, &norm_full)
                .max(text_similarity_score(&target_artist_lower, &norm_primary))
        } else {
            0
        };

        let duration_bonus = if target_duration_ms > 0 && cand_duration_ms > 0 {
            let diff = target_duration_ms.abs_diff(cand_duration_ms);
            i64::try_from((KUGOU_DURATION_TOLERANCE_MS - diff) / 1_000).unwrap_or(0)
        } else {
            0
        };

        let api_score_bonus = cand.score.unwrap_or(0).clamp(0, 100) / 4;
        let total_score = title_score * 2 + artist_score + duration_bonus + api_score_bonus;
        scored.push((id.to_string(), accesskey.to_string(), total_score, idx));
    }

    scored.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.3.cmp(&b.3)));
    scored.truncate(limit);
    scored
        .into_iter()
        .map(|(id, key, _, _)| (id, key))
        .collect()
}

fn payload_from_lines(lines: Vec<LyricsLine>) -> LyricsPayload {
    let kind = if lines
        .iter()
        .any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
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

fn parse_kugou_content(raw: &str) -> LyricsPayload {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return empty_lyrics_payload();
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("<tt") || lower.contains("<p ") {
        let ttml_lines = parse_ttml_lyrics(trimmed);
        if !ttml_lines.is_empty() {
            return payload_from_lines(ttml_lines);
        }
    }

    let krc_lines = parse_krc_lyrics(trimmed);
    if !krc_lines.is_empty() {
        return payload_from_lines(krc_lines);
    }

    let lrc_lines = parse_lrc(trimmed);
    if !lrc_lines.is_empty() {
        return payload_from_lines(lrc_lines);
    }

    let plain_lines = parse_plain_lyrics_filtering_tags(trimmed);
    if !plain_lines.is_empty() {
        return LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Embedded,
            lines: plain_lines,
        };
    }

    empty_lyrics_payload()
}

fn base64_char_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

/// Pure-Rust Base64 UTF-8 decoder supporting standard/URL-safe alphabets and optional padding.
pub(crate) fn decode_base64_utf8(input: &str) -> Option<String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        return Some(String::new());
    }
    if clean.len() % 4 == 1 {
        return None;
    }

    let mut out = Vec::with_capacity((clean.len() / 4 + 1) * 3);
    let total_chunks = clean.len().div_ceil(4);

    for (chunk_idx, chunk) in clean.chunks(4).enumerate() {
        let is_last = chunk_idx + 1 == total_chunks;
        match chunk {
            [a, b, b'=', b'='] => {
                if !is_last {
                    return None;
                }
                let v0 = base64_char_value(*a)?;
                let v1 = base64_char_value(*b)?;
                out.push((v0 << 2) | (v1 >> 4));
            }
            [a, b, c, b'='] => {
                if !is_last {
                    return None;
                }
                let v0 = base64_char_value(*a)?;
                let v1 = base64_char_value(*b)?;
                let v2 = base64_char_value(*c)?;
                out.push((v0 << 2) | (v1 >> 4));
                out.push((v1 << 4) | (v2 >> 2));
            }
            [a, b, c, d] => {
                let v0 = base64_char_value(*a)?;
                let v1 = base64_char_value(*b)?;
                let v2 = base64_char_value(*c)?;
                let v3 = base64_char_value(*d)?;
                out.push((v0 << 2) | (v1 >> 4));
                out.push((v1 << 4) | (v2 >> 2));
                out.push((v2 << 6) | v3);
            }
            [a, b, c] if is_last => {
                let v0 = base64_char_value(*a)?;
                let v1 = base64_char_value(*b)?;
                let v2 = base64_char_value(*c)?;
                out.push((v0 << 2) | (v1 >> 4));
                out.push((v1 << 4) | (v2 >> 2));
            }
            [a, b] if is_last => {
                let v0 = base64_char_value(*a)?;
                let v1 = base64_char_value(*b)?;
                out.push((v0 << 2) | (v1 >> 4));
            }
            _ => return None,
        }
    }

    let decoded = String::from_utf8(out).ok()?;
    let without_bom = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    Some(without_bom.to_string())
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

    fn encode_base64(input: &str) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes = input.as_bytes();
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0];
            let b1 = chunk.get(1).copied().unwrap_or(0);
            let b2 = chunk.get(2).copied().unwrap_or(0);
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(b2 & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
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
                external_id: "yt-kg-1".to_string(),
            },
            title: "Instant Crush (Radio Edit)".to_string(),
            artist: "Daft Punk, Julian Casablancas - Topic".to_string(),
            album: Some("Random Access Memories".to_string()),
            duration_ms: 337_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn base64_decoder_handles_padding_whitespace_bom_and_invalid_inputs() {
        assert_eq!(decode_base64_utf8(""), Some(String::new()));
        assert_eq!(decode_base64_utf8("TQ=="), Some("M".to_string()));
        assert_eq!(decode_base64_utf8("TWE="), Some("Ma".to_string()));
        assert_eq!(decode_base64_utf8("TWFu"), Some("Man".to_string()));
        assert_eq!(decode_base64_utf8("TQ"), Some("M".to_string()));
        assert_eq!(decode_base64_utf8("TWE"), Some("Ma".to_string()));
        assert_eq!(
            decode_base64_utf8("SGVs\nbG8s\r\n IHdvcmxkIQ=="),
            Some("Hello, world!".to_string())
        );

        let with_bom = "\u{feff}[00:01.00]BOM line";
        assert_eq!(
            decode_base64_utf8(&encode_base64(with_bom)),
            Some("[00:01.00]BOM line".to_string())
        );

        // Invalid lengths, characters, mid-padding, invalid UTF-8
        assert_eq!(decode_base64_utf8("A"), None);
        assert_eq!(decode_base64_utf8("AB*D"), None);
        assert_eq!(decode_base64_utf8("TW==TWFu"), None);
        assert_eq!(decode_base64_utf8("TW=aTWFu"), None);
        assert_eq!(decode_base64_utf8("////"), None);
    }

    #[test]
    fn supports_enhanced_lrc_krc_ttml_synced_lrc_and_plain_lyrics() {
        let track = sample_track();

        // 1. Enhanced LRC from 2nd candidate after 1st candidate returns Synced LRC
        let synced_b64 = encode_base64("[00:10.00]Only synced");
        let enhanced_b64 = encode_base64("[00:10.00]<00:10.00>Hello <00:10.50>world");
        let http_enh = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{
                    "status": 200,
                    "candidates": [
                        {"id": 10, "accesskey": "key10", "song": "Instant Crush", "singer": "Daft Punk", "duration": 337000, "score": 80},
                        {"id": "20", "accesskey": "key20", "song": "Instant Crush", "singer": "Daft Punk", "duration": "338000", "score": "75"},
                        {"id": "30", "accesskey": "key30", "song": "Instant Crush", "singer": "Daft Punk", "duration": 350000, "score": 100}
                    ]
                }"#,
            ),
            ok_json(&format!(r#"{{"content":"{synced_b64}"}}"#)),
            ok_json(&format!(r#"{{"content":"{enhanced_b64}"}}"#)),
        ]));
        let provider = KuGouLyricsProvider::new(http_enh.clone());
        assert_eq!(provider.provider_name(), "KuGou");
        let payload = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines[0].text, "Hello world");
        assert_eq!(payload.lines[0].words.as_ref().map(Vec::len), Some(2));

        let reqs = http_enh.recorded_requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].url,
            "https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword=Daft%20Punk-Instant%20Crush&duration=337000"
        );
        assert_eq!(reqs[0].connect_timeout_ms, 4_000);
        assert_eq!(reqs[0].read_timeout_ms, 4_000);
        assert_eq!(
            reqs[1].url,
            "https://lyrics.kugou.com/download?ver=1&client=pc&id=10&accesskey=key10&fmt=lrc&charset=utf8"
        );
        assert_eq!(
            reqs[2].url,
            "https://lyrics.kugou.com/download?ver=1&client=pc&id=20&accesskey=key20&fmt=lrc&charset=utf8"
        );

        // 2. KRC plain text format
        let krc_b64 = encode_base64("[10000,2000]<0,500,0>Sing <500,600,0>along");
        let http_krc = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"candidates":[{"id":"1","accesskey":"ak1","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":90}]}"#,
            ),
            ok_json(&format!(r#"{{"content":"{krc_b64}"}}"#)),
        ]));
        let krc_payload = KuGouLyricsProvider::with_base_url(http_krc, "https://kugou.test/")
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(krc_payload.kind, LyricsKind::Enhanced);
        assert_eq!(krc_payload.lines[0].text, "Sing along");
        assert_eq!(
            krc_payload.lines[0].words.as_ref().unwrap()[0].start_ms,
            10_000
        );
        assert_eq!(
            krc_payload.lines[0].words.as_ref().unwrap()[1].start_ms,
            10_500
        );

        // 3. TTML format
        let ttml_b64 = encode_base64(
            r#"<tt><body><p begin="1s" end="2s"><span begin="1s" end="1.5s">Hi</span> <span begin="1.5s" end="2s">you</span></p></body></tt>"#,
        );
        let http_ttml = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"candidates":[{"id":"2","accesskey":"ak2","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":90}]}"#,
            ),
            ok_json(&format!(r#"{{"content":"{ttml_b64}"}}"#)),
        ]));
        let ttml_payload = KuGouLyricsProvider::new(http_ttml)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(ttml_payload.kind, LyricsKind::Enhanced);
        assert_eq!(ttml_payload.lines[0].text, "Hi you");

        // 4. Synced LRC
        let lrc_b64 = encode_base64("[00:05.00]Line one\n[00:10.00]Line two");
        let http_synced = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"candidates":[{"id":"3","accesskey":"ak3","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            ok_json(&format!(r#"{{"content":"{lrc_b64}"}}"#)),
        ]));
        let synced_payload = KuGouLyricsProvider::new(http_synced)
            .fetch_lyrics_payload(&track)
            .unwrap();
        assert_eq!(synced_payload.kind, LyricsKind::Synced);
        assert_eq!(synced_payload.lines.len(), 2);

        // 5. Plain lyrics fallback
        let plain_b64 = encode_base64("[ti:Instant Crush]\nPlain one\nPlain two");
        let http_plain = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"candidates":[{"id":"4","accesskey":"ak4","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            ok_json(&format!(r#"{{"content":"{plain_b64}"}}"#)),
        ]));
        let (plain_lines, plain_src) = KuGouLyricsProvider::new(http_plain)
            .fetch_lyrics(&track)
            .unwrap();
        assert_eq!(plain_src, LyricsSource::Embedded);
        assert_eq!(plain_lines.len(), 2);
        assert_eq!(plain_lines[0].text, "Plain one");
    }

    #[test]
    fn maps_429_404_5xx_invalid_base64_and_empty_results() {
        let track = sample_track();

        // 429 on search
        let http_429_search = Arc::new(MockHttpClient::with_responses(vec![status_response(
            429,
            vec![("Retry-After", "12")],
        )]));
        assert_eq!(
            KuGouLyricsProvider::new(http_429_search)
                .fetch_lyrics_payload(&track)
                .unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(12_000),
                recoverable: true,
            }
        );

        // 429 on download
        let http_429_dl = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"candidates":[{"id":"1","accesskey":"ak1","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            status_response(429, vec![("Retry-After", "5")]),
        ]));
        assert_eq!(
            KuGouLyricsProvider::new(http_429_dl)
                .fetch_lyrics_payload(&track)
                .unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(5_000),
                recoverable: true,
            }
        );

        // 5xx on search & download -> NetworkUnavailable
        let http_500_search = Arc::new(MockHttpClient::with_responses(vec![status_response(
            502,
            vec![],
        )]));
        assert!(matches!(
            KuGouLyricsProvider::new(http_500_search).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable {
                recoverable: true,
                ..
            })
        ));

        let http_500_dl = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(
                r#"{"candidates":[{"id":"1","accesskey":"ak1","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            status_response(503, vec![]),
        ]));
        assert!(matches!(
            KuGouLyricsProvider::new(http_500_dl).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable {
                recoverable: true,
                ..
            })
        ));

        // 404 on search, 404 on download, invalid base64, empty content -> LyricsKind::None
        let http_none = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json(
                r#"{"candidates":[{"id":"1","accesskey":"ak1","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            status_response(404, vec![]),
            ok_json(
                r#"{"candidates":[{"id":"2","accesskey":"ak2","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            ok_json(r#"{"content":"not*valid*base64!"}"#),
            ok_json(
                r#"{"candidates":[{"id":"3","accesskey":"ak3","song":"Instant Crush","singer":"Daft Punk","duration":337000,"score":80}]}"#,
            ),
            ok_json(r#"{"content":""}"#),
        ]));
        let provider = KuGouLyricsProvider::new(http_none);
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(
            provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert!(matches!(
            provider.fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));

        // Invalid JSON -> NetworkUnavailable
        let http_bad_json = Arc::new(MockHttpClient::with_responses(vec![ok_json("{bad")]));
        assert!(matches!(
            KuGouLyricsProvider::new(http_bad_json).fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
    }
}
