use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::types::{LyricsTransformMode, LyricsTransformResult, LyricsTransformStatus};
use crate::domain::{PlaybackError, ProviderId};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::youtube::resilience::parse_retry_after_ms;
use crate::storage::MetadataSyncProvider;

use super::lrclib::{percent_encode, LRCLIB_USER_AGENT};

/// Primary batch romanization/translation endpoint (Unison / Better Lyrics).
pub const UNISON_TRANSLATE_URL: &str = "https://unison.betterlyrics.org/translate";

/// Secondary free translation/romanization endpoint (Google Translate `gtx`).
pub const GOOGLE_TRANSLATE_GTX_URL: &str = "https://translate.googleapis.com/translate_a/single";

/// Rate-limit fallback endpoint (Google Translate `clients5` / `dict-chrome-ex`).
pub const GOOGLE_TRANSLATE_CLIENTS5_URL: &str = "https://clients5.google.com/translate_a/single";

/// Unicode Private Use Area delimiter used to batch multiple lines in a single request.
pub const PUA_LINE_DELIMITER: &str = "\u{E000}0001\u{E001}";

/// Default HTTP connect/read timeout (10 seconds) for translation requests.
pub const DEFAULT_TRANSLATE_TIMEOUT_MS: u64 = 10_000;

const DELIMITER_CLOSING_ALT: &str = "\u{E000}0001\u{E000}";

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

/// Returns `true` when at least one alphabetic character in `lines` is outside
/// the Latin script (used to short-circuit romanization without network calls).
pub fn has_non_latin_letters(lines: &[String]) -> bool {
    lines
        .iter()
        .flat_map(|line| line.chars())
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

/// Translates and romanizes lyrics lines using Unison as primary provider,
/// Google Translate `gtx` as fallback, `clients5` (`dict-chrome-ex`) on HTTP `429`,
/// a local non-Latin Unicode guard, and SQLite 28-day caching.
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

    /// Runs romanization or translation with cache lookup and multi-tier fallback.
    pub fn transform(
        &self,
        canonical_key: &str,
        lines: &[String],
        mode: LyricsTransformMode,
        target_lang: &str,
    ) -> Result<LyricsTransformResult, PlaybackError> {
        let normalized_target = if mode == LyricsTransformMode::Romanize {
            "latn".to_string()
        } else {
            let trimmed = target_lang.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                "en".to_string()
            } else {
                trimmed
            }
        };

        if lines.is_empty() || lines.iter().all(|l| l.trim().is_empty()) {
            return Ok(LyricsTransformResult {
                mode,
                status: LyricsTransformStatus::Unavailable,
                target_lang: normalized_target,
                detected_lang: None,
                lines: Vec::new(),
            });
        }

        if mode == LyricsTransformMode::Romanize && !has_non_latin_letters(lines) {
            return Ok(LyricsTransformResult {
                mode,
                status: LyricsTransformStatus::AlreadyRomanized,
                target_lang: normalized_target,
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
                &normalized_target,
                &lines_hash,
                now_ms,
            ) {
                if let Ok(cached_lines) = serde_json::from_str::<Vec<String>>(&lines_json) {
                    if cached_lines.len() == lines.len() {
                        return Ok(LyricsTransformResult {
                            mode,
                            status: LyricsTransformStatus::Ready,
                            target_lang: normalized_target,
                            detected_lang,
                            lines: cached_lines,
                        });
                    }
                }
            }
        }

        // 1. Primary: Unison batch endpoint
        if let Some(outcome) = self.try_unison(lines, mode, &normalized_target) {
            if outcome.status == LyricsTransformStatus::Ready {
                self.store_cache(
                    canonical_key,
                    mode_str,
                    &normalized_target,
                    &lines_hash,
                    &outcome.lines,
                    outcome.detected_lang.as_deref(),
                    now_ms,
                );
            }
            return Ok(outcome);
        }

        // 2. Fallback: Google Translate `gtx` -> on 429/error fallback to `clients5`
        let google_outcome = self.try_google_with_fallback(lines, mode, &normalized_target)?;
        if let Some(outcome) = google_outcome {
            if outcome.status == LyricsTransformStatus::Ready {
                self.store_cache(
                    canonical_key,
                    mode_str,
                    &normalized_target,
                    &lines_hash,
                    &outcome.lines,
                    outcome.detected_lang.as_deref(),
                    now_ms,
                );
            }
            return Ok(outcome);
        }

        Ok(LyricsTransformResult {
            mode,
            status: LyricsTransformStatus::Unavailable,
            target_lang: normalized_target,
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

    fn try_unison(
        &self,
        lines: &[String],
        mode: LyricsTransformMode,
        target_lang: &str,
    ) -> Option<LyricsTransformResult> {
        let payload = UnisonTranslateRequest {
            lines,
            to: target_lang,
        };
        let body = serde_json::to_string(&payload).ok()?;
        let request = HttpRequest::post(&self.unison_url, body)
            .with_header("Content-Type", "application/json")
            .with_header("User-Agent", LRCLIB_USER_AGENT)
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let response = self.http.send(&request).ok()?;
        if response.status != 200 {
            return None;
        }
        let parsed: UnisonTranslateResponse = serde_json::from_str(&response.body).ok()?;
        if mode == LyricsTransformMode::Translate && parsed.needs_translation == Some(false) {
            return Some(LyricsTransformResult {
                mode,
                status: LyricsTransformStatus::SameLanguage,
                target_lang: target_lang.to_string(),
                detected_lang: parsed.detected_lang,
                lines: Vec::new(),
            });
        }

        let extracted = match mode {
            LyricsTransformMode::Romanize => parsed.romanization,
            LyricsTransformMode::Translate => parsed.translation,
        }?;
        if extracted.len() != lines.len() {
            return None;
        }
        Some(LyricsTransformResult {
            mode,
            status: LyricsTransformStatus::Ready,
            target_lang: target_lang.to_string(),
            detected_lang: parsed.detected_lang,
            lines: extracted,
        })
    }

    fn try_google_with_fallback(
        &self,
        lines: &[String],
        mode: LyricsTransformMode,
        target_lang: &str,
    ) -> Result<Option<LyricsTransformResult>, PlaybackError> {
        let joined = lines.join(PUA_LINE_DELIMITER);
        let dt = match mode {
            LyricsTransformMode::Romanize => "rm",
            LyricsTransformMode::Translate => "t",
        };
        let gtx_url = format!(
            "{}?client=gtx&sl=auto&tl={}&dt={dt}&q={}",
            self.google_gtx_url,
            percent_encode(target_lang),
            percent_encode(&joined),
        );
        let gtx_req = HttpRequest::get(gtx_url)
            .with_header("User-Agent", LRCLIB_USER_AGENT)
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        let mut saw_rate_limit = None;
        match self.http.get(&gtx_req) {
            Ok(resp) if resp.status == 200 => {
                if let Some(res) = parse_google_response(&resp.body, lines.len(), mode, target_lang)
                {
                    return Ok(Some(res));
                }
            }
            Ok(resp) if resp.status == 429 => {
                saw_rate_limit = Some(rate_limit_error(&resp));
            }
            _ => {}
        }

        // Fallback to clients5 (`dict-chrome-ex`) on 429 / error / unusable body
        let clients5_url = format!(
            "{}?client=dict-chrome-ex&sl=auto&tl={}&dt={dt}&q={}",
            self.google_clients5_url,
            percent_encode(target_lang),
            percent_encode(&joined),
        );
        let clients5_req = HttpRequest::get(clients5_url)
            .with_header("User-Agent", LRCLIB_USER_AGENT)
            .with_timeouts(DEFAULT_TRANSLATE_TIMEOUT_MS, DEFAULT_TRANSLATE_TIMEOUT_MS);

        match self.http.get(&clients5_req) {
            Ok(resp) if resp.status == 200 => {
                return Ok(parse_google_response(
                    &resp.body,
                    lines.len(),
                    mode,
                    target_lang,
                ));
            }
            Ok(resp) if resp.status == 429 => {
                return Err(rate_limit_error(&resp));
            }
            _ => {}
        }

        if let Some(err) = saw_rate_limit {
            return Err(err);
        }
        Ok(None)
    }
}

fn rate_limit_error(response: &HttpResponse) -> PlaybackError {
    PlaybackError::RateLimited {
        provider: ProviderId::YouTube,
        retry_after_ms: parse_retry_after_ms(response),
        recoverable: true,
    }
}

fn parse_google_response(
    body: &str,
    expected_len: usize,
    mode: LyricsTransformMode,
    target_lang: &str,
) -> Option<LyricsTransformResult> {
    let root: Value = serde_json::from_str(body).ok()?;
    let segments = root.get(0)?.as_array()?;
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

    if combined.is_empty() {
        return None;
    }

    let normalized_delim = combined.replace(DELIMITER_CLOSING_ALT, PUA_LINE_DELIMITER);
    let parts: Vec<String> = normalized_delim
        .split(PUA_LINE_DELIMITER)
        .map(|s| s.trim().to_string())
        .collect();
    if parts.len() != expected_len {
        return None;
    }

    if mode == LyricsTransformMode::Translate
        && detected_lang
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case(target_lang))
    {
        return Some(LyricsTransformResult {
            mode,
            status: LyricsTransformStatus::SameLanguage,
            target_lang: target_lang.to_string(),
            detected_lang,
            lines: Vec::new(),
        });
    }

    Some(LyricsTransformResult {
        mode,
        status: LyricsTransformStatus::Ready,
        target_lang: target_lang.to_string(),
        detected_lang,
        lines: parts,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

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

    #[test]
    fn non_latin_guard_and_hash_behave_deterministically() {
        assert!(!has_non_latin_letters(&svec(&[
            "Hello world",
            "Café naïve résumé",
            "123 !? ♪"
        ])));
        assert!(has_non_latin_letters(&svec(&["こんにちは世界"])));
        assert!(has_non_latin_letters(&svec(&["안녕하세요"])));
        assert!(has_non_latin_letters(&svec(&["Привет"])));
        assert!(has_non_latin_letters(&svec(&["مرحبا"])));

        let h1 = hash_lyrics_lines(&svec(&["a", "b"]));
        let h2 = hash_lyrics_lines(&svec(&["a", "b"]));
        let h3 = hash_lyrics_lines(&svec(&["b", "a"]));
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn romanize_short_circuits_latin_without_http() {
        let http = Arc::new(MockHttp::new(vec![]));
        let translator = LyricsTranslator::new(http.clone(), None);

        let res = translator.romanize("k", &svec(&["Just English"])).unwrap();
        assert_eq!(res.status, LyricsTransformStatus::AlreadyRomanized);
        assert!(res.lines.is_empty());
        assert!(http.requests.lock().unwrap().is_empty());

        let empty = translator.translate("k", &svec(&["   "]), "es").unwrap();
        assert_eq!(empty.status, LyricsTransformStatus::Unavailable);
        assert!(http.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn unison_returns_translation_romanization_and_same_language_and_caches() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let now = Arc::new(AtomicU64::new(10_000));
        let now_clone = Arc::clone(&now);
        let http = Arc::new(MockHttp::new(vec![
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "translation": ["Hola", "Mundo"],
                    "detectedLang": "en",
                    "needsTranslation": true
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "romanization": ["Konnichiwa", "Sekai"],
                    "detectedLang": "ja"
                })
                .to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: serde_json::json!({
                    "detectedLang": "es",
                    "needsTranslation": false
                })
                .to_string(),
            }),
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

        // Romanize non-Latin lines via Unison
        let ja_lines = svec(&["こんにちは", "世界"]);
        let r1 = translator.romanize("key::2", &ja_lines).unwrap();
        assert_eq!(r1.status, LyricsTransformStatus::Ready);
        assert_eq!(r1.lines, svec(&["Konnichiwa", "Sekai"]));

        // needsTranslation: false -> SameLanguage
        let same = translator
            .translate("key::3", &svec(&["Hola ya"]), "es")
            .unwrap();
        assert_eq!(same.status, LyricsTransformStatus::SameLanguage);
        assert_eq!(same.detected_lang.as_deref(), Some("es"));
    }

    #[test]
    fn falls_back_from_unison_to_google_gtx_and_to_clients5_on_429() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let http = Arc::new(MockHttp::new(vec![
            // 1. Translate: Unison 500 -> gtx 200 (with closing \uE000 variant)
            Ok(HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: format!(
                    r#"[[["Uno{DELIMITER_CLOSING_ALT}Dos","One Two",null,null]],null,"en"]"#
                ),
            }),
            // 2. Romanize: Unison 503 -> gtx 429 -> clients5 200
            Ok(HttpResponse {
                status: 503,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "15".to_string())],
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: format!(
                    r#"[[[null,null,null,"Annyeong{PUA_LINE_DELIMITER}Haseyo"]],null,"ko"]"#
                ),
            }),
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
        assert!(reqs[1].url.contains("client=gtx"));
        assert!(reqs[3].url.contains("client=gtx"));
        assert!(reqs[4].url.contains("client=dict-chrome-ex"));
    }

    #[test]
    fn rate_limit_and_malformed_responses_do_not_cache() {
        let store: Arc<dyn MetadataSyncProvider> =
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let http = Arc::new(MockHttp::new(vec![
            // Case 1: Unison fails, gtx 429, clients5 429 -> RateLimited error
            Ok(HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: String::new(),
            }),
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
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"translation":["only_one"]}"#.to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: format!(
                    r#"[[["Hola{PUA_LINE_DELIMITER}Adiós","Hola Adiós",null,null]],null,"es"]"#
                ),
            }),
            // Case 3: All fail with bad payloads -> Unavailable
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: "not-json".to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"[[["only_one",null,null,null]],null,"en"]"#.to_string(),
            }),
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: "[]".to_string(),
            }),
            // Case 4: gtx 429, clients5 500 -> returns original gtx RateLimited
            Ok(HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "12".to_string())],
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: String::new(),
            }),
        ]));

        let translator = LyricsTranslator::new(http, Some(store.clone()));
        let lines = svec(&["Line 1", "Line 2"]);

        assert!(matches!(
            translator.translate("k::rl", &lines, "es"),
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(8_000),
                ..
            })
        ));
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
