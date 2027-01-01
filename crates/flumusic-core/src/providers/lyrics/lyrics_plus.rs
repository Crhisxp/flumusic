use std::sync::{Arc, Mutex};

use serde::{Deserialize, Deserializer};

use crate::domain::{
    LyricsKind, LyricsLine, LyricsPayload, LyricsSource, LyricsWord, PlaybackError, ProviderId,
    Track,
};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;

use super::lrc::{
    build_words_from_segments, lyrics_kind_rank, parse_lrc, parse_plain_lyrics, parse_ttml_lyrics,
    push_normalized_segment, strip_leading_metadata_lines, timestamps_fit_duration,
    trim_trailing_space_on_last_non_empty, NormalizedSegment,
};
use super::lrclib::{percent_encode, LRCLIB_USER_AGENT};
use super::normalize::{
    fallback_non_empty, is_version_compatible, normalize_artist_for_enhanced_search,
    normalize_artist_for_lyrics, normalize_title_for_enhanced_search, normalize_title_for_lyrics,
    normalize_title_for_lyrics_with_artist, text_similarity_score,
};
use super::{LyricsProvider, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS};

/// Public LyricsPlus API mirrors probed in parallel on cold start.
pub const LYRICS_PLUS_MIRRORS: &[&str] = &[
    "https://lyricsplus.prjktla.my.id",
    "https://lyricsplus.binimum.org",
];

#[derive(Deserialize)]
struct LyricsPlusResponse {
    #[serde(rename = "isError")]
    is_error: Option<bool>,
    ok: Option<bool>,
    error: Option<serde_json::Value>,
    title: Option<String>,
    artist: Option<String>,
    metadata: Option<LyricsPlusMetadata>,
    ttml: Option<String>,
    lyrics: Option<Vec<LyricsPlusLine>>,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

#[derive(Deserialize)]
struct LyricsPlusMetadata {
    title: Option<String>,
    artist: Option<String>,
}

#[derive(Deserialize)]
struct LyricsPlusLine {
    #[serde(default, deserialize_with = "deserialize_opt_ms")]
    time: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_ms")]
    duration: Option<u64>,
    text: Option<String>,
    syllabus: Option<Vec<LyricsPlusSyllable>>,
}

#[derive(Deserialize)]
struct LyricsPlusSyllable {
    #[serde(default, deserialize_with = "deserialize_opt_ms")]
    time: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_ms")]
    duration: Option<u64>,
    text: Option<String>,
}

fn deserialize_opt_ms<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Number(n)) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0 && *v < u64::MAX as f64)
                .map(|v| v.round() as u64)
        }),
        Some(serde_json::Value::String(s)) => s.trim().parse::<f64>().ok().and_then(|v| {
            if v.is_finite() && v >= 0.0 && v < u64::MAX as f64 {
                Some(v.round() as u64)
            } else {
                None
            }
        }),
        _ => None,
    })
}

enum MirrorOutcome {
    Payload(LyricsPayload),
    NotFound,
    ErrorEnvelope,
    Err(PlaybackError),
}

/// Multi-mirror word/syllable-synced lyrics provider backed by LyricsPlus (`/v2/lyrics/get`).
pub struct LyricsPlusProvider {
    http: Arc<dyn HttpClient>,
    mirrors: Vec<String>,
    last_working_mirror: Mutex<Option<String>>,
}

impl LyricsPlusProvider {
    /// Creates a [`LyricsPlusProvider`] targeting [`LYRICS_PLUS_MIRRORS`].
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_mirrors(http, LYRICS_PLUS_MIRRORS.iter().copied())
    }

    /// Creates a [`LyricsPlusProvider`] targeting custom mirror base URLs.
    pub fn with_mirrors<I, S>(http: Arc<dyn HttpClient>, mirrors: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let normalized_mirrors = mirrors
            .into_iter()
            .map(|m| m.into().trim().trim_end_matches('/').to_string())
            .filter(|m| !m.is_empty())
            .collect();
        Self {
            http,
            mirrors: normalized_mirrors,
            last_working_mirror: Mutex::new(None),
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

    fn build_get_url(
        &self,
        mirror: &str,
        track: &Track,
        title: &str,
        artist: &str,
        include_video_id: bool,
        include_album: bool,
    ) -> String {
        let duration_param = if track.duration_ms > 0 {
            ((track.duration_ms as f64 / 1000.0).round() as u64).to_string()
        } else {
            "-1".to_string()
        };

        let mut url = format!(
            "{mirror}/v2/lyrics/get?title={}&artist={}&duration={duration_param}",
            percent_encode(title),
            percent_encode(artist),
        );

        if include_album {
            if let Some(album) = track.album.as_deref() {
                let trimmed = album.trim();
                if !trimmed.is_empty() {
                    url.push_str("&album=");
                    url.push_str(&percent_encode(trimmed));
                }
            }
        }

        if include_video_id
            && track.id.provider == ProviderId::YouTube
            && is_youtube_video_id(&track.id.external_id)
        {
            url.push_str("&id=");
            url.push_str(&percent_encode(&track.id.external_id));
        }

        url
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
            detail: format!("lyricsplus /v2/lyrics/get: {}", detail.into()),
            recoverable: true,
        }
    }

    fn query_mirror(
        &self,
        mirror: &str,
        track: &Track,
        title: &str,
        artist: &str,
        include_video_id: bool,
        include_album: bool,
    ) -> MirrorOutcome {
        let url = self.build_get_url(
            mirror,
            track,
            title,
            artist,
            include_video_id,
            include_album,
        );
        let response = match self.http.get(&self.build_request(url)) {
            Ok(resp) => resp,
            Err(err) => return MirrorOutcome::Err(err),
        };

        match response.status {
            429 => MirrorOutcome::Err(Self::rate_limited_error(track, &response)),
            204 | 404 => MirrorOutcome::NotFound,
            200 => parse_lyrics_plus_body(&response.body, track),
            status if status >= 500 => {
                MirrorOutcome::Err(Self::network_error(format!("returned HTTP {status}")))
            }
            _ => MirrorOutcome::NotFound,
        }
    }

    fn probe_mirrors_slice(
        &self,
        targets: &[&str],
        track: &Track,
        title: &str,
        artist: &str,
        include_video_id: bool,
        include_album: bool,
    ) -> Vec<(String, MirrorOutcome)> {
        if targets.is_empty() {
            return Vec::new();
        }
        if targets.len() == 1 {
            if let Some(&mirror) = targets.first() {
                return vec![(
                    mirror.to_string(),
                    self.query_mirror(
                        mirror,
                        track,
                        title,
                        artist,
                        include_video_id,
                        include_album,
                    ),
                )];
            }
            return Vec::new();
        }

        std::thread::scope(|scope| {
            let handles: Vec<_> = targets
                .iter()
                .map(|&mirror| {
                    scope.spawn(move || {
                        (
                            mirror.to_string(),
                            self.query_mirror(
                                mirror,
                                track,
                                title,
                                artist,
                                include_video_id,
                                include_album,
                            ),
                        )
                    })
                })
                .collect();

            handles
                .into_iter()
                .map(|handle| match handle.join() {
                    Ok(res) => res,
                    Err(_) => (
                        String::new(),
                        MirrorOutcome::Err(PlaybackError::InternalInvariantViolation {
                            detail: "lyricsplus mirror thread panicked".to_string(),
                            recoverable: true,
                        }),
                    ),
                })
                .collect()
        })
    }

    fn query_all_mirrors(
        &self,
        track: &Track,
        title: &str,
        artist: &str,
        include_video_id: bool,
        include_album: bool,
    ) -> Result<LyricsPayload, PlaybackError> {
        if let Some(sticky) = self.get_last_working_mirror() {
            if self.mirrors.iter().any(|m| m == &sticky) {
                match self.query_mirror(
                    &sticky,
                    track,
                    title,
                    artist,
                    include_video_id,
                    include_album,
                ) {
                    MirrorOutcome::Payload(payload) => return Ok(payload),
                    outcome @ (MirrorOutcome::NotFound
                    | MirrorOutcome::ErrorEnvelope
                    | MirrorOutcome::Err(_)) => {
                        let remaining: Vec<&str> = self
                            .mirrors
                            .iter()
                            .map(String::as_str)
                            .filter(|m| *m != sticky.as_str())
                            .collect();
                        if remaining.is_empty() {
                            return resolve_mirror_outcomes(vec![(sticky, outcome)]).map(
                                |(opt_mirror, payload)| {
                                    if opt_mirror.is_some() {
                                        self.set_last_working_mirror(opt_mirror);
                                    }
                                    payload
                                },
                            );
                        }
                        if !matches!(outcome, MirrorOutcome::NotFound) {
                            self.set_last_working_mirror(None);
                        }
                        let mut outcomes = self.probe_mirrors_slice(
                            &remaining,
                            track,
                            title,
                            artist,
                            include_video_id,
                            include_album,
                        );
                        outcomes.push((sticky, outcome));
                        return match resolve_mirror_outcomes(outcomes) {
                            Ok((winning_mirror, payload)) => {
                                if let Some(m) = winning_mirror {
                                    self.set_last_working_mirror(Some(m));
                                }
                                Ok(payload)
                            }
                            Err(err) => Err(err),
                        };
                    }
                }
            }
        }

        let targets: Vec<&str> = self.mirrors.iter().map(String::as_str).collect();
        let outcomes = self.probe_mirrors_slice(
            &targets,
            track,
            title,
            artist,
            include_video_id,
            include_album,
        );
        match resolve_mirror_outcomes(outcomes) {
            Ok((winning_mirror, payload)) => {
                if let Some(m) = winning_mirror {
                    self.set_last_working_mirror(Some(m));
                }
                Ok(payload)
            }
            Err(err) => Err(err),
        }
    }

    fn set_last_working_mirror(&self, mirror: Option<String>) {
        let mut guard = self
            .last_working_mirror
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = mirror;
    }

    fn get_last_working_mirror(&self) -> Option<String> {
        self.last_working_mirror
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl LyricsProvider for LyricsPlusProvider {
    fn provider_name(&self) -> &'static str {
        "LyricsPlus"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        if payload.kind == LyricsKind::None || payload.lines.is_empty() {
            return Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "no matching lyrics on LyricsPlus".to_string(),
                recoverable: true,
            });
        }
        Ok((payload.lines, payload.source))
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        if self.mirrors.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let artist = fallback_non_empty(&normalize_artist_for_lyrics(&track.artist), &track.artist);
        let title = fallback_non_empty(
            &normalize_title_for_lyrics_with_artist(&track.title, &artist),
            &track.title,
        );
        if title.is_empty() {
            return Ok(empty_lyrics_payload());
        }

        let first = self.query_all_mirrors(track, &title, &artist, true, true)?;
        if first.kind != LyricsKind::None {
            return Ok(first);
        }

        // Progressive fallback: retry with primary artist & clean title (without MV id/album)
        let primary_artist = fallback_non_empty(
            &normalize_artist_for_enhanced_search(&track.artist),
            &artist,
        );
        let enhanced_title =
            fallback_non_empty(&normalize_title_for_enhanced_search(&title), &title);
        if primary_artist != artist || enhanced_title != title {
            return self.query_all_mirrors(track, &enhanced_title, &primary_artist, false, false);
        }

        Ok(first)
    }
}

fn resolve_mirror_outcomes(
    outcomes: Vec<(String, MirrorOutcome)>,
) -> Result<(Option<String>, LyricsPayload), PlaybackError> {
    let mut best_payload: Option<(String, LyricsPayload)> = None;
    let mut first_not_found: Option<String> = None;
    let mut saw_error_envelope = false;
    let mut rate_limit_err: Option<PlaybackError> = None;
    let mut network_err: Option<PlaybackError> = None;

    for (mirror, outcome) in outcomes {
        match outcome {
            MirrorOutcome::Payload(payload) => {
                let rank = lyrics_kind_rank(payload.kind);
                let best_rank = best_payload
                    .as_ref()
                    .map_or(0, |(_, existing)| lyrics_kind_rank(existing.kind));
                if rank > best_rank {
                    best_payload = Some((mirror, payload));
                }
            }
            MirrorOutcome::NotFound => {
                if first_not_found.is_none() && !mirror.is_empty() {
                    first_not_found = Some(mirror);
                }
            }
            MirrorOutcome::ErrorEnvelope => {
                saw_error_envelope = true;
            }
            MirrorOutcome::Err(err @ PlaybackError::RateLimited { .. }) => {
                if rate_limit_err.is_none() {
                    rate_limit_err = Some(err);
                }
            }
            MirrorOutcome::Err(err) => {
                if network_err.is_none() {
                    network_err = Some(err);
                }
            }
        }
    }

    if let Some((mirror, payload)) = best_payload {
        return Ok(((!mirror.is_empty()).then_some(mirror), payload));
    }
    if let Some(mirror) = first_not_found {
        return Ok((Some(mirror), empty_lyrics_payload()));
    }
    if saw_error_envelope {
        return Ok((None, empty_lyrics_payload()));
    }
    if let Some(err) = rate_limit_err {
        return Err(err);
    }
    if let Some(err) = network_err {
        return Err(err);
    }
    Ok((None, empty_lyrics_payload()))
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

fn has_error_envelope(parsed: &LyricsPlusResponse) -> bool {
    if parsed.is_error == Some(true) || parsed.ok == Some(false) {
        return true;
    }
    match parsed.error.as_ref() {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => false,
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

fn metadata_matches_track(parsed: &LyricsPlusResponse, track: &Track) -> bool {
    let cand_title = parsed
        .metadata
        .as_ref()
        .and_then(|m| m.title.as_deref())
        .or(parsed.title.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(raw_cand_title) = cand_title {
        if !is_version_compatible(&track.title, raw_cand_title) {
            return false;
        }
        let target_title =
            fallback_non_empty(&normalize_title_for_lyrics(&track.title), &track.title)
                .to_lowercase();
        let cand_norm =
            fallback_non_empty(&normalize_title_for_lyrics(raw_cand_title), raw_cand_title)
                .to_lowercase();
        if !target_title.is_empty() && text_similarity_score(&target_title, &cand_norm) <= 0 {
            return false;
        }
    }

    let cand_artist = parsed
        .metadata
        .as_ref()
        .and_then(|m| m.artist.as_deref())
        .or(parsed.artist.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(raw_cand_artist) = cand_artist {
        let target_artist = normalize_artist_for_lyrics(&track.artist).to_lowercase();
        if !target_artist.is_empty() {
            let target_primary = normalize_artist_for_enhanced_search(&track.artist).to_lowercase();
            let cand_full = normalize_artist_for_lyrics(raw_cand_artist).to_lowercase();
            let cand_primary = normalize_artist_for_enhanced_search(raw_cand_artist).to_lowercase();
            let score = text_similarity_score(&target_artist, &cand_full)
                .max(text_similarity_score(&target_artist, &cand_primary))
                .max(text_similarity_score(&target_primary, &cand_primary));
            if score <= 0 {
                return false;
            }
        }
    }

    true
}

fn parse_lyrics_plus_body(body: &str, track: &Track) -> MirrorOutcome {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return MirrorOutcome::NotFound;
    }

    let parsed: LyricsPlusResponse = match serde_json::from_str(trimmed) {
        Ok(p) => p,
        Err(_) => return MirrorOutcome::NotFound,
    };

    if has_error_envelope(&parsed) {
        return MirrorOutcome::ErrorEnvelope;
    }

    if !metadata_matches_track(&parsed, track) {
        return MirrorOutcome::NotFound;
    }

    // 1. TTML field
    if let Some(raw_ttml) = parsed
        .ttml
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lines = parse_ttml_lyrics(raw_ttml);
        if !lines.is_empty() {
            return validate_timed_lines(lines, track.duration_ms);
        }
    }

    // 2. Structured v2 `lyrics` array
    if let Some(raw_lines) = parsed.lyrics.as_deref() {
        let lines = parse_structured_v2_lines(raw_lines);
        if !lines.is_empty() {
            return validate_timed_lines(lines, track.duration_ms);
        }
    }

    // 3. `syncedLyrics` LRC
    if let Some(raw_synced) = parsed
        .synced_lyrics
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lines = parse_lrc(raw_synced);
        if !lines.is_empty() {
            return validate_timed_lines(lines, track.duration_ms);
        }
    }

    // 4. `plainLyrics`
    if let Some(raw_plain) = parsed
        .plain_lyrics
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lines = parse_plain_lyrics(raw_plain);
        if !lines.is_empty() {
            return MirrorOutcome::Payload(LyricsPayload {
                kind: LyricsKind::Plain,
                source: LyricsSource::Embedded,
                lines,
            });
        }
    }

    MirrorOutcome::NotFound
}

fn validate_timed_lines(lines: Vec<LyricsLine>, track_duration_ms: u64) -> MirrorOutcome {
    if !timestamps_fit_duration(&lines, track_duration_ms) {
        return MirrorOutcome::NotFound;
    }
    let kind = if lines
        .iter()
        .any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
    {
        LyricsKind::Enhanced
    } else {
        LyricsKind::Synced
    };
    MirrorOutcome::Payload(LyricsPayload {
        kind,
        source: LyricsSource::Embedded,
        lines,
    })
}

fn parse_structured_v2_lines(raw_lines: &[LyricsPlusLine]) -> Vec<LyricsLine> {
    let mut lines = Vec::with_capacity(raw_lines.len());

    for raw in raw_lines {
        let syllable_words = raw
            .syllabus
            .as_deref()
            .and_then(|syl| parse_syllable_words(syl, raw.time, raw.duration));

        if let Some((words, line_text)) = syllable_words {
            let start_ms = raw
                .time
                .unwrap_or_else(|| words.first().map_or(0, |w| w.start_ms));
            let end_ms = raw
                .duration
                .map(|dur| start_ms.saturating_add(dur))
                .or_else(|| words.last().map(|w| w.end_ms));
            lines.push(LyricsLine {
                start_ms,
                end_ms,
                text: line_text,
                words: Some(words),
            });
        } else {
            let Some(start_ms) = raw.time else {
                continue;
            };
            let text = raw.text.as_deref().map(str::trim).unwrap_or("").to_string();
            if text.is_empty() {
                continue;
            }
            let end_ms = raw.duration.map(|dur| start_ms.saturating_add(dur));
            lines.push(LyricsLine {
                start_ms,
                end_ms,
                text,
                words: None,
            });
        }
    }

    lines.sort_by_key(|l| l.start_ms);
    strip_leading_metadata_lines(lines)
}

fn parse_syllable_words(
    syllables: &[LyricsPlusSyllable],
    line_time_ms: Option<u64>,
    line_duration_ms: Option<u64>,
) -> Option<(Vec<LyricsWord>, String)> {
    if syllables.is_empty() {
        return None;
    }

    let mut segments: Vec<NormalizedSegment> = Vec::with_capacity(syllables.len());
    let mut fallback_time = line_time_ms.unwrap_or(0);

    for syl in syllables {
        let Some(raw_text) = syl.text.as_deref() else {
            continue;
        };
        let start_ms = syl.time.unwrap_or(fallback_time);
        let end_ms = syl.duration.map(|dur| start_ms.saturating_add(dur));
        fallback_time = end_ms.unwrap_or(start_ms);
        push_normalized_segment(&mut segments, start_ms, end_ms, raw_text, false);
    }

    trim_trailing_space_on_last_non_empty(&mut segments);
    let line_end_ms = line_time_ms.and_then(|t| line_duration_ms.map(|d| t.saturating_add(d)));
    let words = build_words_from_segments(&segments, line_end_ms);
    if words.is_empty() {
        return None;
    }
    let text: String = words.iter().map(|w| w.text.as_str()).collect();
    if text.is_empty() {
        return None;
    }
    Some((words, text))
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::domain::TrackId;

    use super::*;

    struct SequentialMockHttpClient {
        responses: Mutex<VecDeque<Result<HttpResponse, PlaybackError>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl SequentialMockHttpClient {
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

    impl HttpClient for SequentialMockHttpClient {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra HTTP request")
        }
    }

    type MirrorHandler =
        Box<dyn Fn(&HttpRequest) -> Result<HttpResponse, PlaybackError> + Send + Sync>;

    struct RoutingMockHttpClient {
        routes: HashMap<String, MirrorHandler>,
        calls: Mutex<Vec<String>>,
    }

    impl RoutingMockHttpClient {
        fn new() -> Self {
            Self {
                routes: HashMap::new(),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn route(
            mut self,
            prefix: &str,
            handler: impl Fn(&HttpRequest) -> Result<HttpResponse, PlaybackError>
                + Send
                + Sync
                + 'static,
        ) -> Self {
            self.routes.insert(prefix.to_string(), Box::new(handler));
            self
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl HttpClient for RoutingMockHttpClient {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.calls.lock().unwrap().push(request.url.clone());
            for (prefix, handler) in &self.routes {
                if request.url.starts_with(prefix) {
                    return handler(request);
                }
            }
            panic!("unrouted URL: {}", request.url);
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

    fn youtube_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "dQw4w9WgXcQ".to_string(),
            },
            title: "Never Gonna Give You Up (Official Video)".to_string(),
            artist: "Rick Astley - Topic".to_string(),
            album: Some("Whenever You Need Somebody".to_string()),
            duration_ms: 213_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn builds_url_with_youtube_id_and_parses_structured_v2_syllables_preserving_spacing() {
        let body = r#"{
            "type": "Word",
            "metadata": {
                "title": "Never Gonna Give You Up",
                "artist": "Rick Astley"
            },
            "lyrics": [
                {
                    "time": 1000,
                    "duration": 1000,
                    "text": "作词：Someone",
                    "syllabus": [{"time": 1000, "duration": 1000, "text": "作词：Someone"}]
                },
                {
                    "time": 18000,
                    "duration": 2500,
                    "text": "enough now",
                    "syllabus": [
                        {"time": 18000, "duration": 300, "text": "e"},
                        {"time": 18300, "duration": 700, "text": "nough "},
                        {"time": 19000, "duration": 1500, "text": "now "}
                    ]
                },
                {
                    "time": 21000,
                    "duration": 2000,
                    "text": "Hello world",
                    "syllabus": [
                        {"time": 21000, "duration": 600, "text": "Hello"},
                        {"time": 21600, "duration": 100, "text": " "},
                        {"time": 21700, "duration": 1300, "text": "world"}
                    ]
                }
            ]
        }"#;

        let http = Arc::new(SequentialMockHttpClient::with_responses(vec![ok_json(
            body,
        )]));
        let provider = LyricsPlusProvider::with_mirrors(http.clone(), ["https://lp.example/"]);
        assert_eq!(provider.provider_name(), "LyricsPlus");

        let payload = provider.fetch_lyrics_payload(&youtube_track()).unwrap();
        assert_eq!(payload.kind, LyricsKind::Enhanced);
        assert_eq!(payload.source, LyricsSource::Embedded);
        assert_eq!(payload.lines.len(), 2);

        // Credit line stripped; first vocal line keeps exact 18_000 start_ms and no bogus space between "e" and "nough "
        assert_eq!(payload.lines[0].start_ms, 18_000);
        assert_eq!(payload.lines[0].end_ms, Some(20_500));
        assert_eq!(payload.lines[0].text, "enough now");
        let w0 = payload.lines[0].words.as_ref().unwrap();
        assert_eq!(
            w0.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            vec!["e", "nough ", "now"]
        );
        let joined0: String = w0.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined0, "enough now");

        assert_eq!(payload.lines[1].text, "Hello world");
        let w1 = payload.lines[1].words.as_ref().unwrap();
        assert_eq!(
            w1.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            vec!["Hello ", "world"]
        );

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].url,
            "https://lp.example/v2/lyrics/get?title=Never%20Gonna%20Give%20You%20Up&artist=Rick%20Astley&duration=213&album=Whenever%20You%20Need%20Somebody&id=dQw4w9WgXcQ"
        );
        assert_eq!(
            reqs[0].connect_timeout_ms,
            DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS
        );
        assert_eq!(reqs[0].read_timeout_ms, DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS);
    }

    #[test]
    fn parses_ttml_line_only_synced_lrc_and_plain_in_priority_order() {
        let mut track = youtube_track();
        track.id.external_id = "not-11-chars".to_string();
        track.album = None;
        track.duration_ms = 0;

        // 1. TTML takes priority over syncedLyrics & plainLyrics
        let ttml_json = serde_json::json!({
            "ttml": r#"<tt><body><p begin="2s" end="4s"><span begin="2s" end="3s">TTML</span> <span begin="3s" end="4s">wins</span></p></body></tt>"#,
            "syncedLyrics": "[00:02.00]LRC fallback",
            "plainLyrics": "Plain fallback"
        })
        .to_string();

        // 2. Structured v2 without syllabus -> Synced
        let line_only_json = serde_json::json!({
            "lyrics": [
                {"time": 1000, "duration": 2000, "text": "Lyrics by Someone"},
                {"time": 5000, "duration": 3000, "text": "Line synced only", "syllabus": []}
            ],
            "syncedLyrics": "[00:01.00]LRC"
        })
        .to_string();

        // 3. syncedLyrics fallback
        let lrc_json = serde_json::json!({
            "lyrics": [],
            "syncedLyrics": "[00:04.00]Synced LRC line",
            "plainLyrics": "Plain fallback"
        })
        .to_string();

        // 4. plainLyrics fallback
        let plain_json = serde_json::json!({
            "plainLyrics": "作词：林夕\nPlain line one\nPlain line two"
        })
        .to_string();

        let http = Arc::new(SequentialMockHttpClient::with_responses(vec![
            ok_json(&ttml_json),
            ok_json(&line_only_json),
            ok_json(&lrc_json),
            ok_json(&plain_json),
        ]));
        let provider = LyricsPlusProvider::with_mirrors(http.clone(), ["https://lp.test"]);

        let p1 = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(p1.kind, LyricsKind::Enhanced);
        assert_eq!(p1.lines[0].text, "TTML wins");

        let p2 = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(p2.kind, LyricsKind::Synced);
        assert_eq!(p2.lines.len(), 1);
        assert_eq!(p2.lines[0].text, "Line synced only");
        assert!(p2.lines[0].words.is_none());

        let p3 = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(p3.kind, LyricsKind::Synced);
        assert_eq!(p3.lines[0].text, "Synced LRC line");

        let p4 = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(p4.kind, LyricsKind::Plain);
        assert_eq!(p4.lines.len(), 2);
        assert_eq!(p4.lines[0].text, "Plain line one");

        let reqs = http.recorded_requests();
        assert!(reqs[0].url.contains("duration=-1"));
        assert!(!reqs[0].url.contains("&id="));
        assert!(!reqs[0].url.contains("&album="));
    }

    #[test]
    fn rejects_error_envelopes_metadata_mismatches_and_duration_mismatches() {
        let track = youtube_track();

        let http = Arc::new(SequentialMockHttpClient::with_responses(vec![
            ok_json(r#"{"isError":true,"error":"boom","plainLyrics":"ignore"}"#),
            ok_json(r#"{"ok":false,"plainLyrics":"ignore"}"#),
            ok_json(r#"{"error":"not found","plainLyrics":"ignore"}"#),
            ok_json(
                r#"{"metadata":{"title":"Never Gonna Give You Up (Live)","artist":"Rick Astley"},"plainLyrics":"Live line"}"#,
            ),
            ok_json(
                r#"{"metadata":{"title":"Completely Different Song","artist":"Rick Astley"},"plainLyrics":"Wrong song"}"#,
            ),
            ok_json(
                r#"{"metadata":{"title":"Never Gonna Give You Up","artist":"Unknown Singer"},"plainLyrics":"Wrong artist"}"#,
            ),
            ok_json(r#"{"syncedLyrics":"[05:00.00]Exceeds 213s + 30s tolerance"}"#),
        ]));

        let provider = LyricsPlusProvider::with_mirrors(http, ["https://lp.test"]);
        for _ in 0..7 {
            let p = provider.fetch_lyrics_payload(&track).unwrap();
            assert_eq!(p.kind, LyricsKind::None);
            assert_eq!(p.source, LyricsSource::None);
            assert!(p.lines.is_empty());
        }
    }

    #[test]
    fn mirror_failover_and_last_working_mirror_stickiness() {
        let track = youtube_track();
        let m1_calls = Arc::new(AtomicUsize::new(0));
        let m2_calls = Arc::new(AtomicUsize::new(0));
        let m1_calls_clone = Arc::clone(&m1_calls);
        let m2_calls_clone = Arc::clone(&m2_calls);

        let http = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", move |_| {
                    m1_calls_clone.fetch_add(1, Ordering::SeqCst);
                    status_response(502, vec![])
                })
                .route("https://m2.test", move |_| {
                    m2_calls_clone.fetch_add(1, Ordering::SeqCst);
                    ok_json(
                        r#"{"lyrics":[{"time":5000,"duration":2000,"text":"Sticky win","syllabus":[{"time":5000,"duration":1000,"text":"Sticky "},{"time":6000,"duration":1000,"text":"win"}]}]}"#,
                    )
                }),
        );

        let provider =
            LyricsPlusProvider::with_mirrors(http.clone(), ["https://m1.test", "https://m2.test"]);

        // First call probes both mirrors in parallel; m1 returns 502, m2 succeeds and becomes sticky
        let first = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(first.kind, LyricsKind::Enhanced);
        assert_eq!(first.lines[0].text, "Sticky win");
        assert_eq!(m1_calls.load(Ordering::SeqCst), 1);
        assert_eq!(m2_calls.load(Ordering::SeqCst), 1);

        // Second call tries sticky m2 directly without hitting m1
        let second = provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(second.kind, LyricsKind::Enhanced);
        assert_eq!(m1_calls.load(Ordering::SeqCst), 1);
        assert_eq!(m2_calls.load(Ordering::SeqCst), 2);
        assert_eq!(http.calls().len(), 3);

        // Now test sticky failover when previously healthy mirror starts failing
        let failover_m1_calls = Arc::new(AtomicUsize::new(0));
        let failover_m2_calls = Arc::new(AtomicUsize::new(0));
        let fm1 = Arc::clone(&failover_m1_calls);
        let fm2 = Arc::clone(&failover_m2_calls);
        let http_failover = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", move |_| {
                    let count = fm1.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        ok_json(r#"{"syncedLyrics":"[00:05.00]From m1"}"#)
                    } else {
                        status_response(500, vec![])
                    }
                })
                .route("https://m2.test", move |_| {
                    let count = fm2.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        status_response(503, vec![])
                    } else {
                        ok_json(r#"{"syncedLyrics":"[00:06.00]Recovered on m2"}"#)
                    }
                }),
        );
        let p_failover =
            LyricsPlusProvider::with_mirrors(http_failover, ["https://m1.test", "https://m2.test"]);
        assert_eq!(
            p_failover.fetch_lyrics_payload(&track).unwrap().lines[0].text,
            "From m1"
        );
        // m1 is sticky -> called first -> returns 500 -> fails over to m2!
        let recovered = p_failover.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(recovered.lines[0].text, "Recovered on m2");
        assert_eq!(failover_m1_calls.load(Ordering::SeqCst), 2);
        assert_eq!(failover_m2_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn maps_404_429_500_and_multi_mirror_error_precedence() {
        let track = youtube_track();

        // Single mirror: 404, 204, 429, 500, transport error, fetch_lyrics bridge
        let http_single = Arc::new(SequentialMockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            status_response(204, vec![]),
            status_response(429, vec![("Retry-After", "14")]),
            status_response(500, vec![]),
            Err(PlaybackError::NetworkUnavailable {
                detail: "dns error".to_string(),
                recoverable: true,
            }),
            status_response(404, vec![]),
        ]));
        let single = LyricsPlusProvider::with_mirrors(http_single, ["https://lp.test"]);
        assert_eq!(
            single.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(
            single.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(
            single.fetch_lyrics_payload(&track).unwrap_err(),
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(14_000),
                recoverable: true,
            }
        );
        assert!(matches!(
            single.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert!(matches!(
            single.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert!(matches!(
            single.fetch_lyrics(&track),
            Err(PlaybackError::LyricsUnavailable { .. })
        ));

        // Multi-mirror: 429 on m1 + 200 on m2 -> m2 succeeds without RateLimited
        let http_429_fallback = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", |_| {
                    status_response(429, vec![("Retry-After", "30")])
                })
                .route("https://m2.test", |_| {
                    ok_json(r#"{"syncedLyrics":"[00:03.00]Mirror 2 OK"}"#)
                }),
        );
        let p_ok = LyricsPlusProvider::with_mirrors(
            http_429_fallback,
            ["https://m1.test", "https://m2.test"],
        );
        let res = p_ok.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res.kind, LyricsKind::Synced);
        assert_eq!(res.lines[0].text, "Mirror 2 OK");

        // Multi-mirror: 429 on m1 + 404 on m2 -> None (not RateLimited, since m2 succeeded cleanly)
        let http_429_404 = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", |_| status_response(429, vec![]))
                .route("https://m2.test", |_| status_response(404, vec![])),
        );
        let p_none =
            LyricsPlusProvider::with_mirrors(http_429_404, ["https://m1.test", "https://m2.test"]);
        assert_eq!(
            p_none.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );

        // Multi-mirror: both 500 -> NetworkUnavailable; 429 + 500 -> RateLimited
        let http_both_500 = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", |_| status_response(500, vec![]))
                .route("https://m2.test", |_| status_response(503, vec![])),
        );
        let p_500 =
            LyricsPlusProvider::with_mirrors(http_both_500, ["https://m1.test", "https://m2.test"]);
        assert!(matches!(
            p_500.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));

        let http_429_500 = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", |_| status_response(503, vec![]))
                .route("https://m2.test", |_| {
                    status_response(429, vec![("Retry-After", "6")])
                }),
        );
        let p_429 =
            LyricsPlusProvider::with_mirrors(http_429_500, ["https://m1.test", "https://m2.test"]);
        assert!(matches!(
            p_429.fetch_lyrics_payload(&track),
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(6_000),
                ..
            })
        ));
    }

    #[test]
    fn handles_default_mirrors_empty_inputs_sticky_not_found_and_flexible_ms_deserialization() {
        let track = youtube_track();

        // 1. Default constructor uses LYRICS_PLUS_MIRRORS
        let default_http = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://lyricsplus.prjktla.my.id", |_| {
                    status_response(404, vec![])
                })
                .route("https://lyricsplus.binimum.org", |_| {
                    ok_json(
                        r#"{"isError":false,"ok":true,"error":null,"lyrics":[{"time":"10000","duration":2000.0,"text":"   "},{"time":12000.4,"duration":"1500","text":"Line level"}]}"#,
                    )
                }),
        );
        let default_provider = LyricsPlusProvider::new(default_http);
        let p_default = default_provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(p_default.kind, LyricsKind::Synced);
        assert_eq!(p_default.lines.len(), 1);
        assert_eq!(p_default.lines[0].start_ms, 12_000);
        assert_eq!(p_default.lines[0].end_ms, Some(13_500));

        // 2. Sticky mirror returning 404 fails over to the remaining mirror(s) instead of
        //    getting stuck, and recovers when mirror 1 has lyrics!
        let m1_calls = Arc::new(AtomicUsize::new(0));
        let m2_calls = Arc::new(AtomicUsize::new(0));
        let m1_c = Arc::clone(&m1_calls);
        let m2_c = Arc::clone(&m2_calls);
        let sticky_404_http = Arc::new(
            RoutingMockHttpClient::new()
                .route("https://m1.test", move |_| {
                    let count = m1_c.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        status_response(500, vec![])
                    } else if count == 1 {
                        ok_json(r#"{"syncedLyrics":"[00:05.00]Mirror 1 rescued 404"}"#)
                    } else {
                        status_response(500, vec![])
                    }
                })
                .route("https://m2.test", move |_| {
                    let count = m2_c.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        ok_json(r#"{"plainLyrics":"First hit"}"#)
                    } else if count == 1 {
                        status_response(404, vec![])
                    } else {
                        ok_json(r#"{"error":{"code":500}}"#)
                    }
                }),
        );
        let sticky_p = LyricsPlusProvider::with_mirrors(
            sticky_404_http,
            ["https://m1.test", "https://m2.test"],
        );
        assert_eq!(
            sticky_p.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::Plain
        );
        // Second call hits sticky m2 -> 404 -> fails over to m1 -> succeeds and makes m1 sticky!
        let rescued = sticky_p.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(rescued.kind, LyricsKind::Synced);
        assert_eq!(rescued.lines[0].text, "Mirror 1 rescued 404");
        assert_eq!(m1_calls.load(Ordering::SeqCst), 2);
        assert_eq!(m2_calls.load(Ordering::SeqCst), 2);
        // Third call hits sticky m1 -> 500 -> fails over to m2 (error envelope) -> None
        assert_eq!(
            sticky_p.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        assert_eq!(m1_calls.load(Ordering::SeqCst), 3);

        // 3. Collaboration progressive retry strips `&`/`con` and retries with primary artist
        let collab_http = Arc::new(SequentialMockHttpClient::with_responses(vec![
            status_response(404, vec![]),
            ok_json(
                r#"{"syncedLyrics":"[00:08.00]Smile karaoke rescue","metadata":{"title":"Smile","artist":"Martin Garrix"}}"#,
            ),
        ]));
        let collab_provider =
            LyricsPlusProvider::with_mirrors(collab_http.clone(), ["https://lp.test"]);
        let collab_track = Track {
            title: "Smile (con Carolina Liar)".to_string(),
            artist: "Martin Garrix & Carolina Liar".to_string(),
            duration_ms: 196_000,
            ..track.clone()
        };
        let collab_res = collab_provider.fetch_lyrics_payload(&collab_track).unwrap();
        assert_eq!(collab_res.kind, LyricsKind::Synced);
        assert_eq!(collab_res.lines[0].text, "Smile karaoke rescue");
        let collab_reqs = collab_http.recorded_requests();
        assert_eq!(collab_reqs.len(), 2);
        assert!(collab_reqs[1]
            .url
            .contains("title=Smile&artist=Martin%20Garrix"));
        assert!(!collab_reqs[1].url.contains("&id="));

        // 4. Empty mirrors & empty title skip HTTP
        let empty_http = Arc::new(SequentialMockHttpClient::with_responses(Vec::new()));
        let no_mirrors = LyricsPlusProvider::with_mirrors(empty_http.clone(), Vec::<&str>::new());
        assert_eq!(
            no_mirrors.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );
        let mut blank_track = track;
        blank_track.title = "   ".to_string();
        assert_eq!(
            LyricsPlusProvider::with_mirrors(empty_http.clone(), ["https://m1.test"])
                .fetch_lyrics_payload(&blank_track)
                .unwrap()
                .kind,
            LyricsKind::None
        );
        assert!(empty_http.recorded_requests().is_empty());
    }
}
