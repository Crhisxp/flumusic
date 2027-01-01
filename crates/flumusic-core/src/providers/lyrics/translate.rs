use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::types::{LyricsTransformMode, LyricsTransformResult, LyricsTransformStatus};
use crate::domain::{PlaybackError, ProviderId};
use crate::logging;
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;
use crate::storage::MetadataSyncProvider;

use super::lrclib::{percent_encode, LRCLIB_USER_AGENT};
use super::romanizer_local::romanize_lines_local;

/// Primary batch romanization/translation endpoint (Unison / Better Lyrics).
pub const UNISON_TRANSLATE_URL: &str = "https://unison.betterlyrics.org/translate";

/// Secondary free translation/romanization endpoint (Google Translate `gtx`).
pub const GOOGLE_TRANSLATE_GTX_URL: &str = "https://translate.googleapis.com/translate_a/single";

/// Rate-limit fallback endpoint (Google Translate `clients5` / `dict-chrome-ex`).
pub const GOOGLE_TRANSLATE_CLIENTS5_URL: &str = "https://clients5.google.com/translate_a/single";

/// Legacy Unicode Private Use Area delimiter kept public for compatibility and defensive parsing.
pub const PUA_LINE_DELIMITER: &str = "\u{E000}0001\u{E001}";

/// Default maximum lines sent per HTTP `POST` chunk (15–20 range).
pub const DEFAULT_CHUNK_MAX_LINES: usize = 18;

/// Default maximum Unicode character budget per HTTP `POST` chunk.
pub const DEFAULT_CHUNK_MAX_CHARS: usize = 1_200;

/// Default HTTP connect/read timeout (10 seconds) for translation requests.
pub const DEFAULT_TRANSLATE_TIMEOUT_MS: u64 = 10_000;

const DELIMITER_CLOSING_ALT: &str = "\u{E000}0001\u{E000}";
const FORM_URLENCODED_CONTENT_TYPE: &str = "application/x-www-form-urlencoded; charset=utf-8";
const GOOGLE_ROMANIZE_TARGET_LANG: &str = "en";

#[derive(Serialize)]
struct UnisonTranslateRequest<'a> {
    lines: &'a [String],
    to: &'a str,
}

#[derive(Deserialize)]
struct UnisonTranslateResponse {
    romanization: Option<Vec<String>>,
    translation: Option<Vec<String>>,
    #[serde(rename = "detectedLang")]
    detected_lang: Option<String>,
    #[serde(rename = "needsTranslation")]
    needs_translation: Option<bool>,
}

/// Returns `true` when `line` is empty or contains only punctuation, whitespace, or
/// instrumental pause markers (such as `•••`, `...`, `♪`, `♫`, `—`) that should be
/// skipped during remote translation/romanization and re-injected as `""` 1:1.
pub fn is_skippable_lyric_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || !trimmed.chars().any(char::is_alphanumeric)
}

/// Returns `true` when at least one alphabetic character in `lines` is outside
/// the Latin script (used to short-circuit romanization without network calls).
pub fn has_non_latin_letters(lines: &[String]) -> bool {
    lines.iter().any(|line| line_has_non_latin(line))
}

fn line_has_non_latin(line: &str) -> bool {
    line.chars()
        .any(|ch| ch.is_alphabetic() && !is_latin_letter(ch))
}

fn is_latin_letter(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0041..=0x005A
            | 0x0061..=0x007A
            | 0x00C0..=0x024F
            | 0x1E00..=0x1EFF
            | 0x2C60..=0x2C7F
    )
}

/// Computes a deterministic 64-bit FNV-1a hex fingerprint of `lines` for cache invalidation.
pub fn hash_lyrics_lines(lines: &[String]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for line in lines {
        for byte in line.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn mode_key(mode: LyricsTransformMode) -> &'static str {
    match mode {
        LyricsTransformMode::Romanize => "romanize",
        LyricsTransformMode::Translate => "translate",
    }
}

fn system_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn sanitize_single_line(line: &str) -> String {
    line.replace(['\r', '\n'], " ").trim().to_string()
}

fn lang_matches(detected: &str, target: &str) -> bool {
    let d = detected.trim().to_ascii_lowercase();
    let t = target.trim().to_ascii_lowercase();
    if d.is_empty() || t.is_empty() {
        return false;
    }
    if d == t {
        return true;
    }
    let d_base = d.split(['-', '_']).next().unwrap_or("");
    let t_base = t.split(['-', '_']).next().unwrap_or("");
    !d_base.is_empty() && d_base == t_base
}

struct PreparedLines {
    original_len: usize,
    unique_lines: Vec<String>,
    occurrences: Vec<Vec<usize>>,
}

impl PreparedLines {
    fn from_lines(lines: &[String], mode: LyricsTransformMode) -> Self {
        let mut unique_lines = Vec::new();
        let mut occurrences: Vec<Vec<usize>> = Vec::new();
        let mut dedup_index: HashMap<String, usize> = HashMap::new();

        for (idx, raw) in lines.iter().enumerate() {
            if is_skippable_lyric_line(raw) {
                continue;
            }
            // In Romanize mode, skip purely Latin lines inside mixed-language songs
            // (e.g. English hooks inside J-Pop/K-Pop) so Google `dt=rm` never returns
            // empty transliteration for Latin-only batches and stacked UI avoids duplicates.
            if mode == LyricsTransformMode::Romanize && !line_has_non_latin(raw) {
                continue;
            }
            let clean = sanitize_single_line(raw);
            if clean.is_empty() {
                continue;
            }
            if let Some(&u_idx) = dedup_index.get(&clean) {
                occurrences[u_idx].push(idx);
            } else {
                let u_idx = unique_lines.len();
                dedup_index.insert(clean.clone(), u_idx);
                unique_lines.push(clean);
                occurrences.push(vec![idx]);
            }
        }

        Self {
            original_len: lines.len(),
            unique_lines,
            occurrences,
        }
    }

    fn reconstruct(&self, unique_outputs: &[String]) -> Vec<String> {
        let mut reconstructed = vec![String::new(); self.original_len];
        for (u_idx, text) in unique_outputs.iter().enumerate() {
            if let Some(indices) = self.occurrences.get(u_idx) {
                for &orig_idx in indices {
                    reconstructed[orig_idx] = text.clone();
                }
            }
        }
        reconstructed
    }
}

fn build_chunks(lines: &[String], max_lines: usize, max_chars: usize) -> Vec<Vec<String>> {
    let limit_lines = max_lines.max(1);
    let limit_chars = max_chars.max(1);
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_chars = 0usize;

    for line in lines {
        let line_chars = line.chars().count();
        let added_chars = if current.is_empty() {
            line_chars
        } else {
            line_chars.saturating_add(1) // '\n' separator
        };
        if !current.is_empty()
            && (current.len() >= limit_lines
                || current_chars.saturating_add(added_chars) > limit_chars)
        {
            chunks.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        if !current.is_empty() {
            current_chars = current_chars.saturating_add(1);
        }
        current_chars = current_chars.saturating_add(line_chars);
        current.push(line.clone());
    }

    if !current.is_empty() {
        chunks.push(current);
    }

    chunks
}

enum ChunkAttempt {
    Ready {
        lines: Vec<String>,
        detected_lang: Option<String>,
    },
    SameLanguage {
        detected_lang: Option<String>,
    },
    RateLimited(PlaybackError),
    Failed,
}

#[derive(Clone, Copy)]
enum GoogleEndpoint {
    Gtx,
    Clients5,
}

impl GoogleEndpoint {
    fn provider_name(self) -> &'static str {
        match self {
            GoogleEndpoint::Gtx => "google_gtx",
            GoogleEndpoint::Clients5 => "google_clients5",
        }
    }

    fn client_param(self) -> &'static str {
        match self {
            GoogleEndpoint::Gtx => "gtx",
            GoogleEndpoint::Clients5 => "dict-chrome-ex",
        }
    }
}

/// Translates and romanizes lyrics lines using chunked `POST` requests across
/// Unison (primary), Google Translate `gtx`, Google Translate `clients5`, a
/// deterministic offline romanizer fallback (Hangul, Hiragana/Katakana, Cyrillic,
/// Greek), and SQLite 28-day caching.
pub struct LyricsTranslator {
    http: Arc<dyn HttpClient>,
    cache: Option<Arc<dyn MetadataSyncProvider>>,
    unison_url: String,
    google_gtx_url: String,
    google_clients5_url: String,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl LyricsTranslator {
    /// Creates a [`LyricsTranslator`] with production endpoints and optional SQLite cache.
    pub fn new(http: Arc<dyn HttpClient>, cache: Option<Arc<dyn MetadataSyncProvider>>) -> Self {
        Self::with_endpoints(
            http,
            cache,
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            Arc::new(system_epoch_ms),
        )
    }

    /// Creates a [`LyricsTranslator`] with custom endpoints and clock (useful in tests).
    pub fn with_endpoints(
        http: Arc<dyn HttpClient>,
        cache: Option<Arc<dyn MetadataSyncProvider>>,
        unison_url: impl Into<String>,
        google_gtx_url: impl Into<String>,
        google_clients5_url: impl Into<String>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            http,
            cache,
            unison_url: unison_url.into(),
            google_gtx_url: google_gtx_url.into(),
            google_clients5_url: google_clients5_url.into(),
            clock,
        }
    }

    /// Romanizes `lines` if they contain non-Latin letters.
    pub fn romanize(
        &self,
        canonical_key: &str,
        lines: &[String],
    ) -> Result<LyricsTransformResult, PlaybackError> {
        self.transform(canonical_key, lines, LyricsTransformMode::Romanize, "latn")
    }

    /// Translates `lines` into `target_lang` (ISO code such as `"es"` or `"en"`).
    pub fn translate(
        &self,
        canonical_key: &str,
        lines: &[String],
        target_lang: &str,
    ) -> Result<LyricsTransformResult, PlaybackError> {
        self.transform(
            canonical_key,
            lines,
            LyricsTransformMode::Translate,
            target_lang,
        )
    }

    /// Runs romanization or translation with cache lookup, chunked `POST` multi-tier
    /// cascade, and deterministic offline romanization fallback.
    pub fn transform(
        &self,
        canonical_key: &str,
        lines: &[String],
        mode: LyricsTransformMode,
        target_lang: &str,
    ) -> Result<LyricsTransformResult, PlaybackError> {
        // Reserve `"latn"` strictly for internal SQLite cache keys & result metadata;
        // HTTP calls always send a valid ISO language code (`"en"` for Romanize).
        let cache_target = if mode == LyricsTransformMode::Romanize {
            "latn".to_string()
        } else {
            let trimmed = target_lang.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                "en".to_string()
            } else {
                trimmed
            }
        };
        let http_target = if mode == LyricsTransformMode::Romanize {
            GOOGLE_ROMANIZE_TARGET_LANG
        } else {
            cache_target.as_str()
        };

        if lines.is_empty() || lines.iter().all(|l| is_skippable_lyric_line(l)) {
            return Ok(LyricsTransformResult {
                mode,
                status: LyricsTransformStatus::Unavailable,
                target_lang: cache_target,
                detected_lang: None,
                lines: Vec::new(),
            });
        }

        if mode == LyricsTransformMode::Romanize && !has_non_latin_letters(lines) {
            return Ok(LyricsTransformResult {
                mode,
                status: LyricsTransformStatus::AlreadyRomanized,
                target_lang: cache_target,
                detected_lang: Some("latn".to_string()),
                lines: Vec::new(),
            });
        }

        let lines_hash = hash_lyrics_lines(lines);
        let now_ms = (self.clock)();
        let mode_str = mode_key(mode);

        if let Some(cache) = &self.cache {
            if let Ok(Some((lines_json, detected_lang))) = cache.load_lyrics_translation_cache(
                canonical_key,
                mode_str,
                &cache_target,
                &lines_hash,
                now_ms,
            ) {
                if let Ok(cached_lines) = serde_json::from_str::<Vec<String>>(&lines_json) {
                    if cached_lines.len() == lines.len() {
                        return Ok(LyricsTransformResult {
                            mode,
                            status: LyricsTransformStatus::Ready,
                            target_lang: cache_target,
                            detected_lang,
                            lines: cached_lines,
                        });
                    }
                }
            }
        }

        let prepared = PreparedLines::from_lines(lines, mode);
        if prepared.unique_lines.is_empty() {
            return Ok(LyricsTransformResult {
                mode,
                status: if mode == LyricsTransformMode::Romanize {
                    LyricsTransformStatus::AlreadyRomanized
                } else {
                    LyricsTransformStatus::Unavailable
                },
                target_lang: cache_target,
                detected_lang: None,
                lines: Vec::new(),
            });
        }

        let chunks = build_chunks(
            &prepared.unique_lines,
            DEFAULT_CHUNK_MAX_LINES,
            DEFAULT_CHUNK_MAX_CHARS,
        );

        let mut unique_outputs: Vec<String> = Vec::with_capacity(prepared.unique_lines.len());
        let mut detected_lang: Option<String> = None;
        let mut all_same_language = mode == LyricsTransformMode::Translate;
        let mut unison_healthy = true;
        let mut gtx_rate_limited = false;
        let mut last_rate_limit: Option<PlaybackError> = None;
        let mut remote_failed = false;

        for (chunk_idx, chunk) in chunks.iter().enumerate() {
            let mut chunk_resolved = false;

            // Tier 1: Unison JSON POST per chunk
            if unison_healthy {
                match self.try_unison_chunk(chunk, chunk_idx, mode, http_target) {
                    ChunkAttempt::Ready {
                        lines: out_chunk,
                        detected_lang: lang,
                    } => {
                        if detected_lang.is_none() {
                            detected_lang = lang;
                        }
                        all_same_language = false;
                        unique_outputs.extend(out_chunk);
                        chunk_resolved = true;
                    }
                    ChunkAttempt::SameLanguage {
                        detected_lang: lang,
                    } => {
                        if detected_lang.is_none() {
                            detected_lang = lang;
                        }
                        unique_outputs.extend(chunk.iter().cloned());
                        chunk_resolved = true;
                    }
                    ChunkAttempt::RateLimited(err) => {
                        unison_healthy = false;
                        last_rate_limit = Some(err);
                    }
                    ChunkAttempt::Failed => {
                        unison_healthy = false;
                    }
                }
            }

            if chunk_resolved {
                continue;
            }

            // Tier 2: Google Translate `gtx` POST (application/x-www-form-urlencoded)
            if !gtx_rate_limited {
                match self.try_google_chunk_with_rescue(
                    GoogleEndpoint::Gtx,
                    chunk,
                    chunk_idx,
                    mode,
                    http_target,
                ) {
                    ChunkAttempt::Ready {
                        lines: out_chunk,
                        detected_lang: lang,
                    } => {
                        if detected_lang.is_none() {
                            detected_lang = lang;
                        }
                        all_same_language = false;
                        unique_outputs.extend(out_chunk);
                        chunk_resolved = true;
                    }
                    ChunkAttempt::SameLanguage {
                        detected_lang: lang,
                    } => {
                        if detected_lang.is_none() {
                            detected_lang = lang;
                        }
                        unique_outputs.extend(chunk.iter().cloned());
                        chunk_resolved = true;
                    }
                    ChunkAttempt::RateLimited(err) => {
                        gtx_rate_limited = true;
                        last_rate_limit = Some(err);
                    }
                    ChunkAttempt::Failed => {}
                }
            }

            if chunk_resolved {
                continue;
            }

            // Tier 3: Google Translate `clients5` (`dict-chrome-ex`) POST
            match self.try_google_chunk_with_rescue(
                GoogleEndpoint::Clients5,
                chunk,
                chunk_idx,
                mode,
                http_target,
            ) {
                ChunkAttempt::Ready {
                    lines: out_chunk,
                    detected_lang: lang,
                } => {
                    if detected_lang.is_none() {
                        detected_lang = lang;
                    }
                    all_same_language = false;
                    unique_outputs.extend(out_chunk);
                    chunk_resolved = true;
                }
                ChunkAttempt::SameLanguage {
                    detected_lang: lang,
                } => {
                    if detected_lang.is_none() {
                        detected_lang = lang;
                    }
                    unique_outputs.extend(chunk.iter().cloned());
                    chunk_resolved = true;
                }
                ChunkAttempt::RateLimited(err) => {
                    last_rate_limit = Some(err);
                }
                ChunkAttempt::Failed => {}
            }

            if !chunk_resolved {
                remote_failed = true;
                break;
            }
        }

        if !remote_failed && unique_outputs.len() == prepared.unique_lines.len() {
            if mode == LyricsTransformMode::Translate && all_same_language {
                return Ok(LyricsTransformResult {
                    mode,
                    status: LyricsTransformStatus::SameLanguage,
                    target_lang: cache_target,
                    detected_lang,
                    lines: Vec::new(),
                });
            }

            let reconstructed = prepared.reconstruct(&unique_outputs);
            self.store_cache(
                canonical_key,
                mode_str,
                &cache_target,
                &lines_hash,
                &reconstructed,
                detected_lang.as_deref(),
                now_ms,
            );
            logging::info(&format!(
                "lyrics_transform mode={mode_str} target={cache_target} status=ready chunks={} lines={}",
                chunks.len(),
                lines.len()
            ));
            return Ok(LyricsTransformResult {
                mode,
                status: LyricsTransformStatus::Ready,
                target_lang: cache_target,
                detected_lang,
                lines: reconstructed,
            });
        }

        // Tier 4 (Romanize only): deterministic offline romanizer (Hangul, Kana, Cyrillic, Greek)
        if mode == LyricsTransformMode::Romanize {
            if let Some(local) = romanize_lines_local(lines) {
                logging::warn(&format!(
                    "lyrics_transform provider=local_romanizer mode=romanize complete={} detected={:?} reason=remote_providers_failed",
                    local.is_complete,
                    local.detected_lang
                ));
                if local.is_complete {
                    self.store_cache(
                        canonical_key,
                        mode_str,
                        &cache_target,
                        &lines_hash,
                        &local.lines,
                        local.detected_lang.as_deref(),
                        now_ms,
                    );
                }
                return Ok(LyricsTransformResult {
                    mode,
                    status: LyricsTransformStatus::Ready,
                    target_lang: cache_target,
                    detected_lang: local.detected_lang,
                    lines: local.lines,
                });
            }
        }

        if let Some(err) = last_rate_limit {
            return Err(err);
        }

        logging::warn(&format!(
            "lyrics_transform mode={mode_str} target={cache_target} status=unavailable chunks={} reason=all_providers_failed",
            chunks.len()
        ));
        Ok(LyricsTransformResult {
            mode,
            status: LyricsTransformStatus::Unavailable,
            target_lang: cache_target,
            detected_lang: None,
            lines: Vec::new(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn store_cache(
        &self,
        canonical_key: &str,
        mode_str: &str,
        target_lang: &str,
        lines_hash: &str,
        lines: &[String],
        detected_lang: Option<&str>,
        now_ms: u64,
    ) {
        if let Some(cache) = &self.cache {
            if let Ok(json) = serde_json::to_string(lines) {
                let _ = cache.save_lyrics_translation_cache(
                    canonical_key,
                    mode_str,
                    target_lang,
                    lines_hash,
                    &json,
                    detected_lang,
                    now_ms,
                );
            }
        }
    }

    fn try_unison_chunk(
        &self,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        http_target: &str,
    ) -> ChunkAttempt {
        let mode_str = mode_key(mode);
        let payload = UnisonTranslateRequest {
            lines: chunk,
            to: http_target,
        };
        let Ok(body) = serde_json::to_string(&payload) else {
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=0 reason=serialize_failed"
            ));
            return ChunkAttempt::Failed;
        };
        let request = HttpRequest::post(&self.unison_url, body)
            .with_header("Content-Type", "application/json")
            .with_header("User-Agent", LRCLIB_USER_AGENT)
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let response = match self.http.send(&request) {
            Ok(resp) => resp,
            Err(err) => {
                logging::warn(&format!(
                    "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=0 reason=transport_error variant={}",
                    logging::playback_error_variant(&err)
                ));
                return ChunkAttempt::Failed;
            }
        };

        if response.status == 429 {
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=429 reason=rate_limited"
            ));
            return ChunkAttempt::RateLimited(rate_limit_error(&response));
        }

        if response.status != 200 {
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status={} reason=non_200_status",
                response.status
            ));
            return ChunkAttempt::Failed;
        }

        let parsed: UnisonTranslateResponse = match serde_json::from_str(&response.body) {
            Ok(p) => p,
            Err(_) => {
                logging::warn(&format!(
                    "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=200 reason=invalid_json"
                ));
                return ChunkAttempt::Failed;
            }
        };

        if mode == LyricsTransformMode::Translate && parsed.needs_translation == Some(false) {
            return ChunkAttempt::SameLanguage {
                detected_lang: parsed.detected_lang,
            };
        }

        let extracted = match mode {
            LyricsTransformMode::Romanize => parsed.romanization,
            LyricsTransformMode::Translate => parsed.translation,
        };
        let Some(lines) = extracted else {
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=200 reason=missing_field"
            ));
            return ChunkAttempt::Failed;
        };

        if lines.len() != chunk.len() {
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=200 expected={} got={} reason=line_count_mismatch",
                chunk.len(),
                lines.len()
            ));
            return ChunkAttempt::Failed;
        }

        if mode == LyricsTransformMode::Translate
            && parsed
                .detected_lang
                .as_deref()
                .is_some_and(|d| lang_matches(d, http_target))
        {
            return ChunkAttempt::SameLanguage {
                detected_lang: parsed.detected_lang,
            };
        }

        ChunkAttempt::Ready {
            lines: lines.into_iter().map(|s| s.trim().to_string()).collect(),
            detected_lang: parsed.detected_lang,
        }
    }

    fn try_google_chunk_with_rescue(
        &self,
        endpoint: GoogleEndpoint,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        http_target: &str,
    ) -> ChunkAttempt {
        match self.try_google_chunk_once(endpoint, chunk, chunk_idx, mode, http_target) {
            GoogleSingleOutcome::Attempt(attempt) => attempt,
            GoogleSingleOutcome::CountMismatch { got } => {
                let provider = endpoint.provider_name();
                let mode_str = mode_key(mode);
                logging::warn(&format!(
                    "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} status=200 expected={} got={got} reason=line_count_mismatch_rescuing",
                    chunk.len()
                ));
                if chunk.len() <= 1 {
                    return ChunkAttempt::Failed;
                }
                let mid = chunk.len() / 2;
                let left = self.try_google_chunk_with_rescue(
                    endpoint,
                    &chunk[..mid],
                    chunk_idx,
                    mode,
                    http_target,
                );
                let right = self.try_google_chunk_with_rescue(
                    endpoint,
                    &chunk[mid..],
                    chunk_idx,
                    mode,
                    http_target,
                );
                merge_subchunk_attempts(left, right, &chunk[..mid], &chunk[mid..])
            }
        }
    }

    fn try_google_chunk_once(
        &self,
        endpoint: GoogleEndpoint,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        http_target: &str,
    ) -> GoogleSingleOutcome {
        let provider = endpoint.provider_name();
        let mode_str = mode_key(mode);
        let base_url = match endpoint {
            GoogleEndpoint::Gtx => &self.google_gtx_url,
            GoogleEndpoint::Clients5 => &self.google_clients5_url,
        };
        let dt_params = match mode {
            LyricsTransformMode::Romanize => "dt=t&dt=rm",
            LyricsTransformMode::Translate => "dt=t",
        };
        let url = format!(
            "{}?client={}&sl=auto&tl={}&{}",
            base_url,
            endpoint.client_param(),
            percent_encode(http_target),
            dt_params,
        );
        let joined = chunk.join("\n");
        let form_body = format!("q={}", percent_encode(&joined));
        let request = HttpRequest::post(url, form_body)
            .with_header("Content-Type", FORM_URLENCODED_CONTENT_TYPE)
            .with_header("User-Agent", LRCLIB_USER_AGENT)
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let response = match self.http.send(&request) {
            Ok(resp) => resp,
            Err(err) => {
                logging::warn(&format!(
                    "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} status=0 reason=transport_error variant={}",
                    logging::playback_error_variant(&err)
                ));
                return GoogleSingleOutcome::Attempt(ChunkAttempt::Failed);
            }
        };

        if response.status == 429 {
            logging::warn(&format!(
                "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} status=429 reason=rate_limited"
            ));
            return GoogleSingleOutcome::Attempt(ChunkAttempt::RateLimited(rate_limit_error(
                &response,
            )));
        }

        if response.status != 200 {
            logging::warn(&format!(
                "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} status={} reason=non_200_status",
                response.status
            ));
            return GoogleSingleOutcome::Attempt(ChunkAttempt::Failed);
        }

        match parse_google_chunk_response(&response.body, chunk.len(), mode, http_target) {
            GoogleParseOutcome::Ready {
                lines,
                detected_lang,
            } => GoogleSingleOutcome::Attempt(ChunkAttempt::Ready {
                lines,
                detected_lang,
            }),
            GoogleParseOutcome::SameLanguage { detected_lang } => {
                GoogleSingleOutcome::Attempt(ChunkAttempt::SameLanguage { detected_lang })
            }
            GoogleParseOutcome::CountMismatch { got } => GoogleSingleOutcome::CountMismatch { got },
            GoogleParseOutcome::Malformed(reason) => {
                logging::warn(&format!(
                    "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} status=200 reason={reason}"
                ));
                GoogleSingleOutcome::Attempt(ChunkAttempt::Failed)
            }
        }
    }
}

fn merge_subchunk_attempts(
    left: ChunkAttempt,
    right: ChunkAttempt,
    left_orig: &[String],
    right_orig: &[String],
) -> ChunkAttempt {
    match (left, right) {
        (
            ChunkAttempt::Ready {
                mut lines,
                detected_lang: l_lang,
            },
            ChunkAttempt::Ready {
                lines: r_lines,
                detected_lang: r_lang,
            },
        ) => {
            lines.extend(r_lines);
            ChunkAttempt::Ready {
                lines,
                detected_lang: l_lang.or(r_lang),
            }
        }
        (
            ChunkAttempt::SameLanguage {
                detected_lang: l_lang,
            },
            ChunkAttempt::SameLanguage {
                detected_lang: r_lang,
            },
        ) => ChunkAttempt::SameLanguage {
            detected_lang: l_lang.or(r_lang),
        },
        (
            ChunkAttempt::Ready {
                mut lines,
                detected_lang: l_lang,
            },
            ChunkAttempt::SameLanguage {
                detected_lang: r_lang,
            },
        ) => {
            lines.extend(right_orig.iter().cloned());
            ChunkAttempt::Ready {
                lines,
                detected_lang: l_lang.or(r_lang),
            }
        }
        (
            ChunkAttempt::SameLanguage {
                detected_lang: l_lang,
            },
            ChunkAttempt::Ready {
                lines: r_lines,
                detected_lang: r_lang,
            },
        ) => {
            let mut combined = left_orig.to_vec();
            combined.extend(r_lines);
            ChunkAttempt::Ready {
                lines: combined,
                detected_lang: l_lang.or(r_lang),
            }
        }
        (ChunkAttempt::RateLimited(err), _) | (_, ChunkAttempt::RateLimited(err)) => {
            ChunkAttempt::RateLimited(err)
        }
        _ => ChunkAttempt::Failed,
    }
}

enum GoogleSingleOutcome {
    Attempt(ChunkAttempt),
    CountMismatch { got: usize },
}

enum GoogleParseOutcome {
    Ready {
        lines: Vec<String>,
        detected_lang: Option<String>,
    },
    SameLanguage {
        detected_lang: Option<String>,
    },
    CountMismatch {
        got: usize,
    },
    Malformed(&'static str),
}

fn rate_limit_error(response: &HttpResponse) -> PlaybackError {
    PlaybackError::RateLimited {
        provider: ProviderId::YouTube,
        retry_after_ms: parse_retry_after_ms(response),
        recoverable: true,
    }
}

fn parse_google_chunk_response(
    body: &str,
    expected_len: usize,
    mode: LyricsTransformMode,
    http_target: &str,
) -> GoogleParseOutcome {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return GoogleParseOutcome::Malformed("invalid_json");
    };
    let Some(segments) = root.get(0).and_then(Value::as_array) else {
        return GoogleParseOutcome::Malformed("missing_segments_array");
    };
    let detected_lang = root.get(2).and_then(Value::as_str).map(str::to_string);

    let mut combined = String::new();
    for seg in segments {
        let piece = match mode {
            LyricsTransformMode::Translate => seg.get(0).and_then(Value::as_str),
            LyricsTransformMode::Romanize => seg.get(3).and_then(Value::as_str),
        };
        if let Some(text) = piece {
            combined.push_str(text);
        }
    }

    if combined.trim().is_empty() {
        return GoogleParseOutcome::Malformed("empty_output");
    }

    let normalized = combined
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace(DELIMITER_CLOSING_ALT, "\n")
        .replace(PUA_LINE_DELIMITER, "\n");

    if expected_len == 1 {
        let single = normalized
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if single.is_empty() {
            return GoogleParseOutcome::Malformed("empty_single_line");
        }
        if mode == LyricsTransformMode::Translate
            && detected_lang
                .as_deref()
                .is_some_and(|d| lang_matches(d, http_target))
        {
            return GoogleParseOutcome::SameLanguage { detected_lang };
        }
        return GoogleParseOutcome::Ready {
            lines: vec![single],
            detected_lang,
        };
    }

    let mut parts: Vec<String> = normalized
        .split('\n')
        .map(|s| s.trim().to_string())
        .collect();

    // Google occasionally appends a trailing newline after the last line.
    if parts.len() == expected_len + 1 && parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    // Or drops empty separator lines if a leading newline was emitted.
    if parts.len() == expected_len + 1 && parts.first().is_some_and(|s| s.is_empty()) {
        parts.remove(0);
    }

    if parts.len() != expected_len {
        return GoogleParseOutcome::CountMismatch { got: parts.len() };
    }

    if mode == LyricsTransformMode::Translate
        && detected_lang
            .as_deref()
            .is_some_and(|d| lang_matches(d, http_target))
    {
        return GoogleParseOutcome::SameLanguage { detected_lang };
    }

    GoogleParseOutcome::Ready {
        lines: parts,
        detected_lang,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use crate::logging::{capture_logs, LogLevel};
    use crate::providers::http::HttpMethod;
    use crate::storage::SqliteMetadataStore;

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

    fn svec(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    fn ok_json(body: String) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body,
        })
    }

    fn status_resp(status: u16) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status,
            headers: Vec::new(),
            body: String::new(),
        })
    }

    #[test]
    fn non_latin_guard_skippable_detector_and_hash_behave_deterministically() {
        assert!(!has_non_latin_letters(&svec(&[
            "Hello world",
            "Café naïve résumé",
            "123 !? ♪"
        ])));
        assert!(has_non_latin_letters(&svec(&["こんにちは世界"])));
        assert!(has_non_latin_letters(&svec(&["안녕하세요"])));
        assert!(has_non_latin_letters(&svec(&["Привет"])));
        assert!(has_non_latin_letters(&svec(&["مرحبا"])));

        assert!(is_skippable_lyric_line(""));
        assert!(is_skippable_lyric_line("   "));
        assert!(is_skippable_lyric_line("•••"));
        assert!(is_skippable_lyric_line("• • •"));
        assert!(is_skippable_lyric_line("..."));
        assert!(is_skippable_lyric_line("♪ ♫"));
        assert!(!is_skippable_lyric_line("(Ooh)"));
        assert!(!is_skippable_lyric_line("新時代"));

        let h1 = hash_lyrics_lines(&svec(&["a", "b"]));
        let h2 = hash_lyrics_lines(&svec(&["a", "b"]));
        let h3 = hash_lyrics_lines(&svec(&["b", "a"]));
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn romanize_short_circuits_latin_and_skippable_without_http() {
        let http = Arc::new(MockHttp::new(vec![]));
        let translator = LyricsTranslator::new(http.clone(), None);

        let res = translator.romanize("k", &svec(&["Just English"])).unwrap();
        assert_eq!(res.status, LyricsTransformStatus::AlreadyRomanized);
        assert!(res.lines.is_empty());
        assert!(http.requests.lock().unwrap().is_empty());

        let empty = translator
            .translate("k", &svec(&["   ", "•••", "♪"]), "es")
            .unwrap();
        assert_eq!(empty.status, LyricsTransformStatus::Unavailable);
        assert!(http.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn unison_returns_translation_romanization_same_language_and_never_sends_tl_latn() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let now = Arc::new(AtomicU64::new(10_000));
        let now_clone = Arc::clone(&now);
        let http = Arc::new(MockHttp::new(vec![
            ok_json(
                serde_json::json!({
                    "translation": ["Hola", "Mundo"],
                    "detectedLang": "en",
                    "needsTranslation": true
                })
                .to_string(),
            ),
            ok_json(
                serde_json::json!({
                    "romanization": ["Konnichiwa", "Sekai"],
                    "detectedLang": "ja"
                })
                .to_string(),
            ),
            ok_json(
                serde_json::json!({
                    "detectedLang": "es",
                    "needsTranslation": false
                })
                .to_string(),
            ),
        ]));

        let translator = LyricsTranslator::with_endpoints(
            http.clone(),
            Some(store),
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            Arc::new(move || now_clone.load(Ordering::Relaxed)),
        );

        let lines = svec(&["Hello", "World"]);
        let t1 = translator.translate("key::1", &lines, "es").unwrap();
        assert_eq!(t1.status, LyricsTransformStatus::Ready);
        assert_eq!(t1.lines, svec(&["Hola", "Mundo"]));
        assert_eq!(t1.detected_lang.as_deref(), Some("en"));

        // Second call hits SQLite cache without sending HTTP
        let t2 = translator.translate("key::1", &lines, "es").unwrap();
        assert_eq!(t2, t1);
        assert_eq!(http.requests.lock().unwrap().len(), 1);

        // Romanize non-Latin lines via Unison -> must send `to: "en"`, NEVER `to: "latn"`
        let ja_lines = svec(&["こんにちは", "世界"]);
        let r1 = translator.romanize("key::2", &ja_lines).unwrap();
        assert_eq!(r1.status, LyricsTransformStatus::Ready);
        assert_eq!(r1.lines, svec(&["Konnichiwa", "Sekai"]));
        {
            let reqs = http.requests.lock().unwrap();
            let unison_rom_body = reqs[1].body.as_deref().unwrap_or("");
            assert!(unison_rom_body.contains("\"to\":\"en\""));
            assert!(!unison_rom_body.contains("latn"));
        }

        // needsTranslation: false -> SameLanguage
        let same = translator
            .translate("key::3", &svec(&["Hola ya"]), "es")
            .unwrap();
        assert_eq!(same.status, LyricsTransformStatus::SameLanguage);
        assert_eq!(same.detected_lang.as_deref(), Some("es"));
    }

    #[test]
    fn google_romanize_japanese_chunks_via_post_with_dt_rm_skips_pauses_and_never_uses_tl_latn() {
        // 60+ lines Japanese song ("新時代"-like) with pauses `•••`, repeated choruses, and English hook
        let mut song_lines = Vec::new();
        for idx in 0..40 {
            song_lines.push(format!("新時代はこの未来だ {idx}"));
            if idx % 8 == 0 {
                song_lines.push("•••".to_string());
            }
            if idx % 10 == 0 {
                song_lines.push("New Genesis".to_string());
            }
        }
        // Repeated chorus lines (should be deduplicated before chunking)
        song_lines.push("新時代はこの未来だ 0".to_string());
        song_lines.push("".to_string());
        song_lines.push("新時代はこの未来だ 1".to_string());

        // 40 unique Japanese lines -> 3 chunks (18 + 18 + 4)
        let chunk0_rom = (0..18)
            .map(|i| format!("Shinjidai wa kono mirai da {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunk1_rom = (18..36)
            .map(|i| format!("Shinjidai wa kono mirai da {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunk2_rom = (36..40)
            .map(|i| format!("Shinjidai wa kono mirai da {i}"))
            .collect::<Vec<_>>()
            .join("\n");

        // Unison fails on chunk 0 -> switches to Google gtx POST for all 3 chunks
        let http = Arc::new(MockHttp::new(vec![
            status_resp(503),
            ok_json(
                serde_json::json!([
                    [
                        ["New era...", "新時代...", null, null],
                        [null, null, null, chunk0_rom]
                    ],
                    null,
                    "ja"
                ])
                .to_string(),
            ),
            ok_json(
                serde_json::json!([
                    [
                        ["New era...", "新時代...", null, null],
                        [null, null, null, chunk1_rom]
                    ],
                    null,
                    "ja"
                ])
                .to_string(),
            ),
            ok_json(
                serde_json::json!([
                    [
                        ["New era...", "新時代...", null, null],
                        [null, null, null, chunk2_rom]
                    ],
                    null,
                    "ja"
                ])
                .to_string(),
            ),
        ]));

        let translator = LyricsTranslator::new(http.clone(), None);
        let (res, logs) = capture_logs(|| translator.romanize("ado::shinjidai", &song_lines));
        let res = res.unwrap();

        assert_eq!(res.status, LyricsTransformStatus::Ready);
        assert_eq!(res.detected_lang.as_deref(), Some("ja"));
        assert_eq!(res.lines.len(), song_lines.len());

        // Verify 1:1 reconstruction including pauses, English lines, and deduplicated choruses
        assert_eq!(res.lines[0], "Shinjidai wa kono mirai da 0");
        assert_eq!(res.lines[1], ""); // "•••" pause re-injected as empty
        assert_eq!(res.lines[2], ""); // "New Genesis" already Latin
        assert_eq!(
            res.lines[song_lines.len() - 3],
            "Shinjidai wa kono mirai da 0"
        );
        assert_eq!(res.lines[song_lines.len() - 2], "");
        assert_eq!(
            res.lines[song_lines.len() - 1],
            "Shinjidai wa kono mirai da 1"
        );

        // Verify HTTP requests: 1 Unison POST + 3 Google gtx POST with form-urlencoded & dt=t&dt=rm
        let reqs = http.requests.lock().unwrap();
        assert_eq!(reqs.len(), 4);
        for gtx_req in &reqs[1..] {
            assert_eq!(gtx_req.method, HttpMethod::Post);
            assert!(gtx_req.url.contains("client=gtx"));
            assert!(gtx_req.url.contains("tl=en"));
            assert!(gtx_req.url.contains("dt=t&dt=rm"));
            assert!(!gtx_req.url.contains("tl=latn"));
            assert!(!gtx_req.url.contains("&q="));
            assert!(gtx_req.body.as_deref().unwrap_or("").starts_with("q="));
            assert!(gtx_req.headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("Content-Type")
                    && v.contains("application/x-www-form-urlencoded")
            }));
        }

        // Verify warning logged for Unison 503 failure
        assert!(logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Warn && msg.contains("provider=unison") && msg.contains("status=503")
        }));
    }

    #[test]
    fn google_translate_long_english_song_chunks_via_post_and_rescues_count_mismatch() {
        // 80-line English song ("Smile"-like) with 25 unique lines + repeated chorus + pauses
        let mut song_lines = Vec::new();
        for i in 0..25 {
            song_lines.push(format!("Smile line number {i}"));
            song_lines.push("Smile chorus line".to_string());
            if i % 5 == 0 {
                song_lines.push("•••".to_string());
            }
        }
        // 26 unique lines -> chunk 0 (18 lines) + chunk 1 (8 lines)
        let chunk0_ok = (0..17)
            .map(|i| format!("Sonrisa linea {i}"))
            .collect::<Vec<_>>();
        // Order of unique lines: line 0, chorus, line 1..16 -> 18 lines in chunk 0
        let mut chunk0_expected = vec!["Sonrisa linea 0".to_string(), "Coro sonrisa".to_string()];
        for line in &chunk0_ok[1..] {
            chunk0_expected.push(line.clone());
        }
        assert_eq!(chunk0_expected.len(), 18);

        // Chunk 1 has 8 lines (lines 17..24). Simulate Google returning 7 lines (mismatch!)
        // so the translator rescues by bisecting into 4 + 4 without discarding chunk 0!
        let chunk1_left = (17..21)
            .map(|i| format!("Sonrisa linea {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunk1_right = (21..25)
            .map(|i| format!("Sonrisa linea {i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let http = Arc::new(MockHttp::new(vec![
            status_resp(500), // Unison fails
            ok_json(
                serde_json::json!([
                    [[chunk0_expected.join("\n"), "src", null, null]],
                    null,
                    "en"
                ])
                .to_string(),
            ),
            // Chunk 1 initial attempt returns wrong line count (only 2 lines instead of 8)
            ok_json(
                serde_json::json!([[["bad1\nbad2", "src", null, null]], null, "en"]).to_string(),
            ),
            // Bisected chunk 1 left (4 lines)
            ok_json(
                serde_json::json!([[[chunk1_left, "src", null, null]], null, "en"]).to_string(),
            ),
            // Bisected chunk 1 right (4 lines)
            ok_json(
                serde_json::json!([[[chunk1_right, "src", null, null]], null, "en"]).to_string(),
            ),
        ]));

        let translator = LyricsTranslator::new(http.clone(), None);
        let (res, logs) = capture_logs(|| translator.translate("garrix::smile", &song_lines, "es"));
        let res = res.unwrap();

        assert_eq!(res.status, LyricsTransformStatus::Ready);
        assert_eq!(res.lines.len(), song_lines.len());
        assert_eq!(res.lines[0], "Sonrisa linea 0");
        assert_eq!(res.lines[1], "Coro sonrisa");
        assert_eq!(res.lines[2], ""); // pause "•••"
        assert_eq!(res.lines[song_lines.len() - 2], "Sonrisa linea 24");
        assert_eq!(res.lines[song_lines.len() - 1], "Coro sonrisa");

        assert!(logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Warn
                && msg.contains("provider=google_gtx")
                && msg.contains("line_count_mismatch")
        }));
    }

    #[test]
    fn falls_back_from_unison_to_google_gtx_and_clients5_on_429() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let http = Arc::new(MockHttp::new(vec![
            // 1. Translate: Unison 500 -> gtx 200 (with legacy closing \uE000 delimiter)
            status_resp(500),
            ok_json(format!(
                r#"[[["Uno{DELIMITER_CLOSING_ALT}Dos","One Two",null,null]],null,"en"]"#
            )),
            // 2. Romanize: Unison 503 -> gtx 429 -> clients5 200
            status_resp(503),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "15".to_string())],
                body: String::new(),
            }),
            ok_json(r#"[[[null,null,null,"Annyeong\nHaseyo"]],null,"ko"]"#.to_string()),
        ]));

        let translator = LyricsTranslator::new(http.clone(), Some(store));

        let tr = translator
            .translate("k::fb1", &svec(&["One", "Two"]), "es")
            .unwrap();
        assert_eq!(tr.status, LyricsTransformStatus::Ready);
        assert_eq!(tr.target_lang, "es");
        assert_eq!(tr.lines, svec(&["Uno", "Dos"]));

        let rom = translator
            .romanize("k::fb2", &svec(&["안녕", "하세요"]))
            .unwrap();
        assert_eq!(rom.status, LyricsTransformStatus::Ready);
        assert_eq!(rom.lines, svec(&["Annyeong", "Haseyo"]));

        let reqs = http.requests.lock().unwrap();
        assert_eq!(reqs[1].method, HttpMethod::Post);
        assert!(reqs[1].url.contains("client=gtx"));
        assert_eq!(reqs[3].method, HttpMethod::Post);
        assert!(reqs[3].url.contains("client=gtx"));
        assert!(reqs[3].url.contains("tl=en"));
        assert_eq!(reqs[4].method, HttpMethod::Post);
        assert!(reqs[4].url.contains("client=dict-chrome-ex"));
        assert!(reqs[4].url.contains("tl=en"));
    }

    #[test]
    fn romanize_falls_back_to_local_deterministic_kana_and_does_not_cache_partial_kanji() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());

        // Case 1: Pure kana (complete -> cached)
        let http1 = Arc::new(MockHttp::new(vec![
            status_resp(500),
            status_resp(502),
            status_resp(503),
        ]));
        let translator1 = LyricsTranslator::new(http1, Some(store.clone()));
        let kana_lines = svec(&["しんじだい", "•••", "スマイル"]);
        let (res1, logs1) = capture_logs(|| translator1.romanize("k::local_kana", &kana_lines));
        let res1 = res1.unwrap();
        assert_eq!(res1.status, LyricsTransformStatus::Ready);
        assert_eq!(res1.lines, svec(&["shinjidai", "", "sumairu"]));
        assert!(logs1.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Warn && msg.contains("provider=local_romanizer")
        }));
        assert!(store
            .load_lyrics_translation_cache(
                "k::local_kana",
                "romanize",
                "latn",
                &hash_lyrics_lines(&kana_lines),
                100
            )
            .unwrap()
            .is_some());

        // Case 2: Mixed kanji+kana when all remote endpoints fail -> returns partial local
        // romanization but MUST NOT pollute 28-day SQLite cache.
        let http2 = Arc::new(MockHttp::new(vec![
            status_resp(500),
            status_resp(500),
            status_resp(500),
        ]));
        let translator2 = LyricsTranslator::new(http2, Some(store.clone()));
        let mixed_lines = svec(&["新時代はこの未来だ"]);
        let res2 = translator2.romanize("k::partial_ja", &mixed_lines).unwrap();
        assert_eq!(res2.status, LyricsTransformStatus::Ready);
        assert_eq!(res2.lines, svec(&["新時代hakono未来da"]));
        assert!(store
            .load_lyrics_translation_cache(
                "k::partial_ja",
                "romanize",
                "latn",
                &hash_lyrics_lines(&mixed_lines),
                100
            )
            .unwrap()
            .is_none());
    }

    #[test]
    fn rate_limit_and_malformed_responses_do_not_cache_and_emit_warnings() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let http = Arc::new(MockHttp::new(vec![
            // Case 1: Unison fails, gtx 429, clients5 429 -> RateLimited error
            status_resp(500),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "5".to_string())],
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "8".to_string())],
                body: String::new(),
            }),
            // Case 2: Unison length mismatch, gtx same language -> SameLanguage
            ok_json(r#"{"translation":["only_one"]}"#.to_string()),
            ok_json(r#"[[["Hola\nAdiós","Hola Adiós",null,null]],null,"es"]"#.to_string()),
            // Case 3: All fail with bad payloads -> Unavailable
            ok_json("not-json".to_string()),
            ok_json("not-json-gtx".to_string()),
            ok_json("[]".to_string()),
            // Case 4: gtx 429, clients5 500 -> returns original gtx RateLimited
            status_resp(500),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "12".to_string())],
                body: String::new(),
            }),
            status_resp(500),
        ]));

        let translator = LyricsTranslator::new(http, Some(store.clone()));
        let lines = svec(&["Line 1", "Line 2"]);

        let (rl1, logs1) = capture_logs(|| translator.translate("k::rl", &lines, "es"));
        assert!(matches!(
            rl1,
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(8_000),
                ..
            })
        ));
        assert!(logs1.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Warn
                && msg.contains("provider=google_clients5")
                && msg.contains("status=429")
        }));
        assert!(store
            .load_lyrics_translation_cache(
                "k::rl",
                "translate",
                "es",
                &hash_lyrics_lines(&lines),
                100
            )
            .unwrap()
            .is_none());

        let same = translator
            .translate("k::same", &svec(&["Hola", "Adiós"]), "es")
            .unwrap();
        assert_eq!(same.status, LyricsTransformStatus::SameLanguage);

        let unavail = translator.translate("k::bad", &lines, "fr").unwrap();
        assert_eq!(unavail.status, LyricsTransformStatus::Unavailable);

        assert!(matches!(
            translator.translate("k::rl2", &lines, "de"),
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(12_000),
                ..
            })
        ));
    }
}
