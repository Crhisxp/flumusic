use std::collections::HashMap;
use std::sync::{Arc, Mutex};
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

/// Secondary free translation/romanization endpoint (Google Translate `gtx`, `GET` chunked).
pub const GOOGLE_TRANSLATE_GTX_URL: &str = "https://translate.googleapis.com/translate_a/single";

/// Rate-limit fallback endpoint (Google Translate `clients5` `/translate_a/t` for translation,
/// `/translate_a/single` for romanization).
pub const GOOGLE_TRANSLATE_CLIENTS5_URL: &str = "https://clients5.google.com/translate_a/t";

/// Bing Translator bootstrap page providing short-lived `IG`, `key`, and `token` credentials.
pub const BING_TRANSLATOR_PAGE_URL: &str = "https://www.bing.com/translator";

/// Bing Translator v3 endpoint providing high-accuracy multi-line translation and neural
/// contextual multi-script romanization (`inputTransliteration` for Japanese Kanji, Chinese,
/// Korean, Cyrillic, Greek, Arabic, Hebrew, Devanagari, Thai, etc.).
pub const BING_TRANSLATE_V3_URL: &str = "https://www.bing.com/ttranslatev3";

/// Keyless MyMemory public translation API used as final online translation fallback.
pub const MYMEMORY_TRANSLATE_URL: &str = "https://api.mymemory.translated.net/get";

/// Default TTL (10 minutes) for cached Bing Translator session tokens.
const BING_SESSION_TTL_MS: u64 = 10 * 60 * 1_000;

/// Default TTL (10 minutes) for per-provider cooldowns triggered by HTTP `429` or `503`.
pub const DEFAULT_PROVIDER_COOLDOWN_MS: u64 = 10 * 60 * 1_000;

/// Maximum raw character length per MyMemory query (API enforces a 500-char ceiling).
const MYMEMORY_MAX_QUERY_CHARS: usize = 450;

/// Legacy Unicode Private Use Area delimiter kept public for compatibility and defensive parsing.
pub const PUA_LINE_DELIMITER: &str = "\u{E000}0001\u{E001}";

/// Default maximum unique lines sent per HTTP `GET` chunk (10–15 range).
pub const DEFAULT_CHUNK_MAX_LINES: usize = 12;

/// Default maximum URL-encoded `q=` byte budget per HTTP `GET` chunk (≤ 900 bytes,
/// safely preventing `HTTP 414` even for CJK/Cyrillic/Arabic multi-byte UTF-8 lyrics).
pub const DEFAULT_CHUNK_MAX_ENCODED_BYTES: usize = 900;

/// Tighter maximum unique lines per batch when romanizing CJK lyrics via Bing v3 / Google,
/// preventing truncated or omitted `inputTransliteration` payloads on dense Kanji verses.
pub const DEFAULT_CJK_ROMANIZE_MAX_LINES: usize = 6;

/// Tighter maximum URL-encoded byte budget per batch when romanizing CJK lyrics.
pub const DEFAULT_CJK_ROMANIZE_MAX_ENCODED_BYTES: usize = 600;

/// Default HTTP connect/read timeout (10 seconds) for translation requests.
pub const DEFAULT_TRANSLATE_TIMEOUT_MS: u64 = 10_000;

const DELIMITER_CLOSING_ALT: &str = "\u{E000}0001\u{E000}";
const GOOGLE_ROMANIZE_TARGET_LANG: &str = "en";
const GOOGLE_BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 13; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Mobile Safari/537.36";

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

fn is_hiragana_or_katakana(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F
    )
}

fn is_hangul(ch: char) -> bool {
    matches!(
        ch as u32,
        0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F
    )
}

fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
    )
}

fn is_cyrillic(ch: char) -> bool {
    matches!(ch as u32, 0x0400..=0x052F)
}

fn is_greek(ch: char) -> bool {
    matches!(ch as u32, 0x0370..=0x03FF | 0x1F00..=0x1FFF)
}

fn is_arabic(ch: char) -> bool {
    matches!(ch as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF)
}

fn is_hebrew(ch: char) -> bool {
    matches!(ch as u32, 0x0590..=0x05FF)
}

fn is_devanagari(ch: char) -> bool {
    matches!(ch as u32, 0x0900..=0x097F)
}

fn is_thai(ch: char) -> bool {
    matches!(ch as u32, 0x0E00..=0x0E7F)
}

/// Detects the dominant non-Latin Google Translate `sl` code for a slice of lyric lines,
/// using song-wide Kana presence so pure-Kanji lines inside a Japanese song resolve to
/// `"ja"` (romaji) instead of `"zh-CN"` (pinyin).
pub fn detect_script_source_lang(lines: &[String], song_has_kana: bool) -> Option<&'static str> {
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut han = 0usize;
    let mut cyrillic = 0usize;
    let mut greek = 0usize;
    let mut arabic = 0usize;
    let mut hebrew = 0usize;
    let mut devanagari = 0usize;
    let mut thai = 0usize;

    for line in lines {
        for ch in line.chars() {
            if is_hiragana_or_katakana(ch) {
                kana += 1;
            } else if is_hangul(ch) {
                hangul += 1;
            } else if is_cjk_ideograph(ch) {
                han += 1;
            } else if is_cyrillic(ch) {
                cyrillic += 1;
            } else if is_greek(ch) {
                greek += 1;
            } else if is_arabic(ch) {
                arabic += 1;
            } else if is_hebrew(ch) {
                hebrew += 1;
            } else if is_devanagari(ch) {
                devanagari += 1;
            } else if is_thai(ch) {
                thai += 1;
            }
        }
    }

    if kana > 0 {
        return Some("ja");
    }
    if hangul > 0 && hangul >= han {
        return Some("ko");
    }
    if han > 0 {
        return Some(if song_has_kana { "ja" } else { "zh-CN" });
    }

    let others = [
        (cyrillic, "ru"),
        (greek, "el"),
        (arabic, "ar"),
        (hebrew, "iw"),
        (devanagari, "hi"),
        (thai, "th"),
    ];
    others
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .max_by_key(|(count, _)| *count)
        .map(|(_, code)| code)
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
                if let Some(slots) = occurrences.get_mut(u_idx) {
                    slots.push(idx);
                }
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
                    if let Some(slot) = reconstructed.get_mut(orig_idx) {
                        *slot = text.clone();
                    }
                }
            }
        }
        reconstructed
    }
}

/// Splits `lines` into small chunks constrained by BOTH maximum line count and maximum
/// URL-encoded byte length (including `%0A` separators), ensuring safe `GET` URL lengths
/// for any script (ASCII, Latin, Japanese/Chinese/Korean, Cyrillic, Arabic, etc.).
fn build_encoded_chunks(
    lines: &[String],
    max_lines: usize,
    max_encoded_bytes: usize,
) -> Vec<Vec<String>> {
    let limit_lines = max_lines.max(1);
    let limit_bytes = max_encoded_bytes.max(1);
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_bytes = 0usize;

    for line in lines {
        let encoded_len = percent_encode(line).len();
        let added_bytes = if current.is_empty() {
            encoded_len
        } else {
            encoded_len.saturating_add(3) // "%0A"
        };
        if !current.is_empty()
            && (current.len() >= limit_lines
                || current_bytes.saturating_add(added_bytes) > limit_bytes)
        {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        if !current.is_empty() {
            current_bytes = current_bytes.saturating_add(3);
        }
        current_bytes = current_bytes.saturating_add(encoded_len);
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

/// Identifier for a remote translation/romanization provider used by [`ProviderCooldowns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TranslateProvider {
    Unison,
    GoogleGtx,
    GoogleClients5,
    Bing,
    MyMemory,
}

impl TranslateProvider {
    fn as_str(self) -> &'static str {
        match self {
            TranslateProvider::Unison => "unison",
            TranslateProvider::GoogleGtx => "google_gtx",
            TranslateProvider::GoogleClients5 => "google_clients5",
            TranslateProvider::Bing => "bing",
            TranslateProvider::MyMemory => "mymemory",
        }
    }
}

/// Thread-safe in-memory circuit breaker / cooldown table for translation providers.
///
/// When a provider returns HTTP `429` or `503`, it enters cooldown for at least `ttl_ms`
/// (defaulting to [`DEFAULT_PROVIDER_COOLDOWN_MS`], 10 minutes). While in cooldown,
/// [`LyricsTranslator`] skips it immediately with zero wasted HTTP requests.
pub struct ProviderCooldowns {
    until_ms: Mutex<HashMap<TranslateProvider, u64>>,
    ttl_ms: u64,
}

impl Default for ProviderCooldowns {
    fn default() -> Self {
        Self::new(DEFAULT_PROVIDER_COOLDOWN_MS)
    }
}

impl ProviderCooldowns {
    /// Creates a new cooldown table with the given TTL in milliseconds.
    pub fn new(ttl_ms: u64) -> Self {
        Self {
            until_ms: Mutex::new(HashMap::new()),
            ttl_ms,
        }
    }

    /// Returns `true` when `provider` is still inside its cooldown window at `now_ms`.
    pub fn is_cooling_down(&self, provider: TranslateProvider, now_ms: u64) -> bool {
        let mut guard = self
            .until_ms
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(&until) = guard.get(&provider) {
            if now_ms < until {
                return true;
            }
            guard.remove(&provider);
        }
        false
    }

    /// Places `provider` into cooldown starting at `now_ms`.
    pub fn trip(&self, provider: TranslateProvider, now_ms: u64, retry_after_ms: Option<u64>) {
        let duration_ms = retry_after_ms.map_or(self.ttl_ms, |ra| ra.max(self.ttl_ms));
        let until = now_ms.saturating_add(duration_ms);
        let mut guard = self
            .until_ms
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(provider, until);
    }

    /// Clears any active cooldown for `provider` (e.g. after a successful last-resort attempt).
    pub fn clear(&self, provider: TranslateProvider) {
        let mut guard = self
            .until_ms
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(&provider);
    }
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

    fn translate_provider(self) -> TranslateProvider {
        match self {
            GoogleEndpoint::Gtx => TranslateProvider::GoogleGtx,
            GoogleEndpoint::Clients5 => TranslateProvider::GoogleClients5,
        }
    }

    fn client_param(self) -> &'static str {
        match self {
            GoogleEndpoint::Gtx => "gtx",
            GoogleEndpoint::Clients5 => "dict-chrome-ex",
        }
    }
}

/// Translates and romanizes lyrics lines using small URL-encoded `GET` chunks across
/// Unison (optional primary), Google Translate `gtx` (`translate_a/single`), Google
/// Translate `clients5` (`translate_a/t` / `translate_a/single`), Bing Translator v3
/// (full translation + contextual Kanji/CJK/multi-script `inputTransliteration`),
/// MyMemory (translation safety net), deterministic offline romanizer fallback, and
/// SQLite 28-day cache.
pub struct LyricsTranslator {
    http: Arc<dyn HttpClient>,
    cache: Option<Arc<dyn MetadataSyncProvider>>,
    unison_url: String,
    google_gtx_url: String,
    google_clients5_url: String,
    bing_page_url: String,
    bing_translate_url: String,
    mymemory_url: String,
    bing_session: Mutex<Option<BingSession>>,
    cooldowns: Arc<ProviderCooldowns>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

#[derive(Clone)]
struct BingSession {
    ig: String,
    key: String,
    token: String,
    expires_at_ms: u64,
    iid_counter: u32,
}

impl LyricsTranslator {
    /// Creates a [`LyricsTranslator`] with production endpoints and optional SQLite cache.
    pub fn new(http: Arc<dyn HttpClient>, cache: Option<Arc<dyn MetadataSyncProvider>>) -> Self {
        Self::with_all_endpoints(
            http,
            cache,
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            BING_TRANSLATOR_PAGE_URL,
            BING_TRANSLATE_V3_URL,
            MYMEMORY_TRANSLATE_URL,
            Arc::new(system_epoch_ms),
        )
    }

    /// Creates a [`LyricsTranslator`] with custom Unison + Google endpoints and clock
    /// (with Bing and MyMemory disabled so legacy mock tests remain deterministic).
    pub fn with_endpoints(
        http: Arc<dyn HttpClient>,
        cache: Option<Arc<dyn MetadataSyncProvider>>,
        unison_url: impl Into<String>,
        google_gtx_url: impl Into<String>,
        google_clients5_url: impl Into<String>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self::with_all_endpoints(
            http,
            cache,
            unison_url,
            google_gtx_url,
            google_clients5_url,
            "",
            "",
            "",
            clock,
        )
    }

    /// Creates a [`LyricsTranslator`] with explicit endpoints for every provider tier.
    #[allow(clippy::too_many_arguments)]
    pub fn with_all_endpoints(
        http: Arc<dyn HttpClient>,
        cache: Option<Arc<dyn MetadataSyncProvider>>,
        unison_url: impl Into<String>,
        google_gtx_url: impl Into<String>,
        google_clients5_url: impl Into<String>,
        bing_page_url: impl Into<String>,
        bing_translate_url: impl Into<String>,
        mymemory_url: impl Into<String>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            http,
            cache,
            unison_url: unison_url.into(),
            google_gtx_url: google_gtx_url.into(),
            google_clients5_url: google_clients5_url.into(),
            bing_page_url: bing_page_url.into(),
            bing_translate_url: bing_translate_url.into(),
            mymemory_url: mymemory_url.into(),
            bing_session: Mutex::new(None),
            cooldowns: Arc::new(ProviderCooldowns::default()),
            clock,
        }
    }

    /// Attaches a shared [`ProviderCooldowns`] instance so cooldown state persists across
    /// multiple [`LyricsTranslator`] handles (e.g. across songs in the app runtime).
    pub fn with_cooldowns(mut self, cooldowns: Arc<ProviderCooldowns>) -> Self {
        self.cooldowns = cooldowns;
        self
    }

    /// Overrides the per-provider cooldown TTL (in milliseconds) for this translator.
    pub fn with_cooldown_ttl_ms(mut self, ttl_ms: u64) -> Self {
        self.cooldowns = Arc::new(ProviderCooldowns::new(ttl_ms));
        self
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

    /// Runs romanization or translation with validated cache lookup, chunked `GET`
    /// multi-tier cascade, script-aware non-Latin rescue, and offline romanizer fallback.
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
                    let has_any_content = cached_lines.iter().any(|l| !l.trim().is_empty());
                    let is_incomplete_romanization = mode == LyricsTransformMode::Romanize
                        && cached_lines.iter().any(|l| line_has_non_latin(l));
                    if cached_lines.len() == lines.len()
                        && has_any_content
                        && !is_incomplete_romanization
                    {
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

        let song_has_kana = lines.iter().any(|l| l.chars().any(is_hiragana_or_katakana));
        let song_has_cjk = lines.iter().any(|l| {
            l.chars()
                .any(|ch| is_cjk_ideograph(ch) || is_hiragana_or_katakana(ch) || is_hangul(ch))
        });
        let (max_lines, max_encoded_bytes) =
            if mode == LyricsTransformMode::Romanize && song_has_cjk {
                (
                    DEFAULT_CJK_ROMANIZE_MAX_LINES,
                    DEFAULT_CJK_ROMANIZE_MAX_ENCODED_BYTES,
                )
            } else {
                (DEFAULT_CHUNK_MAX_LINES, DEFAULT_CHUNK_MAX_ENCODED_BYTES)
            };
        let chunks = build_encoded_chunks(&prepared.unique_lines, max_lines, max_encoded_bytes);

        let mut unique_outputs: Vec<String> = Vec::with_capacity(prepared.unique_lines.len());
        let mut detected_lang: Option<String> = None;
        let mut all_same_language = mode == LyricsTransformMode::Translate;
        let mut unison_healthy = !self.unison_url.is_empty();
        let mut gtx_healthy = !self.google_gtx_url.is_empty();
        let mut clients5_healthy = !self.google_clients5_url.is_empty();
        let mut bing_healthy =
            !self.bing_page_url.is_empty() && !self.bing_translate_url.is_empty();
        let mut mymemory_healthy =
            mode == LyricsTransformMode::Translate && !self.mymemory_url.is_empty();
        let mut last_rate_limit: Option<PlaybackError> = None;
        let mut remote_failed = false;

        let providers_order = [
            TranslateProvider::Unison,
            TranslateProvider::GoogleGtx,
            TranslateProvider::GoogleClients5,
            TranslateProvider::Bing,
            TranslateProvider::MyMemory,
        ];

        for (chunk_idx, chunk) in chunks.iter().enumerate() {
            let mut chunk_resolved = false;
            let mut skipped_cooldown: Vec<TranslateProvider> = Vec::new();
            let chunk_now_ms = (self.clock)();

            // Primary pass: try only live providers (not in cooldown), jumping directly
            // to Bing Translator v3 when Unison / Google are cooling down.
            for provider in providers_order {
                let is_healthy = match provider {
                    TranslateProvider::Unison => unison_healthy,
                    TranslateProvider::GoogleGtx => gtx_healthy,
                    TranslateProvider::GoogleClients5 => clients5_healthy,
                    TranslateProvider::Bing => bing_healthy,
                    TranslateProvider::MyMemory => mymemory_healthy,
                };
                if !is_healthy {
                    continue;
                }
                if self.cooldowns.is_cooling_down(provider, chunk_now_ms) {
                    if chunk_idx == 0 {
                        logging::info(&format!(
                            "lyrics_transform provider={} mode={mode_str} action=skip_cooldown",
                            provider.as_str()
                        ));
                    }
                    skipped_cooldown.push(provider);
                    continue;
                }

                if self.run_provider_chunk(
                    provider,
                    chunk,
                    chunk_idx,
                    mode,
                    http_target,
                    song_has_kana,
                    bing_healthy,
                    &mut detected_lang,
                    &mut all_same_language,
                    &mut unique_outputs,
                    &mut last_rate_limit,
                    &mut unison_healthy,
                    &mut gtx_healthy,
                    &mut clients5_healthy,
                    &mut bing_healthy,
                    &mut mymemory_healthy,
                    false,
                ) {
                    chunk_resolved = true;
                    break;
                }
            }

            // Last-resort pass: if Bing v3 (and every other live provider) failed, give
            // cooled-down providers one attempt instead of failing immediately.
            if !chunk_resolved && !skipped_cooldown.is_empty() {
                for provider in skipped_cooldown {
                    logging::warn(&format!(
                        "lyrics_transform provider={} mode={mode_str} chunk={chunk_idx} action=last_resort_retry",
                        provider.as_str()
                    ));
                    if self.run_provider_chunk(
                        provider,
                        chunk,
                        chunk_idx,
                        mode,
                        http_target,
                        song_has_kana,
                        bing_healthy,
                        &mut detected_lang,
                        &mut all_same_language,
                        &mut unique_outputs,
                        &mut last_rate_limit,
                        &mut unison_healthy,
                        &mut gtx_healthy,
                        &mut clients5_healthy,
                        &mut bing_healthy,
                        &mut mymemory_healthy,
                        true,
                    ) {
                        chunk_resolved = true;
                        break;
                    }
                }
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
            let can_cache = reconstructed.iter().any(|l| !l.trim().is_empty())
                && (mode != LyricsTransformMode::Romanize
                    || !reconstructed.iter().any(|l| line_has_non_latin(l)));
            if can_cache {
                self.store_cache(
                    canonical_key,
                    mode_str,
                    &cache_target,
                    &lines_hash,
                    &reconstructed,
                    detected_lang.as_deref(),
                    now_ms,
                );
            }
            logging::info(&format!(
                "lyrics_transform mode={mode_str} target={cache_target} status=ready chunks={} lines={} cached={can_cache}",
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
    fn run_provider_chunk(
        &self,
        provider: TranslateProvider,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        http_target: &str,
        song_has_kana: bool,
        bing_available: bool,
        detected_lang: &mut Option<String>,
        all_same_language: &mut bool,
        unique_outputs: &mut Vec<String>,
        last_rate_limit: &mut Option<PlaybackError>,
        unison_healthy: &mut bool,
        gtx_healthy: &mut bool,
        clients5_healthy: &mut bool,
        bing_healthy: &mut bool,
        mymemory_healthy: &mut bool,
        clear_cooldown_on_success: bool,
    ) -> bool {
        let mode_str = mode_key(mode);
        let attempt = match provider {
            TranslateProvider::Unison => self.try_unison_chunk(chunk, chunk_idx, mode, http_target),
            TranslateProvider::GoogleGtx => self.try_google_chunk_with_rescue(
                GoogleEndpoint::Gtx,
                chunk,
                chunk_idx,
                mode,
                http_target,
                song_has_kana,
            ),
            TranslateProvider::GoogleClients5 => self.try_google_chunk_with_rescue(
                GoogleEndpoint::Clients5,
                chunk,
                chunk_idx,
                mode,
                http_target,
                song_has_kana,
            ),
            TranslateProvider::Bing => {
                self.try_bing_chunk_with_rescue(chunk, chunk_idx, mode, http_target, song_has_kana)
            }
            TranslateProvider::MyMemory => self.try_mymemory_chunk(chunk, chunk_idx, http_target),
        };

        match attempt {
            ChunkAttempt::Ready {
                lines: out_chunk,
                detected_lang: lang,
            } => {
                let residual_non_latin = mode == LyricsTransformMode::Romanize
                    && out_chunk.iter().any(|l| line_has_non_latin(l));
                let should_escalate = match provider {
                    TranslateProvider::Unison => residual_non_latin,
                    TranslateProvider::GoogleGtx | TranslateProvider::GoogleClients5 => {
                        residual_non_latin && bing_available
                    }
                    TranslateProvider::Bing | TranslateProvider::MyMemory => false,
                };
                if should_escalate {
                    logging::warn(&format!(
                        "lyrics_transform provider={} mode={mode_str} chunk={chunk_idx} status=200 reason=residual_non_latin_escalating",
                        provider.as_str()
                    ));
                    return false;
                }
                if clear_cooldown_on_success {
                    self.cooldowns.clear(provider);
                }
                if detected_lang.is_none() {
                    *detected_lang = lang;
                }
                *all_same_language = false;
                unique_outputs.extend(out_chunk);
                true
            }
            ChunkAttempt::SameLanguage {
                detected_lang: lang,
            } => {
                if clear_cooldown_on_success {
                    self.cooldowns.clear(provider);
                }
                if detected_lang.is_none() {
                    *detected_lang = lang;
                }
                unique_outputs.extend(chunk.iter().cloned());
                true
            }
            ChunkAttempt::RateLimited(err) => {
                match provider {
                    TranslateProvider::Unison => *unison_healthy = false,
                    TranslateProvider::GoogleGtx => *gtx_healthy = false,
                    TranslateProvider::GoogleClients5 => *clients5_healthy = false,
                    TranslateProvider::Bing => *bing_healthy = false,
                    TranslateProvider::MyMemory => *mymemory_healthy = false,
                }
                *last_rate_limit = Some(err);
                false
            }
            ChunkAttempt::Failed => {
                match provider {
                    TranslateProvider::Unison => *unison_healthy = false,
                    TranslateProvider::GoogleGtx | TranslateProvider::GoogleClients5 => {}
                    TranslateProvider::Bing => *bing_healthy = false,
                    TranslateProvider::MyMemory => *mymemory_healthy = false,
                }
                false
            }
        }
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
            let err = rate_limit_error(&response);
            self.cooldowns.trip(
                TranslateProvider::Unison,
                (self.clock)(),
                parse_retry_after_ms(&response),
            );
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=429 reason=rate_limited_cooldown"
            ));
            return ChunkAttempt::RateLimited(err);
        }

        if response.status == 503 {
            self.cooldowns
                .trip(TranslateProvider::Unison, (self.clock)(), None);
            logging::warn(&format!(
                "lyrics_transform provider=unison mode={mode_str} chunk={chunk_idx} status=503 reason=service_unavailable_cooldown"
            ));
            return ChunkAttempt::Failed;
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
        song_has_kana: bool,
    ) -> ChunkAttempt {
        let initial_sl = "auto";
        let attempt = self.try_google_chunk_with_sl(
            endpoint,
            chunk,
            chunk_idx,
            mode,
            initial_sl,
            http_target,
        );

        if mode != LyricsTransformMode::Romanize {
            return attempt;
        }

        // Romanize residual non-Latin rescue (e.g. unconverted Japanese Kanji, Chinese Hanzi,
        // Hangul, Cyrillic, Greek, Arabic) — general for all non-Latin scripts.
        match attempt {
            ChunkAttempt::Ready {
                mut lines,
                mut detected_lang,
            } => {
                let residual_indices: Vec<usize> = lines
                    .iter()
                    .enumerate()
                    .filter_map(|(i, l)| if line_has_non_latin(l) { Some(i) } else { None })
                    .collect();
                if residual_indices.is_empty() {
                    return ChunkAttempt::Ready {
                        lines,
                        detected_lang,
                    };
                }

                // If multiple lines (and at least half the chunk) kept non-Latin script under
                // `sl=auto`, retry the entire chunk once with the explicit detected script language.
                if residual_indices.len() > 1 && residual_indices.len() * 2 >= chunk.len() {
                    if let Some(script_sl) = detect_script_source_lang(chunk, song_has_kana) {
                        if let ChunkAttempt::Ready {
                            lines: retry_lines,
                            detected_lang: retry_lang,
                        } = self.try_google_chunk_with_sl(
                            endpoint,
                            chunk,
                            chunk_idx,
                            mode,
                            script_sl,
                            http_target,
                        ) {
                            let old_bad = residual_indices.len();
                            let new_bad =
                                retry_lines.iter().filter(|l| line_has_non_latin(l)).count();
                            if new_bad < old_bad {
                                lines = retry_lines;
                                detected_lang = retry_lang.or(detected_lang);
                            }
                        }
                    }
                }

                // Rescue any remaining individual lines with residual non-Latin characters
                // line-by-line using explicit script `sl` (`ja`, `zh-CN`, `ko`, `ru`, `ar`, etc.).
                for (line_out, raw_line) in lines.iter_mut().zip(chunk.iter()) {
                    if !line_has_non_latin(line_out) {
                        continue;
                    }
                    let single = std::slice::from_ref(raw_line);
                    if let Some((rescued, rescued_lang)) = self.rescue_single_romanize_line(
                        endpoint,
                        single,
                        chunk_idx,
                        http_target,
                        song_has_kana,
                    ) {
                        *line_out = rescued;
                        if detected_lang.is_none() {
                            detected_lang = rescued_lang;
                        }
                    }
                }

                ChunkAttempt::Ready {
                    lines,
                    detected_lang,
                }
            }
            ChunkAttempt::Failed => {
                // If `sl=auto` failed completely for Romanize, try explicit script language once.
                if let Some(script_sl) = detect_script_source_lang(chunk, song_has_kana) {
                    return self.try_google_chunk_with_sl(
                        endpoint,
                        chunk,
                        chunk_idx,
                        mode,
                        script_sl,
                        http_target,
                    );
                }
                ChunkAttempt::Failed
            }
            other => other,
        }
    }

    fn rescue_single_romanize_line(
        &self,
        endpoint: GoogleEndpoint,
        single: &[String],
        chunk_idx: usize,
        http_target: &str,
        song_has_kana: bool,
    ) -> Option<(String, Option<String>)> {
        let primary_sl = detect_script_source_lang(single, song_has_kana);
        let mut candidates: Vec<&'static str> = Vec::new();
        if let Some(sl) = primary_sl {
            candidates.push(sl);
            if sl == "ja"
                && single
                    .first()
                    .is_some_and(|line| !line.chars().any(is_hiragana_or_katakana))
            {
                candidates.push("zh-CN");
            } else if sl == "zh-CN" {
                candidates.push("ja");
            }
        } else {
            candidates.push("auto");
        }

        let mut best: Option<(String, Option<String>)> = None;
        for sl in candidates {
            if let GoogleSingleOutcome::Attempt(ChunkAttempt::Ready {
                mut lines,
                detected_lang,
            }) = self.try_google_chunk_once(
                endpoint,
                single,
                chunk_idx,
                LyricsTransformMode::Romanize,
                sl,
                http_target,
            ) {
                if let Some(out) = lines.pop() {
                    if !line_has_non_latin(&out) {
                        return Some((out, detected_lang));
                    }
                    if best.is_none() {
                        best = Some((out, detected_lang));
                    }
                }
            }
        }
        best
    }

    #[allow(clippy::too_many_arguments)]
    fn try_google_chunk_with_sl(
        &self,
        endpoint: GoogleEndpoint,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        source_lang: &str,
        http_target: &str,
    ) -> ChunkAttempt {
        match self.try_google_chunk_once(endpoint, chunk, chunk_idx, mode, source_lang, http_target)
        {
            GoogleSingleOutcome::Attempt(attempt) => attempt,
            GoogleSingleOutcome::CountMismatch { got } => {
                let provider = endpoint.provider_name();
                let mode_str = mode_key(mode);
                logging::warn(&format!(
                    "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} sl={source_lang} status=200 expected={} got={got} reason=line_count_mismatch_rescuing",
                    chunk.len()
                ));
                if chunk.len() <= 1 {
                    return ChunkAttempt::Failed;
                }
                let mid = chunk.len() / 2;
                let (Some(left_chunk), Some(right_chunk)) = (chunk.get(..mid), chunk.get(mid..))
                else {
                    return ChunkAttempt::Failed;
                };
                let left = self.try_google_chunk_with_sl(
                    endpoint,
                    left_chunk,
                    chunk_idx,
                    mode,
                    source_lang,
                    http_target,
                );
                let right = self.try_google_chunk_with_sl(
                    endpoint,
                    right_chunk,
                    chunk_idx,
                    mode,
                    source_lang,
                    http_target,
                );
                merge_subchunk_attempts(left, right, left_chunk, right_chunk)
            }
        }
    }

    fn resolve_google_url(&self, endpoint: GoogleEndpoint, mode: LyricsTransformMode) -> String {
        match endpoint {
            GoogleEndpoint::Gtx => self.google_gtx_url.clone(),
            GoogleEndpoint::Clients5 => {
                if mode == LyricsTransformMode::Romanize
                    && self.google_clients5_url.ends_with("/translate_a/t")
                {
                    format!(
                        "{}/translate_a/single",
                        self.google_clients5_url.trim_end_matches("/translate_a/t")
                    )
                } else {
                    self.google_clients5_url.clone()
                }
            }
        }
    }

    fn try_google_chunk_once(
        &self,
        endpoint: GoogleEndpoint,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        source_lang: &str,
        http_target: &str,
    ) -> GoogleSingleOutcome {
        let provider = endpoint.provider_name();
        let mode_str = mode_key(mode);
        let base_url = self.resolve_google_url(endpoint, mode);
        let is_translate_t =
            matches!(endpoint, GoogleEndpoint::Clients5) && base_url.ends_with("/translate_a/t");

        let joined = chunk.join("\n");
        let encoded_q = percent_encode(&joined);
        let url = if is_translate_t {
            format!(
                "{}?client={}&sl={}&tl={}&q={}",
                base_url,
                endpoint.client_param(),
                percent_encode(source_lang),
                percent_encode(http_target),
                encoded_q,
            )
        } else {
            let dt_params = match mode {
                LyricsTransformMode::Romanize => "dt=t&dt=rm",
                LyricsTransformMode::Translate => "dt=t",
            };
            format!(
                "{}?client={}&sl={}&tl={}&{}&q={}",
                base_url,
                endpoint.client_param(),
                percent_encode(source_lang),
                percent_encode(http_target),
                dt_params,
                encoded_q,
            )
        };

        let request = HttpRequest::get(url)
            .with_header("User-Agent", GOOGLE_BROWSER_USER_AGENT)
            .with_header("Accept", "application/json, text/plain, */*")
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let response = match self.http.send(&request) {
            Ok(resp) => resp,
            Err(err) => {
                logging::warn(&format!(
                    "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} sl={source_lang} status=0 reason=transport_error variant={}",
                    logging::playback_error_variant(&err)
                ));
                return GoogleSingleOutcome::Attempt(ChunkAttempt::Failed);
            }
        };

        if response.status == 429 {
            let err = rate_limit_error(&response);
            self.cooldowns.trip(
                endpoint.translate_provider(),
                (self.clock)(),
                parse_retry_after_ms(&response),
            );
            logging::warn(&format!(
                "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} sl={source_lang} status=429 reason=rate_limited_cooldown"
            ));
            return GoogleSingleOutcome::Attempt(ChunkAttempt::RateLimited(err));
        }

        if response.status == 503 {
            self.cooldowns
                .trip(endpoint.translate_provider(), (self.clock)(), None);
            logging::warn(&format!(
                "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} sl={source_lang} status=503 reason=service_unavailable_cooldown"
            ));
            return GoogleSingleOutcome::Attempt(ChunkAttempt::Failed);
        }

        if response.status != 200 {
            logging::warn(&format!(
                "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} sl={source_lang} status={} reason=non_200_status",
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
                    "lyrics_transform provider={provider} mode={mode_str} chunk={chunk_idx} sl={source_lang} status=200 reason={reason}"
                ));
                GoogleSingleOutcome::Attempt(ChunkAttempt::Failed)
            }
        }
    }

    fn acquire_bing_session(&self, force_refresh: bool) -> Option<(String, String, String, u32)> {
        let now_ms = (self.clock)();
        if force_refresh {
            let mut guard = self
                .bing_session
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = None;
        } else {
            let mut guard = self
                .bing_session
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(ref mut sess) = *guard {
                if now_ms < sess.expires_at_ms {
                    sess.iid_counter = sess.iid_counter.saturating_add(1);
                    return Some((
                        sess.ig.clone(),
                        sess.key.clone(),
                        sess.token.clone(),
                        sess.iid_counter,
                    ));
                }
            }
        }

        let req = HttpRequest::get(&self.bing_page_url)
            .with_header("User-Agent", GOOGLE_BROWSER_USER_AGENT)
            .with_header("Accept", "text/html,application/xhtml+xml,*/*")
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let resp = match self.http.send(&req) {
            Ok(r) if r.status == 200 => r,
            Ok(r) => {
                if r.status == 429 {
                    self.cooldowns
                        .trip(TranslateProvider::Bing, now_ms, parse_retry_after_ms(&r));
                } else if r.status == 503 {
                    self.cooldowns.trip(TranslateProvider::Bing, now_ms, None);
                }
                logging::warn(&format!(
                    "lyrics_transform provider=bing_init status={} reason=non_200_status",
                    r.status
                ));
                return None;
            }
            Err(err) => {
                logging::warn(&format!(
                    "lyrics_transform provider=bing_init status=0 reason=transport_error variant={}",
                    logging::playback_error_variant(&err)
                ));
                return None;
            }
        };

        let Some((ig, key, token)) = parse_bing_translator_session(&resp.body) else {
            logging::warn("lyrics_transform provider=bing_init status=200 reason=token_not_found");
            return None;
        };

        let session = BingSession {
            ig: ig.clone(),
            key: key.clone(),
            token: token.clone(),
            expires_at_ms: now_ms.saturating_add(BING_SESSION_TTL_MS),
            iid_counter: 1,
        };
        let mut guard = self
            .bing_session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(session);
        Some((ig, key, token, 1))
    }

    fn try_bing_chunk_with_rescue(
        &self,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        http_target: &str,
        song_has_kana: bool,
    ) -> ChunkAttempt {
        let from_lang = if mode == LyricsTransformMode::Romanize {
            bing_lang_from_script(detect_script_source_lang(chunk, song_has_kana))
        } else {
            "auto-detect"
        };
        let attempt =
            self.try_bing_chunk_with_sl(chunk, chunk_idx, mode, from_lang, http_target, false);

        if mode != LyricsTransformMode::Romanize {
            return attempt;
        }

        if let ChunkAttempt::Ready {
            mut lines,
            mut detected_lang,
        } = attempt
        {
            for (line_out, raw_line) in lines.iter_mut().zip(chunk.iter()) {
                if !line_has_non_latin(line_out) {
                    continue;
                }
                let single = std::slice::from_ref(raw_line);
                let primary_sl =
                    bing_lang_from_script(detect_script_source_lang(single, song_has_kana));
                let mut candidates: Vec<&'static str> = vec![primary_sl];
                // For pure-Kanji lines where auto/zh-Hans may leave Japanese readings unconverted,
                // explicitly retry isolated with `fromLang=ja` before giving up.
                if primary_sl != "ja" && raw_line.chars().any(is_cjk_ideograph) {
                    candidates.push("ja");
                }
                for line_sl in candidates {
                    if let ChunkAttempt::Ready {
                        lines: mut single_out,
                        detected_lang: single_lang,
                    } = self.try_bing_chunk_with_sl(
                        single,
                        chunk_idx,
                        mode,
                        line_sl,
                        http_target,
                        false,
                    ) {
                        if let Some(rescued) = single_out.pop() {
                            if !line_has_non_latin(&rescued) {
                                *line_out = rescued;
                                if detected_lang.is_none() {
                                    detected_lang = single_lang;
                                }
                                break;
                            }
                        }
                    }
                }
            }
            return ChunkAttempt::Ready {
                lines,
                detected_lang,
            };
        }

        attempt
    }

    fn try_bing_chunk_with_sl(
        &self,
        chunk: &[String],
        chunk_idx: usize,
        mode: LyricsTransformMode,
        from_lang: &str,
        http_target: &str,
        retried_session: bool,
    ) -> ChunkAttempt {
        let mode_str = mode_key(mode);
        let Some((ig, key, token, iid)) = self.acquire_bing_session(retried_session) else {
            return ChunkAttempt::Failed;
        };

        let bing_to = bing_target_lang(http_target);
        let url = format!(
            "{}?isVertical=1&IG={}&IID=translator.5028.{}",
            self.bing_translate_url,
            percent_encode(&ig),
            iid
        );
        let joined = if mode == LyricsTransformMode::Romanize {
            chunk
                .iter()
                .map(|l| normalize_bing_romanize_line(l))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            chunk.join("\n")
        };
        let form_body = format!(
            "fromLang={}&to={}&text={}&token={}&key={}",
            percent_encode(from_lang),
            percent_encode(bing_to),
            percent_encode(&joined),
            percent_encode(&token),
            percent_encode(&key),
        );

        let request = HttpRequest::post(url, form_body)
            .with_header("Content-Type", "application/x-www-form-urlencoded")
            .with_header("User-Agent", GOOGLE_BROWSER_USER_AGENT)
            .with_header("Origin", "https://www.bing.com")
            .with_header("Referer", "https://www.bing.com/translator")
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let response = match self.http.send(&request) {
            Ok(resp) => resp,
            Err(err) => {
                logging::warn(&format!(
                    "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=0 reason=transport_error variant={}",
                    logging::playback_error_variant(&err)
                ));
                return ChunkAttempt::Failed;
            }
        };

        if response.status == 429 {
            let err = rate_limit_error(&response);
            self.cooldowns.trip(
                TranslateProvider::Bing,
                (self.clock)(),
                parse_retry_after_ms(&response),
            );
            logging::warn(&format!(
                "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=429 reason=rate_limited_cooldown"
            ));
            return ChunkAttempt::RateLimited(err);
        }

        if response.status == 503 {
            self.cooldowns
                .trip(TranslateProvider::Bing, (self.clock)(), None);
            logging::warn(&format!(
                "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=503 reason=service_unavailable_cooldown"
            ));
            return ChunkAttempt::Failed;
        }

        if matches!(response.status, 401 | 403) && !retried_session {
            logging::warn(&format!(
                "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status={} reason=session_expired_refreshing",
                response.status
            ));
            return self.try_bing_chunk_with_sl(
                chunk,
                chunk_idx,
                mode,
                from_lang,
                http_target,
                true,
            );
        }

        if response.status != 200 {
            logging::warn(&format!(
                "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status={} reason=non_200_status",
                response.status
            ));
            return ChunkAttempt::Failed;
        }

        match parse_bing_v3_response(&response.body, chunk.len(), mode, from_lang, http_target) {
            BingParseOutcome::Ready {
                lines,
                detected_lang,
            } => ChunkAttempt::Ready {
                lines,
                detected_lang,
            },
            BingParseOutcome::SameLanguage { detected_lang } => {
                ChunkAttempt::SameLanguage { detected_lang }
            }
            BingParseOutcome::CountMismatch { got } => {
                logging::warn(&format!(
                    "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=200 expected={} got={got} reason=line_count_mismatch_rescuing",
                    chunk.len()
                ));
                if chunk.len() <= 1 {
                    return ChunkAttempt::Failed;
                }
                let mid = chunk.len() / 2;
                let (Some(left_chunk), Some(right_chunk)) = (chunk.get(..mid), chunk.get(mid..))
                else {
                    return ChunkAttempt::Failed;
                };
                let left = self.try_bing_chunk_with_sl(
                    left_chunk,
                    chunk_idx,
                    mode,
                    from_lang,
                    http_target,
                    false,
                );
                let right = self.try_bing_chunk_with_sl(
                    right_chunk,
                    chunk_idx,
                    mode,
                    from_lang,
                    http_target,
                    false,
                );
                merge_subchunk_attempts(left, right, left_chunk, right_chunk)
            }
            BingParseOutcome::SessionExpired => {
                if !retried_session {
                    return self.try_bing_chunk_with_sl(
                        chunk,
                        chunk_idx,
                        mode,
                        from_lang,
                        http_target,
                        true,
                    );
                }
                logging::warn(&format!(
                    "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=200 reason=session_expired"
                ));
                ChunkAttempt::Failed
            }
            BingParseOutcome::Malformed(reason) => {
                if mode == LyricsTransformMode::Romanize
                    && chunk.len() > 1
                    && matches!(
                        reason,
                        "missing_output_field" | "empty_output" | "empty_root_array"
                    )
                {
                    logging::warn(&format!(
                        "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=200 reason={reason}_bisecting"
                    ));
                    let mid = chunk.len() / 2;
                    let (Some(left_chunk), Some(right_chunk)) =
                        (chunk.get(..mid), chunk.get(mid..))
                    else {
                        return ChunkAttempt::Failed;
                    };
                    let left = self.try_bing_chunk_with_sl(
                        left_chunk,
                        chunk_idx,
                        mode,
                        from_lang,
                        http_target,
                        false,
                    );
                    let right = self.try_bing_chunk_with_sl(
                        right_chunk,
                        chunk_idx,
                        mode,
                        from_lang,
                        http_target,
                        false,
                    );
                    return merge_subchunk_attempts(left, right, left_chunk, right_chunk);
                }
                logging::warn(&format!(
                    "lyrics_transform provider=bing mode={mode_str} chunk={chunk_idx} status=200 reason={reason}"
                ));
                ChunkAttempt::Failed
            }
        }
    }

    fn try_mymemory_chunk(
        &self,
        chunk: &[String],
        chunk_idx: usize,
        http_target: &str,
    ) -> ChunkAttempt {
        let joined = chunk.join("\n");
        if joined.chars().count() > MYMEMORY_MAX_QUERY_CHARS && chunk.len() > 1 {
            let mid = chunk.len() / 2;
            let (Some(left_chunk), Some(right_chunk)) = (chunk.get(..mid), chunk.get(mid..)) else {
                return ChunkAttempt::Failed;
            };
            let left = self.try_mymemory_chunk(left_chunk, chunk_idx, http_target);
            let right = self.try_mymemory_chunk(right_chunk, chunk_idx, http_target);
            return merge_subchunk_attempts(left, right, left_chunk, right_chunk);
        }

        let url = format!(
            "{}?q={}&langpair=autodetect|{}",
            self.mymemory_url,
            percent_encode(&joined),
            percent_encode(http_target),
        );
        let request = HttpRequest::get(url)
            .with_header("User-Agent", GOOGLE_BROWSER_USER_AGENT)
            .with_header("Accept", "application/json")
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let response = match self.http.send(&request) {
            Ok(resp) => resp,
            Err(err) => {
                logging::warn(&format!(
                    "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status=0 reason=transport_error variant={}",
                    logging::playback_error_variant(&err)
                ));
                return ChunkAttempt::Failed;
            }
        };

        if response.status == 429 {
            let err = rate_limit_error(&response);
            self.cooldowns.trip(
                TranslateProvider::MyMemory,
                (self.clock)(),
                parse_retry_after_ms(&response),
            );
            logging::warn(&format!(
                "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status=429 reason=rate_limited_cooldown"
            ));
            return ChunkAttempt::RateLimited(err);
        }

        if response.status == 503 {
            self.cooldowns
                .trip(TranslateProvider::MyMemory, (self.clock)(), None);
            logging::warn(&format!(
                "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status=503 reason=service_unavailable_cooldown"
            ));
            return ChunkAttempt::Failed;
        }

        if response.status != 200 {
            logging::warn(&format!(
                "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status={} reason=non_200_status",
                response.status
            ));
            return ChunkAttempt::Failed;
        }

        let Ok(root) = serde_json::from_str::<Value>(&response.body) else {
            logging::warn(&format!(
                "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status=200 reason=invalid_json"
            ));
            return ChunkAttempt::Failed;
        };

        if root.get("quotaFinished").and_then(Value::as_bool) == Some(true) {
            logging::warn(&format!(
                "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status=200 reason=quota_finished"
            ));
            return ChunkAttempt::Failed;
        }

        let api_status = root
            .get("responseStatus")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()));
        if api_status.is_some_and(|code| code != 200) {
            logging::warn(&format!(
                "lyrics_transform provider=mymemory mode=translate chunk={chunk_idx} status=200 api_status={:?} reason=api_error",
                api_status
            ));
            return ChunkAttempt::Failed;
        }

        let Some(translated) = root
            .pointer("/responseData/translatedText")
            .and_then(Value::as_str)
        else {
            return ChunkAttempt::Failed;
        };
        let detected_lang = root
            .pointer("/responseData/detectedLanguage")
            .and_then(Value::as_str)
            .map(str::to_string);

        match align_output_lines(
            translated,
            chunk.len(),
            LyricsTransformMode::Translate,
            detected_lang,
            http_target,
        ) {
            GoogleParseOutcome::Ready {
                lines,
                detected_lang,
            } => ChunkAttempt::Ready {
                lines,
                detected_lang,
            },
            GoogleParseOutcome::SameLanguage { detected_lang } => {
                ChunkAttempt::SameLanguage { detected_lang }
            }
            GoogleParseOutcome::CountMismatch { .. } if chunk.len() > 1 => {
                let mid = chunk.len() / 2;
                let (Some(left_chunk), Some(right_chunk)) = (chunk.get(..mid), chunk.get(mid..))
                else {
                    return ChunkAttempt::Failed;
                };
                let left = self.try_mymemory_chunk(left_chunk, chunk_idx, http_target);
                let right = self.try_mymemory_chunk(right_chunk, chunk_idx, http_target);
                merge_subchunk_attempts(left, right, left_chunk, right_chunk)
            }
            _ => ChunkAttempt::Failed,
        }
    }
}

enum BingParseOutcome {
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
    SessionExpired,
    Malformed(&'static str),
}

fn bing_lang_from_script(script_lang: Option<&'static str>) -> &'static str {
    match script_lang {
        Some("zh-CN") => "zh-Hans",
        Some("iw") => "he",
        Some(other) => other,
        None => "auto-detect",
    }
}

fn bing_target_lang(lang: &str) -> &str {
    match lang {
        "zh-cn" | "zh-CN" | "zh" => "zh-Hans",
        "zh-tw" | "zh-TW" => "zh-Hant",
        "iw" => "he",
        other => other,
    }
}

/// Extracts `(IG, key, token)` from Bing Translator's bootstrap HTML without regex deps.
fn parse_bing_translator_session(html: &str) -> Option<(String, String, String)> {
    let ig_marker = "IG:\"";
    let ig_start = html.find(ig_marker)?.saturating_add(ig_marker.len());
    let ig_rest = html.get(ig_start..)?;
    let ig_end = ig_rest.find('"')?;
    let ig = ig_rest.get(..ig_end)?.trim();
    if ig.is_empty() {
        return None;
    }

    let params_marker = "params_AbusePreventionHelper";
    let params_pos = html.find(params_marker)?;
    let params_rest = html.get(params_pos..)?;
    let bracket_pos = params_rest.find('[')?;
    let inside = params_rest.get(bracket_pos + 1..)?;
    let comma_pos = inside.find(',')?;
    let key = inside.get(..comma_pos)?.trim();
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let after_comma = inside.get(comma_pos + 1..)?.trim_start();
    let after_quote = after_comma.strip_prefix('"')?;
    let token_end = after_quote.find('"')?;
    let token = after_quote.get(..token_end)?.trim();
    if token.is_empty() {
        return None;
    }

    Some((ig.to_string(), key.to_string(), token.to_string()))
}

fn normalize_bing_romanize_line(line: &str) -> String {
    let has_han_or_kana = line
        .chars()
        .any(|ch| is_cjk_ideograph(ch) || is_hiragana_or_katakana(ch));
    if !has_han_or_kana {
        return line.to_string();
    }
    line.chars()
        .map(|ch| {
            if ch.is_ascii_digit() {
                char::from_u32((ch as u32) + 0xFEE0).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

fn restore_ascii_digits(line: &str) -> String {
    if !line.chars().any(|ch| matches!(ch as u32, 0xFF10..=0xFF19)) {
        return line.to_string();
    }
    line.chars()
        .map(|ch| {
            let code = ch as u32;
            if (0xFF10..=0xFF19).contains(&code) {
                char::from_u32(code - 0xFEE0).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

fn parse_bing_v3_response(
    body: &str,
    expected_len: usize,
    mode: LyricsTransformMode,
    from_lang: &str,
    http_target: &str,
) -> BingParseOutcome {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return BingParseOutcome::Malformed("invalid_json");
    };

    if let Some(obj) = root.as_object() {
        if let Some(code) = obj.get("statusCode").and_then(Value::as_u64) {
            if matches!(code, 205 | 400 | 401 | 403) {
                return BingParseOutcome::SessionExpired;
            }
        }
        return BingParseOutcome::Malformed("error_object");
    }

    let Some(arr) = root.as_array() else {
        return BingParseOutcome::Malformed("missing_root_array");
    };
    let Some(first) = arr.first() else {
        return BingParseOutcome::Malformed("empty_root_array");
    };

    let detected_lang = first
        .pointer("/detectedLanguage/language")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            if from_lang != "auto-detect" {
                Some(from_lang.to_string())
            } else {
                None
            }
        });

    let extracted = match mode {
        LyricsTransformMode::Translate => first
            .pointer("/translations/0/text")
            .and_then(Value::as_str),
        LyricsTransformMode::Romanize => arr
            .get(1)
            .and_then(|v| v.get("inputTransliteration"))
            .and_then(Value::as_str),
    };

    let Some(text) = extracted else {
        return BingParseOutcome::Malformed("missing_output_field");
    };

    match align_output_lines(text, expected_len, mode, detected_lang, http_target) {
        GoogleParseOutcome::Ready {
            lines,
            detected_lang,
        } => {
            let lines = if mode == LyricsTransformMode::Romanize {
                lines
                    .into_iter()
                    .map(|l| restore_ascii_digits(&l))
                    .collect()
            } else {
                lines
            };
            BingParseOutcome::Ready {
                lines,
                detected_lang,
            }
        }
        GoogleParseOutcome::SameLanguage { detected_lang } => {
            BingParseOutcome::SameLanguage { detected_lang }
        }
        GoogleParseOutcome::CountMismatch { got } => BingParseOutcome::CountMismatch { got },
        GoogleParseOutcome::Malformed(reason) => BingParseOutcome::Malformed(reason),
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

/// Extracts `(combined_text, detected_lang)` from either Google `translate_a/single`
/// (`[[[translated, orig, target_rom, src_rom], ...], null, "lang"]`) OR Google
/// `clients5` `translate_a/t` (`[["translated", "lang"]]` or `["translated"]`).
fn extract_google_text_and_lang(
    root: &Value,
    mode: LyricsTransformMode,
) -> Result<(String, Option<String>), &'static str> {
    let Some(top_arr) = root.as_array() else {
        return Err("missing_root_array");
    };
    if top_arr.is_empty() {
        return Err("empty_root_array");
    }

    // Shape A: `clients5` `translate_a/t` returning `["translated text"]` (Translate only)
    if mode == LyricsTransformMode::Translate && top_arr.iter().all(Value::is_string) {
        let combined = top_arr
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        return Ok((combined, None));
    }

    // Shape B: `clients5` `translate_a/t` returning `[["translated text", "en"]]` (Translate only)
    if mode == LyricsTransformMode::Translate
        && top_arr.iter().all(|item| {
            item.as_array()
                .is_some_and(|pair| pair.first().is_some_and(Value::is_string))
        })
    {
        let mut combined = String::new();
        let mut detected_lang: Option<String> = None;
        for (idx, item) in top_arr.iter().enumerate() {
            if let Some(pair) = item.as_array() {
                if let Some(text) = pair.first().and_then(Value::as_str) {
                    if idx > 0 && !combined.ends_with('\n') && !text.starts_with('\n') {
                        combined.push('\n');
                    }
                    combined.push_str(text);
                }
                if detected_lang.is_none() {
                    detected_lang = pair.get(1).and_then(Value::as_str).map(str::to_string);
                }
            }
        }
        return Ok((combined, detected_lang));
    }

    // Shape C: standard `translate_a/single` (`json[0]` = array of segment arrays)
    let Some(segments) = top_arr.first().and_then(Value::as_array) else {
        return Err("missing_segments_array");
    };
    let detected_lang = top_arr.get(2).and_then(Value::as_str).map(str::to_string);

    let mut combined = String::new();
    for seg in segments {
        let piece = match mode {
            LyricsTransformMode::Translate => seg.get(0).and_then(Value::as_str),
            // Strictly source-text transliteration (`index 3`), NEVER translation (`index 0`).
            LyricsTransformMode::Romanize => seg.get(3).and_then(Value::as_str),
        };
        if let Some(text) = piece {
            combined.push_str(text);
        }
    }

    Ok((combined, detected_lang))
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

    let (combined, detected_lang) = match extract_google_text_and_lang(&root, mode) {
        Ok(res) => res,
        Err(reason) => return GoogleParseOutcome::Malformed(reason),
    };

    align_output_lines(&combined, expected_len, mode, detected_lang, http_target)
}

fn align_output_lines(
    combined: &str,
    expected_len: usize,
    mode: LyricsTransformMode,
    detected_lang: Option<String>,
    http_target: &str,
) -> GoogleParseOutcome {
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

    // Trim spurious trailing/leading empty lines emitted by remote providers around punctuation.
    while parts.len() > expected_len && parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    while parts.len() > expected_len && parts.first().is_some_and(|s| s.is_empty()) {
        parts.remove(0);
    }

    // Because all skippable/empty lines were stripped before chunking, if a provider inserted
    // extra blank separator lines (`\n\n`) collapsing empty lines recovers exact 1:1 lines.
    if parts.len() != expected_len {
        let non_empty: Vec<String> = parts.iter().filter(|s| !s.is_empty()).cloned().collect();
        if non_empty.len() == expected_len {
            parts = non_empty;
        } else {
            return GoogleParseOutcome::CountMismatch { got: parts.len() };
        }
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
    fn non_latin_guard_skippable_detector_script_detection_and_hash_behave_deterministically() {
        assert!(!has_non_latin_letters(&svec(&[
            "Hello world",
            "Café naïve résumé",
            "123 !? ♪"
        ])));
        assert!(has_non_latin_letters(&svec(&["こんにちは世界"])));
        assert!(has_non_latin_letters(&svec(&["안녕하세요"])));
        assert!(has_non_latin_letters(&svec(&["Привет"])));
        assert!(has_non_latin_letters(&svec(&["مرحبا"])));

        assert_eq!(
            detect_script_source_lang(&svec(&["新時代は未来"]), true),
            Some("ja")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["新時代"]), true),
            Some("ja")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["你好世界"]), false),
            Some("zh-CN")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["안녕하세요"]), false),
            Some("ko")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["Привет мир"]), false),
            Some("ru")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["Καλημέρα"]), false),
            Some("el")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["مرحبا بالعالم"]), false),
            Some("ar")
        );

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
    fn encoded_chunking_enforces_byte_budget_for_cjk_and_line_budget_for_latin() {
        // 30 short English lines -> splits strictly at <= 12 lines per chunk
        let latin: Vec<String> = (0..30).map(|i| format!("Line number {i}")).collect();
        let latin_chunks = build_encoded_chunks(
            &latin,
            DEFAULT_CHUNK_MAX_LINES,
            DEFAULT_CHUNK_MAX_ENCODED_BYTES,
        );
        assert_eq!(latin_chunks.len(), 3);
        assert!(latin_chunks
            .iter()
            .all(|c| c.len() <= DEFAULT_CHUNK_MAX_LINES));

        // 12 long Japanese lines (each ~25 kanji/kana -> ~225 encoded bytes) -> splits by byte budget!
        let cjk: Vec<String> = (0..12)
            .map(|i| format!("新時代はこの未来だ世界中の全部変えてしまえば {i}"))
            .collect();
        let cjk_chunks = build_encoded_chunks(
            &cjk,
            DEFAULT_CHUNK_MAX_LINES,
            DEFAULT_CHUNK_MAX_ENCODED_BYTES,
        );
        assert!(cjk_chunks.len() >= 3);
        for ch in &cjk_chunks {
            assert!(percent_encode(&ch.join("\n")).len() <= DEFAULT_CHUNK_MAX_ENCODED_BYTES);
        }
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
    fn google_translate_uses_chunked_get_handles_apostrophes_special_chars_pauses_and_clients5_t() {
        // Multi-language, apostrophes, quotes, ampersands, instrumental pauses, repeated choruses
        let song_lines = svec(&[
            "I'm still standing, don't you know?",
            "\"Rock & Roll\" isn't dead — it's 100% alive!",
            "•••",
            "C'est l'amour & l'espoir d'été",
            "Você não sabe o que é saudade",
            "I'm still standing, don't you know?",
            "",
        ]);
        // 4 unique lines -> 1 chunk on gtx GET (multi-segment json[0] with extra blank line)
        let http = Arc::new(MockHttp::new(vec![
            status_resp(503), // Unison unavailable
            ok_json(
                serde_json::json!([
                    [
                        [
                            "Todavía sigo en pie, ¿no lo sabes?\n",
                            "I'm still standing...\n",
                            null,
                            null
                        ],
                        [
                            "\"Rock & Roll\" no está muerto — ¡está 100% vivo!\n\n",
                            "\"Rock & Roll\"...\n",
                            null,
                            null
                        ],
                        [
                            "Es el amor y la esperanza del verano\n",
                            "C'est l'amour...\n",
                            null,
                            null
                        ],
                        [
                            "No sabes lo que es la nostalgia",
                            "Você não sabe...",
                            null,
                            null
                        ]
                    ],
                    null,
                    "en"
                ])
                .to_string(),
            ),
            // Second song: Unison is in cooldown (0 HTTP hits) -> gtx 429 -> clients5 `/translate_a/t` GET 200
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "10".to_string())],
                body: String::new(),
            }),
            ok_json(r#"[["Primera línea\nSegunda línea","en"]]"#.to_string()),
        ]));

        let translator = LyricsTranslator::new(http.clone(), None);

        let res1 = translator
            .translate("general::multi", &song_lines, "es")
            .unwrap();
        assert_eq!(res1.status, LyricsTransformStatus::Ready);
        assert_eq!(res1.lines.len(), song_lines.len());
        assert_eq!(res1.lines[0], "Todavía sigo en pie, ¿no lo sabes?");
        assert_eq!(
            res1.lines[1],
            "\"Rock & Roll\" no está muerto — ¡está 100% vivo!"
        );
        assert_eq!(res1.lines[2], "");
        assert_eq!(res1.lines[3], "Es el amor y la esperanza del verano");
        assert_eq!(res1.lines[4], "No sabes lo que es la nostalgia");
        assert_eq!(res1.lines[5], "Todavía sigo en pie, ¿no lo sabes?");
        assert_eq!(res1.lines[6], "");

        let res2 = translator
            .translate(
                "general::clients5",
                &svec(&["First line", "Second line"]),
                "es",
            )
            .unwrap();
        assert_eq!(res2.status, LyricsTransformStatus::Ready);
        assert_eq!(res2.lines, svec(&["Primera línea", "Segunda línea"]));

        let reqs = http.requests.lock().unwrap();
        // gtx request MUST be GET with q= in query string, never POST
        assert_eq!(reqs[1].method, HttpMethod::Get);
        assert!(reqs[1].url.contains("translate_a/single"));
        assert!(reqs[1].url.contains("client=gtx"));
        assert!(reqs[1].url.contains("&q="));
        assert!(reqs[1].body.is_none());

        // clients5 translate fallback MUST be GET against `/translate_a/t` (Unison skipped!)
        assert_eq!(reqs.len(), 4);
        assert_eq!(reqs[3].method, HttpMethod::Get);
        assert!(reqs[3].url.contains("clients5.google.com/translate_a/t"));
        assert!(reqs[3].url.contains("client=dict-chrome-ex"));
        assert!(reqs[3].url.contains("&q="));
    }

    #[test]
    fn google_translate_long_song_chunks_via_get_and_rescues_count_mismatch() {
        let mut song_lines = Vec::new();
        for i in 0..20 {
            song_lines.push(format!("Verse line number {i}"));
            song_lines.push("Chorus repeated hook".to_string());
            if i % 5 == 0 {
                song_lines.push("•••".to_string());
            }
        }
        // 21 unique lines -> chunk 0 (12 lines) + chunk 1 (9 lines)
        let mut chunk0_out = vec!["Verso 0".to_string(), "Coro repetido".to_string()];
        for i in 1..11 {
            chunk0_out.push(format!("Verso {i}"));
        }
        assert_eq!(chunk0_out.len(), 12);

        // Chunk 1 has 9 lines (lines 11..20). Initial response drops lines -> bisects into 4 + 5!
        let chunk1_left = (11..15)
            .map(|i| format!("Verso {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunk1_right = (15..20)
            .map(|i| format!("Verso {i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let http = Arc::new(MockHttp::new(vec![
            status_resp(500), // Unison fails
            ok_json(
                serde_json::json!([[[chunk0_out.join("\n"), "src", null, null]], null, "en"])
                    .to_string(),
            ),
            // Chunk 1 mismatch (2 instead of 9)
            ok_json(
                serde_json::json!([[["wrong1\nwrong2", "src", null, null]], null, "en"])
                    .to_string(),
            ),
            ok_json(
                serde_json::json!([[[chunk1_left, "src", null, null]], null, "en"]).to_string(),
            ),
            ok_json(
                serde_json::json!([[[chunk1_right, "src", null, null]], null, "en"]).to_string(),
            ),
        ]));

        let translator = LyricsTranslator::new(http.clone(), None);
        let (res, logs) = capture_logs(|| translator.translate("long::song", &song_lines, "es"));
        let res = res.unwrap();

        assert_eq!(res.status, LyricsTransformStatus::Ready);
        assert_eq!(res.lines.len(), song_lines.len());
        assert_eq!(res.lines[0], "Verso 0");
        assert_eq!(res.lines[1], "Coro repetido");
        assert_eq!(res.lines[2], "");
        assert_eq!(res.lines[song_lines.len() - 2], "Verso 19");
        assert_eq!(res.lines[song_lines.len() - 1], "Coro repetido");

        let reqs = http.requests.lock().unwrap();
        for gtx_req in &reqs[1..] {
            assert_eq!(gtx_req.method, HttpMethod::Get);
            assert!(gtx_req.url.len() < 1200);
        }
        assert!(logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Warn
                && msg.contains("provider=google_gtx")
                && msg.contains("line_count_mismatch")
        }));
    }

    #[test]
    fn google_romanize_extracts_index_3_never_translation_and_rescues_residual_kanji_and_multilingual_scripts(
    ) {
        // Test 1: Japanese with Kanji + Kana where `sl=auto` leaves Kanji on line 1,
        // triggering single-line rescue with explicit `sl=ja`.
        let ja_lines = svec(&[
            "新時代はこの未来だ",
            "世界中の全部変えてしまえば",
            "•••",
            "New Genesis",
        ]);
        let http = Arc::new(MockHttp::new(vec![
            status_resp(503), // Unison fails
            // gtx `sl=auto` returns translation in index 0 AND transliteration in index 3,
            // with residual kanji in line 2
            ok_json(
                serde_json::json!([
                    [
                        [
                            "This new era is this future\nIf we change everything in the world",
                            "src",
                            null,
                            null
                        ],
                        [
                            null,
                            null,
                            null,
                            "Shinjidai wa kono mirai da\n世界中 no zenbu kaete shimaeba"
                        ]
                    ],
                    null,
                    "ja"
                ])
                .to_string(),
            ),
            // Rescue single line 2 with explicit `sl=ja` -> complete romaji without kanji!
            ok_json(
                serde_json::json!([
                    [
                        [
                            "If we change everything in the world",
                            "世界中の全部変えてしまえば",
                            null,
                            null
                        ],
                        [null, null, null, "Sekaijuu no zenbu kaete shimaeba"]
                    ],
                    null,
                    "ja"
                ])
                .to_string(),
            ),
        ]));

        let translator = LyricsTranslator::new(http.clone(), None);
        let ja_res = translator.romanize("ja::kanji", &ja_lines).unwrap();
        assert_eq!(ja_res.status, LyricsTransformStatus::Ready);
        assert_eq!(ja_res.detected_lang.as_deref(), Some("ja"));
        assert_eq!(
            ja_res.lines,
            svec(&[
                "Shinjidai wa kono mirai da",
                "Sekaijuu no zenbu kaete shimaeba",
                "",
                "",
            ])
        );
        // Verify we NEVER used English translation from index 0
        assert!(!ja_res.lines[0].contains("new era"));
        let reqs = http.requests.lock().unwrap();
        assert_eq!(reqs[1].method, HttpMethod::Get);
        assert!(reqs[1].url.contains("dt=t&dt=rm"));
        assert!(reqs[1].url.contains("tl=en"));
        assert!(!reqs[1].url.contains("tl=latn"));
        assert!(reqs[2].url.contains("sl=ja"));

        // Test 2: Korean, Chinese, Russian, Arabic romanization through chunked GET
        let multi_http = Arc::new(MockHttp::new(vec![
            status_resp(500),
            ok_json(
                r#"[[["Hello\nLove","안녕\n사랑",null,null],[null,null,null,"Annyeong\nSarang"]],null,"ko"]"#
                    .to_string(),
            ),
            status_resp(500),
            ok_json(
                r#"[[["Hello world","你好世界",null,null],[null,null,null,"Nǐ hǎo shìjiè"]],null,"zh-CN"]"#
                    .to_string(),
            ),
            status_resp(500),
            ok_json(
                r#"[[["Hello","Привет",null,null],[null,null,null,"Privet"]],null,"ru"]"#
                    .to_string(),
            ),
            status_resp(500),
            ok_json(
                r#"[[["Welcome","مرحبا",null,null],[null,null,null,"Marhaban"]],null,"ar"]"#
                    .to_string(),
            ),
        ]));
        let multi_tr = LyricsTranslator::new(multi_http, None);
        assert_eq!(
            multi_tr
                .romanize("ko::1", &svec(&["안녕", "사랑"]))
                .unwrap()
                .lines,
            svec(&["Annyeong", "Sarang"])
        );
        assert_eq!(
            multi_tr
                .romanize("zh::1", &svec(&["你好世界"]))
                .unwrap()
                .lines,
            svec(&["Nǐ hǎo shìjiè"])
        );
        assert_eq!(
            multi_tr
                .romanize("ru::1", &svec(&["Привет"]))
                .unwrap()
                .lines,
            svec(&["Privet"])
        );
        assert_eq!(
            multi_tr.romanize("ar::1", &svec(&["مرحبا"])).unwrap().lines,
            svec(&["Marhaban"])
        );
    }

    #[test]
    fn stale_incomplete_romanization_in_sqlite_is_ignored_and_refreshed() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let lines = svec(&["新時代はこの未来だ"]);
        let hash = hash_lyrics_lines(&lines);

        // Seed an old incomplete cached entry containing unconverted Kanji
        store
            .save_lyrics_translation_cache(
                "ja::stale",
                "romanize",
                "latn",
                &hash,
                r#"["新時代hakono未来da"]"#,
                Some("ja"),
                1_000,
            )
            .unwrap();

        let http = Arc::new(MockHttp::new(vec![
            status_resp(503),
            ok_json(
                r#"[[["New era","新時代はこの未来だ",null,null],[null,null,null,"Shinjidai wa kono mirai da"]],null,"ja"]"#
                    .to_string(),
            ),
        ]));

        let translator = LyricsTranslator::with_endpoints(
            http.clone(),
            Some(store.clone()),
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            Arc::new(|| 2_000),
        );

        let refreshed = translator.romanize("ja::stale", &lines).unwrap();
        assert_eq!(refreshed.status, LyricsTransformStatus::Ready);
        assert_eq!(refreshed.lines, svec(&["Shinjidai wa kono mirai da"]));
        // Must have bypassed stale incomplete cache and overwritten SQLite with clean romaji
        assert_eq!(http.requests.lock().unwrap().len(), 2);
        let stored = store
            .load_lyrics_translation_cache("ja::stale", "romanize", "latn", &hash, 3_000)
            .unwrap()
            .unwrap();
        assert!(stored.0.contains("Shinjidai wa kono mirai da"));
    }

    fn new_google_only_translator(
        http: Arc<MockHttp>,
        store: Option<Arc<dyn MetadataSyncProvider>>,
    ) -> LyricsTranslator {
        LyricsTranslator::with_endpoints(
            http,
            store,
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            Arc::new(system_epoch_ms),
        )
    }

    #[test]
    fn romanize_falls_back_to_local_deterministic_kana_and_does_not_cache_partial_kanji() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());

        // Case 1: Pure kana (complete -> cached)
        let http1 = Arc::new(MockHttp::new(vec![
            status_resp(500),
            status_resp(502),
            status_resp(502),
            status_resp(503),
            status_resp(503),
        ]));
        let translator1 = new_google_only_translator(http1, Some(store.clone()));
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
            status_resp(500),
            status_resp(500),
        ]));
        let translator2 = new_google_only_translator(http2, Some(store.clone()));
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

        let translator = new_google_only_translator(http, Some(store.clone()));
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

    #[test]
    fn bing_v3_and_mymemory_fallback_handle_translation_and_kanji_romanization_when_google_429() {
        let bing_html = r#"<html><script>IG:"ABCDEF123456";var params_AbusePreventionHelper = [1700000000,"tok_secret_xyz",3600000];</script></html>"#;
        let http = Arc::new(MockHttp::new(vec![
            // Song 1 (Romanize Japanese Kanji): Unison 503 -> gtx 429 -> clients5 429 -> Bing init + Bing v3 200
            status_resp(503),
            status_resp(429),
            status_resp(429),
            ok_json(bing_html.to_string()),
            ok_json(
                r#"[{"translations":[{"text":"The new era is this future\nChange the world","to":"en"}],"detectedLanguage":{"language":"ja"}},{"inputTransliteration":"Shin jidai wa kono mirai da\nSekaijuu no zenbu kaete","script":"Latn"}]"#.to_string(),
            ),
            // Song 2 (Translate EN->ES): Unison/gtx/clients5 all in cooldown (0 HTTP hits!) -> Bing 503 -> MyMemory 200
            status_resp(503),
            ok_json(
                r#"{"responseData":{"translatedText":"Sigo en pie\nComo un sobreviviente","detectedLanguage":"en"},"quotaFinished":false,"responseStatus":200}"#.to_string(),
            ),
        ]));

        let translator = LyricsTranslator::new(http.clone(), None);

        let rom = translator
            .romanize(
                "ja::bing",
                &svec(&["新時代はこの未来だ", "世界中の全部変えて"]),
            )
            .unwrap();
        assert_eq!(rom.status, LyricsTransformStatus::Ready);
        assert_eq!(
            rom.lines,
            svec(&["Shin jidai wa kono mirai da", "Sekaijuu no zenbu kaete"])
        );
        assert!(!rom.lines.iter().any(|l| line_has_non_latin(l)));

        let tr = translator
            .translate(
                "en::mymem",
                &svec(&["I'm still standing", "Like a survivor"]),
                "es",
            )
            .unwrap();
        assert_eq!(tr.status, LyricsTransformStatus::Ready);
        assert_eq!(tr.lines, svec(&["Sigo en pie", "Como un sobreviviente"]));

        let reqs = http.requests.lock().unwrap();
        assert_eq!(reqs.len(), 7);
        assert!(reqs[4].url.contains("bing.com/ttranslatev3"));
        assert!(reqs[4]
            .body
            .as_deref()
            .unwrap_or("")
            .contains("fromLang=ja"));
        assert!(reqs[6].url.contains("api.mymemory.translated.net/get"));
    }

    #[test]
    fn covers_bing_session_errors_expiry_retry_split_and_romanize_rescue() {
        // Script detection & Bing language code helpers
        assert_eq!(
            detect_script_source_lang(&svec(&["שלום"]), false),
            Some("iw")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["नमस्ते"]), false),
            Some("hi")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["สวัสดี"]), false),
            Some("th")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["Привет"]), false),
            Some("ru")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["Αθήνα"]), false),
            Some("el")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["مرحبا"]), false),
            Some("ar")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["世界"]), false),
            Some("zh-CN")
        );
        assert_eq!(
            detect_script_source_lang(&svec(&["世界"]), true),
            Some("ja")
        );
        assert_eq!(detect_script_source_lang(&svec(&["Hello"]), false), None);

        assert_eq!(bing_lang_from_script(Some("zh-CN")), "zh-Hans");
        assert_eq!(bing_lang_from_script(Some("iw")), "he");
        assert_eq!(bing_lang_from_script(Some("ja")), "ja");
        assert_eq!(bing_lang_from_script(None), "auto-detect");
        assert_eq!(bing_target_lang("zh-CN"), "zh-Hans");
        assert_eq!(bing_target_lang("zh-TW"), "zh-Hant");
        assert_eq!(bing_target_lang("iw"), "he");
        assert_eq!(bing_target_lang("es"), "es");

        // `parse_bing_v3_response` edge cases
        assert!(matches!(
            parse_bing_v3_response(
                "not-json",
                1,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::Malformed("invalid_json")
        ));
        assert!(matches!(
            parse_bing_v3_response(
                r#"{"statusCode":205}"#,
                1,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::SessionExpired
        ));
        assert!(matches!(
            parse_bing_v3_response(
                r#"{"statusCode":500}"#,
                1,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::Malformed("error_object")
        ));
        assert!(matches!(
            parse_bing_v3_response(
                "123",
                1,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::Malformed("missing_root_array")
        ));
        assert!(matches!(
            parse_bing_v3_response("[]", 1, LyricsTransformMode::Translate, "auto-detect", "es"),
            BingParseOutcome::Malformed("empty_root_array")
        ));
        assert!(matches!(
            parse_bing_v3_response(
                "[{}]",
                1,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::Malformed("missing_output_field")
        ));
        assert!(matches!(
            parse_bing_v3_response(
                r#"[{"translations":[{"text":"Hola","to":"es"}],"detectedLanguage":{"language":"es"}}]"#,
                1,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::SameLanguage { .. }
        ));
        assert!(matches!(
            parse_bing_v3_response(
                r#"[{"translations":[{"text":"A\nB\nC","to":"es"}],"detectedLanguage":{"language":"en"}}]"#,
                2,
                LyricsTransformMode::Translate,
                "auto-detect",
                "es"
            ),
            BingParseOutcome::CountMismatch { got: 3 }
        ));
        assert!(matches!(
            parse_bing_v3_response(
                r#"[{"translations":[{"text":"Hola","to":"es"}]}]"#,
                1,
                LyricsTransformMode::Translate,
                "en",
                "es"
            ),
            BingParseOutcome::Ready {
                detected_lang: Some(ref lang),
                ..
            } if lang == "en"
        ));
        assert!(parse_bing_translator_session("no-ig-here").is_none());
        assert!(parse_bing_translator_session(r#"IG:"ABC";no-params"#).is_none());
        assert!(parse_bing_translator_session(
            r#"IG:"";params_AbusePreventionHelper = [123,"tok"]"#
        )
        .is_none());
        assert!(parse_bing_translator_session(
            r#"IG:"ABC";params_AbusePreventionHelper = [abc,"tok"]"#
        )
        .is_none());
        assert!(parse_bing_translator_session(
            r#"IG:"ABC";params_AbusePreventionHelper = [123,""]"#
        )
        .is_none());

        let bing_html =
            r#"<html>IG:"IG1";var params_AbusePreventionHelper = [1700,"tok1",3600000];</html>"#;
        let bing_html2 =
            r#"<html>IG:"IG2";var params_AbusePreventionHelper = [1701,"tok2",3600000];</html>"#;
        let net_err = || {
            Err(PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            })
        };

        let http = Arc::new(MockHttp::new(vec![
            // acquire_bing_session: 500, transport error, missing token, valid HTML
            status_resp(500),
            net_err(),
            ok_json("<html>no tokens</html>".to_string()),
            ok_json(bing_html.to_string()),
            // try_bing_chunk_with_sl: session expired -> refresh HTML -> success
            ok_json(r#"{"statusCode":205}"#.to_string()),
            ok_json(bing_html2.to_string()),
            ok_json(
                r#"[{"translations":[{"text":"Hola","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
            // session expired twice -> Failed
            ok_json(r#"{"statusCode":401}"#.to_string()),
            ok_json(bing_html2.to_string()),
            ok_json(r#"{"statusCode":401}"#.to_string()),
            // Bing 429 -> RateLimited
            status_resp(429),
            // Bing transport error -> Failed
            net_err(),
            // Bing malformed JSON -> Failed
            ok_json("bad-json".to_string()),
            // Bing SameLanguage
            ok_json(
                r#"[{"translations":[{"text":"Hola","to":"es"}],"detectedLanguage":{"language":"es"}}]"#
                    .to_string(),
            ),
            // Bing CountMismatch on 2 lines -> binary split into 1+1
            ok_json(
                r#"[{"translations":[{"text":"Solo una linea","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
            ok_json(
                r#"[{"translations":[{"text":"Uno","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
            ok_json(
                r#"[{"translations":[{"text":"Dos","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
            // Bing Romanize residual kanji on line 2 -> single-line rescue succeeds
            ok_json(
                r#"[{"translations":[{"text":"A\nB","to":"en"}]},{"inputTransliteration":"Shin jidai\n世界","script":"Latn"}]"#
                    .to_string(),
            ),
            ok_json(
                r#"[{"translations":[{"text":"World","to":"en"}],"detectedLanguage":{"language":"ja"}},{"inputTransliteration":"Sekai","script":"Latn"}]"#
                    .to_string(),
            ),
        ]));

        let translator = LyricsTranslator::new(http, None);
        assert!(translator.acquire_bing_session(true).is_none());
        assert!(translator.acquire_bing_session(true).is_none());
        assert!(translator.acquire_bing_session(true).is_none());
        assert!(translator.acquire_bing_session(true).is_some());
        // Cached reuse without extra HTTP call
        assert!(translator.acquire_bing_session(false).is_some());

        assert!(matches!(
            translator.try_bing_chunk_with_rescue(&svec(&["Hello"]), 0, LyricsTransformMode::Translate, "es", false),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Hola"])
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(
                &svec(&["Hello"]),
                0,
                LyricsTransformMode::Translate,
                "es",
                false
            ),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(
                &svec(&["Hello"]),
                0,
                LyricsTransformMode::Translate,
                "es",
                false
            ),
            ChunkAttempt::RateLimited(_)
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(
                &svec(&["Hello"]),
                0,
                LyricsTransformMode::Translate,
                "es",
                false
            ),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(
                &svec(&["Hello"]),
                0,
                LyricsTransformMode::Translate,
                "es",
                false
            ),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(
                &svec(&["Hola"]),
                0,
                LyricsTransformMode::Translate,
                "es",
                false
            ),
            ChunkAttempt::SameLanguage { .. }
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(&svec(&["One", "Two"]), 0, LyricsTransformMode::Translate, "es", false),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Uno", "Dos"])
        ));
        assert!(matches!(
            translator.try_bing_chunk_with_rescue(&svec(&["新時代", "世界"]), 0, LyricsTransformMode::Romanize, "en", true),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Shin jidai", "Sekai"])
        ));
    }

    #[test]
    fn covers_mymemory_edge_cases_subchunk_merges_and_google_clients5_rescues() {
        let net_err = || {
            Err(PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            })
        };

        // `merge_subchunk_attempts` matrix
        let sl = |l: &str| ChunkAttempt::SameLanguage {
            detected_lang: Some(l.to_string()),
        };
        let ready = |xs: &[&str]| ChunkAttempt::Ready {
            lines: svec(xs),
            detected_lang: Some("en".to_string()),
        };
        assert!(matches!(
            merge_subchunk_attempts(sl("es"), sl("es"), &svec(&["a"]), &svec(&["b"])),
            ChunkAttempt::SameLanguage { .. }
        ));
        assert!(matches!(
            merge_subchunk_attempts(ready(&["A"]), sl("es"), &svec(&["a"]), &svec(&["b"])),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["A", "b"])
        ));
        assert!(matches!(
            merge_subchunk_attempts(sl("es"), ready(&["B"]), &svec(&["a"]), &svec(&["b"])),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["a", "B"])
        ));
        assert!(matches!(
            merge_subchunk_attempts(
                ChunkAttempt::RateLimited(PlaybackError::RateLimited {
                    provider: ProviderId::YouTube,
                    retry_after_ms: None,
                    recoverable: true,
                }),
                ChunkAttempt::Failed,
                &svec(&["a"]),
                &svec(&["b"]),
            ),
            ChunkAttempt::RateLimited(_)
        ));
        assert!(matches!(
            merge_subchunk_attempts(
                ChunkAttempt::Failed,
                ready(&["B"]),
                &svec(&["a"]),
                &svec(&["b"])
            ),
            ChunkAttempt::Failed
        ));

        // MyMemory edge cases
        let long_a = "a".repeat(260);
        let long_b = "b".repeat(260);
        let http_mm = Arc::new(MockHttp::new(vec![
            // Over 450 chars -> auto-split into 2 requests
            ok_json(r#"{"responseData":{"translatedText":"uno","detectedLanguage":"en"},"responseStatus":200}"#.to_string()),
            ok_json(r#"{"responseData":{"translatedText":"dos","detectedLanguage":"en"},"responseStatus":200}"#.to_string()),
            // transport error, 429, 500, invalid json, quotaFinished, api_error, missing translatedText
            net_err(),
            status_resp(429),
            status_resp(500),
            ok_json("not-json".to_string()),
            ok_json(r#"{"quotaFinished":true,"responseStatus":200}"#.to_string()),
            ok_json(r#"{"responseStatus":403,"responseData":{"translatedText":"err"}}"#.to_string()),
            ok_json(r#"{"responseStatus":200,"responseData":{}}"#.to_string()),
            // SameLanguage
            ok_json(r#"{"responseStatus":200,"responseData":{"translatedText":"Hola","detectedLanguage":"es"}}"#.to_string()),
            // CountMismatch on 2 lines -> binary split
            ok_json(r#"{"responseStatus":200,"responseData":{"translatedText":"Solo uno","detectedLanguage":"en"}}"#.to_string()),
            ok_json(r#"{"responseStatus":200,"responseData":{"translatedText":"Uno","detectedLanguage":"en"}}"#.to_string()),
            ok_json(r#"{"responseStatus":200,"responseData":{"translatedText":"Dos","detectedLanguage":"en"}}"#.to_string()),
        ]));
        let tr_mm = LyricsTranslator::new(http_mm, None);
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&[long_a, long_b], 0, "es"),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["uno", "dos"])
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::RateLimited(_)
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["x"]), 0, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["Hola"]), 0, "es"),
            ChunkAttempt::SameLanguage { .. }
        ));
        assert!(matches!(
            tr_mm.try_mymemory_chunk(&svec(&["One", "Two"]), 0, "es"),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Uno", "Dos"])
        ));

        // Empty / skippable-only lyrics return Unavailable; Latin-only Romanize returns AlreadyRomanized
        let empty_only = svec(&["", "•••", "   "]);
        let rom_empty = tr_mm.romanize("k::empty_rom", &empty_only).unwrap();
        assert_eq!(rom_empty.status, LyricsTransformStatus::Unavailable);
        let tr_empty = tr_mm.translate("k::empty_tr", &empty_only, "es").unwrap();
        assert_eq!(tr_empty.status, LyricsTransformStatus::Unavailable);
        let rom_latin = tr_mm
            .romanize("k::latin_rom", &svec(&["Hello world"]))
            .unwrap();
        assert_eq!(rom_latin.status, LyricsTransformStatus::AlreadyRomanized);

        // Unison errors (transport, 429, missing field, SameLanguage) + Google whole-chunk
        // script_sl retry + single-line rescue + clients5 string-array response
        let http_ug = Arc::new(MockHttp::new(vec![
            // Unison transport, 429, missing field, SameLanguage
            net_err(),
            status_resp(429),
            ok_json(r#"{"detectedLang":"en"}"#.to_string()),
            ok_json(r#"{"translation":["Hola"],"detectedLang":"es"}"#.to_string()),
            // Google gtx Romanize 2 lines: sl=auto leaves both kanji -> retry sl=ja fixes line 1 -> single-line rescue fixes line 2
            ok_json(r#"[[[null,null,null,"新時代\n世界"]],null,"ja"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"Shin jidai\n世界"]],null,"ja"]"#.to_string()),
            // rescue_single_romanize_line tries "ja" (still kanji) then "zh-CN" (clean!)
            ok_json(r#"[[[null,null,null,"世界"]],null,"ja"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"Shijie"]],null,"zh-CN"]"#.to_string()),
            // Google gtx transport error
            net_err(),
            // clients5 string-array response
            ok_json(r#"["Hola","Mundo"]"#.to_string()),
        ]));
        let tr_ug = LyricsTranslator::new(http_ug, None);
        assert!(matches!(
            tr_ug.try_unison_chunk(&svec(&["Hi"]), 0, LyricsTransformMode::Translate, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_ug.try_unison_chunk(&svec(&["Hi"]), 0, LyricsTransformMode::Translate, "es"),
            ChunkAttempt::RateLimited(_)
        ));
        assert!(matches!(
            tr_ug.try_unison_chunk(&svec(&["Hi"]), 0, LyricsTransformMode::Translate, "es"),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_ug.try_unison_chunk(&svec(&["Hola"]), 0, LyricsTransformMode::Translate, "es"),
            ChunkAttempt::SameLanguage { .. }
        ));
        assert!(matches!(
            tr_ug.try_google_chunk_with_rescue(
                GoogleEndpoint::Gtx,
                &svec(&["新時代", "世界"]),
                0,
                LyricsTransformMode::Romanize,
                "en",
                true
            ),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Shin jidai", "Shijie"])
        ));
        assert!(matches!(
            tr_ug.try_google_chunk_with_sl(
                GoogleEndpoint::Gtx,
                &svec(&["Hi"]),
                0,
                LyricsTransformMode::Translate,
                "auto",
                "es"
            ),
            ChunkAttempt::Failed
        ));
        assert!(matches!(
            tr_ug.try_google_chunk_with_sl(
                GoogleEndpoint::Clients5,
                &svec(&["Hello", "World"]),
                0,
                LyricsTransformMode::Translate,
                "auto",
                "es"
            ),
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Hola", "Mundo"])
        ));
        assert!(extract_google_text_and_lang(
            &serde_json::json!(123),
            LyricsTransformMode::Translate
        )
        .is_err());
    }

    #[test]
    fn covers_tier_cascade_residual_escalation_same_language_and_rate_limits() {
        let bing_html =
            r#"<html>IG:"IGX";var params_AbusePreventionHelper = [1705,"tokX",3600000];</html>"#;
        let http = Arc::new(MockHttp::new(vec![
            // Case 1 (Romanize residual escalation): Unison residual kanji -> gtx (auto + ja + zh-CN) residual -> clients5 (auto + ja + zh-CN) residual -> Bing init + clean romaji
            ok_json(r#"{"romanization":["世界"],"detectedLang":"ja"}"#.to_string()),
            ok_json(r#"[[[null,null,null,"世界"]],null,"ja"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"世界"]],null,"ja"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"世界"]],null,"zh-CN"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"世界"]],null,"ja"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"世界"]],null,"ja"]"#.to_string()),
            ok_json(r#"[[[null,null,null,"世界"]],null,"zh-CN"]"#.to_string()),
            ok_json(bing_html.to_string()),
            ok_json(
                r#"[{"translations":[{"text":"World","to":"en"}],"detectedLanguage":{"language":"ja"}},{"inputTransliteration":"Sekai","script":"Latn"}]"#
                    .to_string(),
            ),
            // Case 2 (Translate clients5 SameLanguage): Unison 429 -> gtx 429 -> clients5 SameLanguage
            status_resp(429),
            status_resp(429),
            ok_json(r#"[["Hola","es"]]"#.to_string()),
            // Case 3 (Translate Bing SameLanguage): Unison/gtx in cooldown -> clients5 503 -> Bing SameLanguage (uses cached Bing session)
            status_resp(503),
            ok_json(
                r#"[{"translations":[{"text":"Hola","to":"es"}],"detectedLanguage":{"language":"es"}}]"#
                    .to_string(),
            ),
            // Case 4 (Translate MyMemory SameLanguage): Unison/gtx/clients5 in cooldown -> Bing 429 -> MyMemory SameLanguage
            status_resp(429),
            ok_json(
                r#"{"responseStatus":200,"responseData":{"translatedText":"Hola","detectedLanguage":"es"}}"#
                    .to_string(),
            ),
            // Case 5 (Translate MyMemory 429): Unison/gtx/clients5/Bing in cooldown -> MyMemory 429 -> last-resort retries
            status_resp(429),
            status_resp(429),
            status_resp(429),
            status_resp(503),
            status_resp(429),
        ]));

        let tr = LyricsTranslator::new(http, None);

        let rom = tr.romanize("esc::ja", &svec(&["世界"])).unwrap();
        assert_eq!(rom.status, LyricsTransformStatus::Ready);
        assert_eq!(rom.lines, svec(&["Sekai"]));

        let same_c5 = tr.translate("same::c5", &svec(&["Hola"]), "es").unwrap();
        assert_eq!(same_c5.status, LyricsTransformStatus::SameLanguage);

        let same_bing = tr.translate("same::bing", &svec(&["Hola"]), "es").unwrap();
        assert_eq!(same_bing.status, LyricsTransformStatus::SameLanguage);

        let same_mm = tr.translate("same::mm", &svec(&["Hola"]), "es").unwrap();
        assert_eq!(same_mm.status, LyricsTransformStatus::SameLanguage);

        assert!(matches!(
            tr.translate("rl::mm", &svec(&["Hello"]), "es"),
            Err(PlaybackError::RateLimited { .. })
        ));
    }

    #[test]
    fn provider_cooldown_skips_dead_providers_reactives_after_ttl_and_allows_last_resort_when_bing_fails(
    ) {
        let now = Arc::new(AtomicU64::new(1_000));
        let now_clone = Arc::clone(&now);
        let bing_html = r#"<html>IG:"IG_CD";var params_AbusePreventionHelper = [1710,"tok_cd",3600000];</html>"#;
        let bing_html2 = r#"<html>IG:"IG_CD2";var params_AbusePreventionHelper = [1711,"tok_cd2",3600000];</html>"#;

        let http = Arc::new(MockHttp::new(vec![
            // Call 1 (t=1_000): Unison 503 -> gtx 429 -> clients5 429 -> Bing init + 200
            status_resp(503),
            status_resp(429),
            status_resp(429),
            ok_json(bing_html.to_string()),
            ok_json(
                r#"[{"translations":[{"text":"Mundo","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
            // Call 2 (t=60_000, inside 10-min cooldown): MUST jump straight to Bing v3 (0 hits to Unison/Google!)
            ok_json(
                r#"[{"translations":[{"text":"Cielo","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
            // Call 3 (t=120_000, Bing fails 500, MyMemory fails 503): no live alternative left,
            // so last-resort retries cooled-down Unison -> succeeds and clears Unison cooldown
            status_resp(500),
            status_resp(503),
            ok_json(r#"{"translation":["Sol"],"detectedLang":"en"}"#.to_string()),
            // Call 4 (t=602_000, past 10-min cooldown for gtx/clients5): Unison fails 500 -> gtx is reactivated!
            status_resp(500),
            ok_json(r#"[[["Estrella","Star",null,null]],null,"en"]"#.to_string()),
            // Also cover Bing HTTP 401 session refresh (session from t=1_000 expired at t=602_000)
            ok_json(bing_html.to_string()),
            Ok(HttpResponse {
                status: 401,
                headers: Vec::new(),
                body: String::new(),
            }),
            ok_json(bing_html2.to_string()),
            ok_json(
                r#"[{"translations":[{"text":"Luna","to":"es"}],"detectedLanguage":{"language":"en"}}]"#
                    .to_string(),
            ),
        ]));

        let tr = LyricsTranslator::with_all_endpoints(
            http.clone(),
            None,
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            BING_TRANSLATOR_PAGE_URL,
            BING_TRANSLATE_V3_URL,
            MYMEMORY_TRANSLATE_URL,
            Arc::new(move || now_clone.load(Ordering::Relaxed)),
        )
        .with_cooldown_ttl_ms(600_000);

        // Call 1 trips Unison (503), gtx (429), clients5 (429) and succeeds on Bing
        let r1 = tr.translate("cd::1", &svec(&["World"]), "es").unwrap();
        assert_eq!(r1.lines, svec(&["Mundo"]));
        assert_eq!(http.requests.lock().unwrap().len(), 5);

        // Call 2 MUST make only 1 HTTP request (straight to Bing v3, reusing cached session)
        now.store(60_000, Ordering::Relaxed);
        let r2 = tr.translate("cd::2", &svec(&["Sky"]), "es").unwrap();
        assert_eq!(r2.lines, svec(&["Cielo"]));
        {
            let reqs = http.requests.lock().unwrap();
            assert_eq!(reqs.len(), 6);
            assert!(reqs[5].url.contains("bing.com/ttranslatev3"));
        }

        // Call 3: Bing fails (500) -> MyMemory fails (503) -> last-resort retries Unison and succeeds (clears Unison cooldown)
        now.store(120_000, Ordering::Relaxed);
        let r3 = tr.translate("cd::3", &svec(&["Sun"]), "es").unwrap();
        assert_eq!(r3.lines, svec(&["Sol"]));
        {
            let reqs = http.requests.lock().unwrap();
            assert_eq!(reqs.len(), 9);
            assert!(reqs[6].url.contains("bing.com/ttranslatev3"));
            assert!(reqs[7].url.contains("api.mymemory.translated.net"));
            assert!(reqs[8].url.contains("unison.betterlyrics.org"));
        }

        // Call 4: After 10-min TTL expires, gtx is reactivated
        now.store(602_000, Ordering::Relaxed);
        let r4 = tr.translate("cd::4", &svec(&["Star"]), "es").unwrap();
        assert_eq!(r4.lines, svec(&["Estrella"]));
        {
            let reqs = http.requests.lock().unwrap();
            assert_eq!(reqs.len(), 11);
            assert!(reqs[10].url.contains("translate.googleapis.com"));
        }

        // Direct Bing HTTP 401 triggers session refresh and succeeds
        let bing_retry = tr.try_bing_chunk_with_rescue(
            &svec(&["Moon"]),
            0,
            LyricsTransformMode::Translate,
            "es",
            false,
        );
        assert!(matches!(
            bing_retry,
            ChunkAttempt::Ready { ref lines, .. } if lines == &svec(&["Luna"])
        ));
    }

    #[test]
    fn long_japanese_song_60_plus_lines_romanizes_with_zero_residual_kanji_and_mid_song_session_refresh(
    ) {
        let now = Arc::new(AtomicU64::new(50_000));
        let now_clone = Arc::clone(&now);
        let shared_cooldowns = Arc::new(ProviderCooldowns::new(600_000));
        // Pre-trip Unison + Google to simulate steady-state v0.4.1 direct-to-Bing path
        shared_cooldowns.trip(TranslateProvider::Unison, 50_000, None);
        shared_cooldowns.trip(TranslateProvider::GoogleGtx, 50_000, None);
        shared_cooldowns.trip(TranslateProvider::GoogleClients5, 50_000, None);

        // Build 64 unique Japanese lines with literary compound Kanji
        let ja_lines: Vec<String> = (0..64)
            .map(|i| format!("永遠の黎明に響く希望の旋律第{i}章"))
            .collect();
        let chunks = build_encoded_chunks(
            &ja_lines,
            DEFAULT_CJK_ROMANIZE_MAX_LINES,
            DEFAULT_CJK_ROMANIZE_MAX_ENCODED_BYTES,
        );
        assert!(
            chunks.len() >= 11,
            "expected tighter CJK chunking for 64 lines, got {}",
            chunks.len()
        );

        let bing_html1 = r#"<html>IG:"IG_LONG_1";var params_AbusePreventionHelper = [1800,"tok_l1",3600000];</html>"#;
        let bing_html2 = r#"<html>IG:"IG_LONG_2";var params_AbusePreventionHelper = [1801,"tok_l2",3600000];</html>"#;

        let mut responses: Vec<Result<HttpResponse, PlaybackError>> =
            vec![ok_json(bing_html1.to_string())];
        let mut line_counter = 0usize;
        for (ci, ch) in chunks.iter().enumerate() {
            if ci == 5 {
                // Mid-song session expiration (`statusCode: 205`) -> must refresh cleanly!
                responses.push(ok_json(r#"{"statusCode":205}"#.to_string()));
                responses.push(ok_json(bing_html2.to_string()));
            }
            if ci == 8 && ch.len() > 1 {
                // Simulate omitted `inputTransliteration` on a multi-line batch -> triggers bisection!
                responses.push(ok_json(
                    r#"[{"translations":[{"text":"x","to":"en"}],"detectedLanguage":{"language":"ja"}}]"#
                        .to_string(),
                ));
                let mid = ch.len() / 2;
                let left_rom = (line_counter..line_counter + mid)
                    .map(|k| format!("Eien no reimei ni hibiku kibou no senritsu dai {k} shou"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let right_rom = (line_counter + mid..line_counter + ch.len())
                    .map(|k| format!("Eien no reimei ni hibiku kibou no senritsu dai {k} shou"))
                    .collect::<Vec<_>>()
                    .join("\n");
                responses.push(ok_json(
                    serde_json::json!([
                        {"translations":[{"text":"t","to":"en"}],"detectedLanguage":{"language":"ja"}},
                        {"inputTransliteration": left_rom, "script": "Latn"}
                    ])
                    .to_string(),
                ));
                responses.push(ok_json(
                    serde_json::json!([
                        {"translations":[{"text":"t","to":"en"}],"detectedLanguage":{"language":"ja"}},
                        {"inputTransliteration": right_rom, "script": "Latn"}
                    ])
                    .to_string(),
                ));
                line_counter += ch.len();
                continue;
            }
            let rom_lines: Vec<String> = (line_counter..line_counter + ch.len())
                .map(|k| {
                    if ci == 2 && k == line_counter {
                        // Inject residual Kanji on one line to exercise isolated `fromLang=ja` retry
                        format!("Eien no 黎明 ni hibiku kibou no senritsu dai {k} shou")
                    } else {
                        format!("Eien no reimei ni hibiku kibou no senritsu dai {k} shou")
                    }
                })
                .collect();
            responses.push(ok_json(
                serde_json::json!([
                    {"translations":[{"text":"t","to":"en"}],"detectedLanguage":{"language":"ja"}},
                    {"inputTransliteration": rom_lines.join("\n"), "script": "Latn"}
                ])
                .to_string(),
            ));
            if ci == 2 {
                // Isolated `fromLang=ja` rescue succeeds!
                let rescued =
                    format!("Eien no reimei ni hibiku kibou no senritsu dai {line_counter} shou");
                responses.push(ok_json(
                    serde_json::json!([
                        {"translations":[{"text":"t","to":"en"}],"detectedLanguage":{"language":"ja"}},
                        {"inputTransliteration": rescued, "script": "Latn"}
                    ])
                    .to_string(),
                ));
            }
            line_counter += ch.len();
        }

        let http = Arc::new(MockHttp::new(responses));
        let tr = LyricsTranslator::with_all_endpoints(
            http.clone(),
            None,
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            BING_TRANSLATOR_PAGE_URL,
            BING_TRANSLATE_V3_URL,
            MYMEMORY_TRANSLATE_URL,
            Arc::new(move || now_clone.load(Ordering::Relaxed)),
        )
        .with_cooldowns(shared_cooldowns);

        let res = tr.romanize("ja::long64", &ja_lines).unwrap();
        assert_eq!(res.status, LyricsTransformStatus::Ready);
        assert_eq!(res.lines.len(), 64);
        assert_eq!(res.detected_lang.as_deref(), Some("ja"));
        for (i, line) in res.lines.iter().enumerate() {
            assert!(
                !line_has_non_latin(line),
                "residual non-Latin at line {i}: {line:?}"
            );
            assert!(line.contains("reimei"));
        }

        // Verify 0 HTTP requests went to Unison or Google
        let reqs = http.requests.lock().unwrap();
        assert!(reqs.iter().all(|r| r.url.contains("bing.com")));
    }

    #[cfg(feature = "http-client")]
    #[test]
    #[ignore = "live network probe against real Unison, Google, Bing v3, and MyMemory"]
    fn live_probe_translation_and_kanji_romanization() {
        use crate::providers::http_client::RustlsHttpClient;
        use std::time::Instant;

        let http = Arc::new(RustlsHttpClient::new());
        let translator = LyricsTranslator::new(http, None);

        let en_lines = svec(&[
            "I'm still standing, better than I ever did",
            "Looking like a true survivor",
            "•••",
            "Don't stop believing, hold on to that feeling",
        ]);
        let t0 = Instant::now();
        let tr = translator.translate("live::en", &en_lines, "es").unwrap();
        let first_ms = t0.elapsed().as_millis();
        println!(
            "[LIVE] TRANSLATE EN->ES (cold={first_ms}ms): status={:?} detected={:?} lines={:?}",
            tr.status, tr.detected_lang, tr.lines
        );
        assert_eq!(tr.status, LyricsTransformStatus::Ready);
        assert_eq!(tr.lines.len(), en_lines.len());
        assert!(!tr.lines[0].is_empty());
        assert!(!tr.lines[1].is_empty());
        assert_eq!(tr.lines[2], "");
        assert!(!tr.lines[3].is_empty());

        // Second unique translation call (uncached key!) should skip cooled-down providers
        let en_lines_2 = svec(&[
            "Running through the night with a beating heart",
            "Waiting for the morning light to shine",
        ]);
        let t1 = Instant::now();
        let tr2 = translator
            .translate("live::en2", &en_lines_2, "es")
            .unwrap();
        let warm_ms = t1.elapsed().as_millis();
        println!(
            "[LIVE] TRANSLATE EN->ES (cooldown={warm_ms}ms): status={:?} detected={:?} lines={:?}",
            tr2.status, tr2.detected_lang, tr2.lines
        );
        assert_eq!(tr2.status, LyricsTransformStatus::Ready);
        assert_eq!(tr2.lines.len(), en_lines_2.len());

        // Long Japanese block with dense literary Kanji (50+ lines)
        let ja_lines = svec(&[
            "新時代はこの未来だ",
            "世界中の全部変えてしまえば",
            "夢を見たいのなら今すぐ",
            "永遠の黎明に響く希望の旋律",
            "孤高の月に誓った揺るぎない約束",
            "静寂の淵で燃え上がる蒼い炎",
            "記憶の残響が胸の奥を貫く",
            "境界線を越えて蒼穹へ羽ばたく",
            "刹那の閃光が闇を切り裂いてゆく",
            "悠久の時を刻む星々の軌跡",
            "•••",
            "漆黒の空に浮かぶ幾千の灯火",
            "儚い願いを抱いて歩き出す",
            "運命の歯車が静かに回り始めた",
            "心の奥底に眠る真実の光",
            "揺れる水面に映る幻の面影",
            "遠い記憶の彼方から呼ぶ声",
            "嵐を越えた先に待つ暁の空",
            "言葉にできない想いが溢れ出す",
            "銀色の風が頬を撫でて通り過ぎる",
            "凍てつく大地に芽吹く小さな命",
            "•••",
            "迷いの霧を払い進むべき道へ",
            "傷跡さえも誇りに変えてゆける",
            "終わらない物語の扉を開いて",
            "琥珀色の夕暮れが街を染めていく",
            "交錯する視線と高鳴る鼓動",
            "失われた時を取り戻すために",
            "蒼い海に溶けていく夏の残像",
            "黄金色の稲穂が風に揺れていた",
            "深い森の中で見つけた古い地図",
            "夜明け前の静けさに耳を澄ます",
            "•••",
            "流星の尾が夜空に描く希望",
            "誰にも奪えない自由な翼で",
            "繰り返す季節の中で変わる景色",
            "優しい雨が乾いた心を潤す",
            "燃えるような夕陽に手を伸ばした",
            "透明な涙が頬を伝って落ちた",
            "見えない糸で結ばれた二つの影",
            "約束の場所で再び出会える日まで",
            "響き渡る鐘の音が朝を告げる",
            "未来を信じて踏み出す一歩",
            "•••",
            "果てしない地平線の向こう側へ",
            "幾重にも重なる想いを乗せて",
            "奇跡を待つのではなく創り出す",
            "嵐の夜にも消えない灯り",
            "夢の続きを今ここから描こう",
            "新たな時代が幕を開ける",
        ]);

        let t2 = Instant::now();
        let (rom, rom_logs) = capture_logs(|| translator.romanize("live::ja_long", &ja_lines));
        let rom = rom.unwrap();
        let rom_ms = t2.elapsed().as_millis();
        for (lvl, msg) in &rom_logs {
            println!("[LIVE-LOG {lvl:?}] {msg}");
        }
        println!(
            "[LIVE] ROMANIZE JA LONG ({} lines, {rom_ms}ms): status={:?} detected={:?} sample={:?}",
            ja_lines.len(),
            rom.status,
            rom.detected_lang,
            rom.lines.iter().take(4).collect::<Vec<_>>()
        );
        assert_eq!(rom.status, LyricsTransformStatus::Ready);
        assert_eq!(rom.lines.len(), ja_lines.len());
        let residual_count = rom
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line_has_non_latin(line))
            .count();
        println!("[LIVE] ROMANIZE JA LONG residual_non_latin={residual_count}");
        for (i, line) in rom.lines.iter().enumerate() {
            assert!(
                !line_has_non_latin(line),
                "residual non-Latin at line {i}: {line:?}"
            );
        }
        assert!(rom.lines[0].to_ascii_lowercase().contains("jidai"));
        assert!(rom.lines[1].to_ascii_lowercase().contains("sekai"));
        assert_eq!(rom.lines[10], "");

        // Test mixed ASCII digits + Japanese Kanji (the exact pattern that previously caused
        // Bing `/ttranslatev3` to drop `inputTransliteration` on songs like Nandemonaiya)
        let digit_lines = svec(&[
            "叶えたい夢も 今日で100個できたよ",
            "新時代はこの未来だ 第1章",
            "100% 君のことが好きだよ",
            "2026年の約束を忘れない",
        ]);
        let digit_rom = translator
            .romanize("live::ja_digits", &digit_lines)
            .unwrap();
        println!(
            "[LIVE] ROMANIZE JA DIGITS: status={:?} lines={:?}",
            digit_rom.status, digit_rom.lines
        );
        assert_eq!(digit_rom.status, LyricsTransformStatus::Ready);
        assert_eq!(digit_rom.lines.len(), digit_lines.len());
        for (i, line) in digit_rom.lines.iter().enumerate() {
            assert!(
                !line_has_non_latin(line),
                "residual non-Latin in digit line {i}: {line:?}"
            );
        }
        assert!(digit_rom.lines[0].contains("100"));
        assert!(digit_rom.lines[1].contains("1"));
        assert!(digit_rom.lines[2].contains("100%"));
        assert!(digit_rom.lines[3].contains("2026"));
    }

    #[cfg(feature = "http-client")]
    #[test]
    #[ignore = "live network probe fetching real Nandemonaiya lyrics and romanizing via LyricsTranslator"]
    fn live_probe_nandemonaiya_real_lyrics() {
        use crate::domain::{ProviderId, Track, TrackId};
        use crate::providers::http_client::RustlsHttpClient;
        use crate::providers::lyrics::lrclib::LrclibProvider;
        use crate::providers::lyrics::LyricsProvider;
        use std::time::Instant;

        let http: Arc<dyn HttpClient> = Arc::new(RustlsHttpClient::new());
        let lrclib = LrclibProvider::new(Arc::clone(&http));
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "probe_nandemonaiya".to_string(),
            },
            title: "Nandemonaiya".to_string(),
            artist: "RADWIMPS".to_string(),
            album: Some("Your Name.".to_string()),
            duration_ms: 344_000,
            artwork_url: None,
            explicit: false,
        };
        let (lyrics, source) = lrclib.fetch_lyrics(&track).expect("LRCLIB fetch failed");
        let lines: Vec<String> = lyrics.into_iter().map(|l| l.text).collect();
        println!(
            "[LIVE] NANDEMONAIYA source={source:?} total_lines={}",
            lines.len()
        );
        assert!(!lines.is_empty());

        let translator = LyricsTranslator::new(Arc::clone(&http), None);
        let t0 = Instant::now();
        let (rom, logs) = capture_logs(|| translator.romanize("live::nandemonaiya", &lines));
        let rom = rom.unwrap();
        let elapsed_ms = t0.elapsed().as_millis();
        for (lvl, msg) in &logs {
            println!("[LIVE-LOG {lvl:?}] {msg}");
        }
        let residual: Vec<(usize, &str, &str)> = lines
            .iter()
            .zip(rom.lines.iter())
            .enumerate()
            .filter_map(|(i, (src, out))| {
                if line_has_non_latin(out) {
                    Some((i, src.as_str(), out.as_str()))
                } else {
                    None
                }
            })
            .collect();
        println!(
            "[LIVE] NANDEMONAIYA ROMANIZE ({} lines, {elapsed_ms}ms): status={:?} detected={:?} residual={}",
            lines.len(),
            rom.status,
            rom.detected_lang,
            residual.len()
        );
        for (i, (src, out)) in lines.iter().zip(rom.lines.iter()).enumerate() {
            if src.contains("100") || line_has_non_latin(out) {
                println!("  [{i:02}] SRC={src:?} -> OUT={out:?}");
            }
        }
        assert_eq!(rom.status, LyricsTransformStatus::Ready);
        assert_eq!(rom.lines.len(), lines.len());
        assert!(
            residual.is_empty(),
            "residual non-Latin lines: {residual:?}"
        );
    }

    #[test]
    fn normalizes_ascii_digits_in_cjk_lines_for_bing_romanization() {
        assert_eq!(
            normalize_bing_romanize_line("叶えたい夢も 今日で100個できたよ"),
            "叶えたい夢も 今日で１００個できたよ"
        );
        assert_eq!(
            normalize_bing_romanize_line("新時代はこの未来だ 第1章"),
            "新時代はこの未来だ 第１章"
        );
        // Non-CJK lines remain untouched
        assert_eq!(normalize_bing_romanize_line("Track 100"), "Track 100");
        // Restoring full-width digits back to ASCII
        assert_eq!(
            restore_ascii_digits("Kanaetai yume mo kyou de １００ ko dekita yo"),
            "Kanaetai yume mo kyou de 100 ko dekita yo"
        );
        assert_eq!(
            restore_ascii_digits("Kanaetai yume mo kyou de 100 ko dekita yo"),
            "Kanaetai yume mo kyou de 100 ko dekita yo"
        );

        // Verify Bing POST body sends full-width digits while output returns ASCII digits
        let bing_html =
            r#"<html>IG:"IG_D";var params_AbusePreventionHelper = [1900,"tok_d",3600000];</html>"#;
        let cooldowns = Arc::new(ProviderCooldowns::new(600_000));
        cooldowns.trip(TranslateProvider::Unison, 10_000, None);
        cooldowns.trip(TranslateProvider::GoogleGtx, 10_000, None);
        cooldowns.trip(TranslateProvider::GoogleClients5, 10_000, None);

        let http = Arc::new(MockHttp::new(vec![
            ok_json(bing_html.to_string()),
            ok_json(
                r#"[{"translations":[{"text":"100 dreams","to":"en"}],"detectedLanguage":{"language":"ja"}},{"inputTransliteration":"Kanaetai yume mo kyou de １００ ko dekita yo","script":"Latn"}]"#
                    .to_string(),
            ),
        ]));
        let tr = LyricsTranslator::with_all_endpoints(
            http.clone(),
            None,
            UNISON_TRANSLATE_URL,
            GOOGLE_TRANSLATE_GTX_URL,
            GOOGLE_TRANSLATE_CLIENTS5_URL,
            BING_TRANSLATOR_PAGE_URL,
            BING_TRANSLATE_V3_URL,
            MYMEMORY_TRANSLATE_URL,
            Arc::new(|| 10_000),
        )
        .with_cooldowns(cooldowns);

        let res = tr
            .romanize("ja::digits", &svec(&["叶えたい夢も 今日で100個できたよ"]))
            .unwrap();
        assert_eq!(res.status, LyricsTransformStatus::Ready);
        assert_eq!(
            res.lines,
            svec(&["Kanaetai yume mo kyou de 100 ko dekita yo"])
        );

        let reqs = http.requests.lock().unwrap();
        let body = reqs[1].body.as_deref().unwrap_or("");
        assert!(body.contains(&percent_encode("１００")));
        assert!(!body.contains("=100") && !body.contains("%20100"));
    }
}
