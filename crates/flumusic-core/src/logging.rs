use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use crate::domain::PlaybackError;

/// Maximum number of redacted diagnostic lines kept in memory for Settings export.
pub const MAX_DIAGNOSTIC_LOG_LINES: usize = 500;

/// Log severity levels emitted by `flumusic-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// Callback signature for platform log sinks (e.g. Android `logcat`).
pub type LogSinkFn = fn(LogLevel, &str);

static LOG_SINK: OnceLock<LogSinkFn> = OnceLock::new();
static DIAGNOSTIC_RING: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

fn diagnostic_ring() -> &'static Mutex<VecDeque<String>> {
    DIAGNOSTIC_RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_DIAGNOSTIC_LOG_LINES)))
}

fn level_tag(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO",
        LogLevel::Warn => "WARN",
        LogLevel::Error => "ERROR",
    }
}

/// Exports the bounded in-memory redacted diagnostics log for support / Settings sharing.
///
/// Every line is guaranteed to have passed [`redact_sensitive_text`] before entering the ring.
pub fn export_redacted_diagnostics() -> String {
    let guard = diagnostic_ring()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut out = String::from("Flumusic Redacted Diagnostics\n");
    out.push_str(&format!("Buffered entries: {}\n", guard.len()));
    for line in guard.iter() {
        out.push_str(line);
        out.push('\n');
    }
    out
}

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "sig",
    "s",
    "signature",
    "lsig",
    "token",
    "po_token",
    "potoken",
    "pot",
    "key",
    "api_key",
    "access_token",
    "auth",
    "authorization",
    "cookie",
    "visitor_data",
    "visitordata",
    "x-goog-visitor-id",
    "sp",
    "sparams",
    "password",
    "secret",
    "n",
];

#[cfg(test)]
thread_local! {
    static TEST_LOG_CAPTURE: std::cell::RefCell<Option<Vec<(LogLevel, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Captures logs emitted on the current thread during `f` for deterministic unit tests.
#[cfg(test)]
pub(crate) fn capture_logs<F: FnOnce() -> R, R>(f: F) -> (R, Vec<(LogLevel, String)>) {
    TEST_LOG_CAPTURE.with(|cell| {
        *cell.borrow_mut() = Some(Vec::new());
    });
    let result = f();
    let captured = TEST_LOG_CAPTURE.with(|cell| cell.borrow_mut().take().unwrap_or_default());
    (result, captured)
}

/// Registers the global platform log sink once.
///
/// Subsequent calls are harmless no-ops.
pub fn register_log_sink(sink: LogSinkFn) {
    let _ = LOG_SINK.set(sink);
}

/// Emits a log line to the registered platform log sink and redacted ring buffer.
pub fn emit(level: LogLevel, message: &str) {
    let safe_msg = redact_sensitive_text(message);
    {
        let mut ring = diagnostic_ring()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if ring.len() >= MAX_DIAGNOSTIC_LOG_LINES {
            ring.pop_front();
        }
        ring.push_back(format!("[{}] {}", level_tag(level), safe_msg));
    }
    if let Some(sink) = LOG_SINK.get() {
        sink(level, message);
    }
    #[cfg(test)]
    TEST_LOG_CAPTURE.with(|cell| {
        if let Some(buf) = cell.borrow_mut().as_mut() {
            buf.push((level, message.to_string()));
        }
    });
}

/// Emits a debug log line.
pub fn debug(message: &str) {
    emit(LogLevel::Debug, message);
}

/// Emits an info log line.
pub fn info(message: &str) {
    emit(LogLevel::Info, message);
}

/// Emits a warning log line.
pub fn warn(message: &str) {
    emit(LogLevel::Warn, message);
}

/// Emits an error log line.
pub fn error(message: &str) {
    emit(LogLevel::Error, message);
}

/// Returns the canonical variant name of a [`PlaybackError`] for diagnostics.
pub fn playback_error_variant(err: &PlaybackError) -> &'static str {
    match err {
        PlaybackError::NetworkUnavailable { .. } => "NetworkUnavailable",
        PlaybackError::StreamExpired { .. } => "StreamExpired",
        PlaybackError::SourceResolutionFailed { .. } => "SourceResolutionFailed",
        PlaybackError::RateLimited { .. } => "RateLimited",
        PlaybackError::DecodeFailed { .. } => "DecodeFailed",
        PlaybackError::AudioOutputUnavailable { .. } => "AudioOutputUnavailable",
        PlaybackError::AudioFocusDenied { .. } => "AudioFocusDenied",
        PlaybackError::InvalidQueueIndex { .. } => "InvalidQueueIndex",
        PlaybackError::StorageFailure { .. } => "StorageFailure",
        PlaybackError::LyricsUnavailable { .. } => "LyricsUnavailable",
        PlaybackError::InternalInvariantViolation { .. } => "InternalInvariantViolation",
    }
}

/// Safe boolean/numeric query flags extracted from a stream URL without exposing secret values.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StreamUrlFlags {
    pub itag: Option<u32>,
    pub has_pot_param: bool,
    pub has_n_param: bool,
    pub has_sig_param: bool,
    pub has_expire_param: bool,
    pub param_count: usize,
}

/// Extracts safe diagnostic metadata flags from a stream URL without exposing secret values.
pub fn inspect_stream_url_flags(raw_url: &str) -> StreamUrlFlags {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return StreamUrlFlags::default();
    }

    let (before_frag, _) = trimmed.split_once('#').unwrap_or((trimmed, ""));
    let Some((_, query)) = before_frag.split_once('?') else {
        return StreamUrlFlags::default();
    };

    let mut flags = StreamUrlFlags::default();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        flags.param_count = flags.param_count.saturating_add(1);
        let key = pair.split_once('=').map_or(pair, |(k, _)| k).trim();
        let val = pair.split_once('=').map_or("", |(_, v)| v).trim();

        if key.eq_ignore_ascii_case("itag") && !val.is_empty() {
            if let Ok(parsed) = val.parse::<u32>() {
                flags.itag = Some(parsed);
            }
        } else if key.eq_ignore_ascii_case("sig")
            || key.eq_ignore_ascii_case("s")
            || key.eq_ignore_ascii_case("signature")
            || key.eq_ignore_ascii_case("lsig")
        {
            flags.has_sig_param = true;
        } else if key.eq_ignore_ascii_case("n") {
            flags.has_n_param = true;
        } else if key.eq_ignore_ascii_case("pot") || key.eq_ignore_ascii_case("po_token") {
            flags.has_pot_param = true;
        } else if key.eq_ignore_ascii_case("expire") {
            flags.has_expire_param = true;
        }
    }

    flags
}

/// Summarizes a URL safely for logs: includes only scheme, host/port, path, and
/// non-secret query metadata (parameter count and safe `itag`/`mime` presence flags),
/// never exposing raw `sig`, `s`, `n`, `pot`, `key`, tokens, userinfo, or full signed URLs.
pub fn summarize_url_for_log(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return "<empty-url>".to_string();
    }

    let (before_frag, _) = trimmed.split_once('#').unwrap_or((trimmed, ""));
    let (base, maybe_query) = match before_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (before_frag, None),
    };

    let clean_base = strip_userinfo(base);

    if maybe_query.is_none() {
        return clean_base;
    }

    let url_flags = inspect_stream_url_flags(trimmed);
    let mut flags = Vec::new();
    if let Some(itag) = url_flags.itag {
        flags.push(format!("itag={itag}"));
    }
    if url_flags.has_sig_param {
        flags.push("sig=present".to_string());
    }
    if url_flags.has_n_param {
        flags.push("n=present".to_string());
    }
    if url_flags.has_pot_param {
        flags.push("pot=present".to_string());
    }
    if url_flags.has_expire_param {
        flags.push("expire=present".to_string());
    }

    if flags.is_empty() {
        format!("{clean_base} [params={}]", url_flags.param_count)
    } else {
        format!(
            "{clean_base} [params={}, {}]",
            url_flags.param_count,
            flags.join(", ")
        )
    }
}

/// Redacts all `http://` / `https://` URLs, sensitive query parameters, and freeform
/// sensitive tokens/headers (`visitorData`, `X-Goog-Visitor-Id`, `Cookie`, `poToken`) in text.
pub fn redact_sensitive_text(text: &str) -> String {
    let mut url_redacted = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while let Some(slice) = text.get(cursor..) {
        let next_http = slice.find("http://");
        let next_https = slice.find("https://");
        let rel_start = match (next_http, next_https) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => {
                url_redacted.push_str(slice);
                break;
            }
        };

        if let Some(prefix) = slice.get(..rel_start) {
            url_redacted.push_str(prefix);
        }

        let url_start = cursor + rel_start;
        let url_tail = text.get(url_start..).unwrap_or("");
        let rel_end = url_tail
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}'
                    )
            })
            .unwrap_or(url_tail.len());
        let raw_url = url_tail.get(..rel_end).unwrap_or("");
        url_redacted.push_str(&redact_query_values(raw_url));

        cursor = url_start + rel_end;
    }

    redact_freeform_patterns(&url_redacted)
}

const FREEFORM_SENSITIVE_KEYS: &[&str] = &[
    "x-goog-visitor-id",
    "visitordata",
    "visitor_data",
    "potoken",
    "po_token",
    "cookie",
    "authorization",
    "sapisidhash",
    "__secure-3papisid",
    "__secure-1papisid",
    "sapisid",
];

fn redact_freeform_patterns(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while let Some(slice) = text.get(cursor..) {
        if let Some((consumed, replacement)) = try_redact_freeform_at(text, cursor, slice) {
            out.push_str(&replacement);
            cursor += consumed;
            continue;
        }

        let Some(ch) = slice.chars().next() else {
            break;
        };
        out.push(ch);
        cursor += ch.len_utf8();
    }

    out
}

fn try_redact_freeform_at(text: &str, cursor: usize, slice: &str) -> Option<(usize, String)> {
    if cursor > 0 {
        let prev_byte = text.as_bytes().get(cursor - 1).copied()?;
        if prev_byte.is_ascii_alphanumeric() || matches!(prev_byte, b'_' | b'-') {
            return None;
        }
    }

    let matched_key = FREEFORM_SENSITIVE_KEYS.iter().copied().find(|key| {
        slice
            .get(..key.len())
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(key))
    })?;

    let key_slice = slice.get(..matched_key.len())?;
    let after_key = slice.get(matched_key.len()..)?;

    if let Some(after_eq) = after_key.strip_prefix('=') {
        let consumed_val = consume_redacted_value(after_eq, false)?;
        return Some((
            matched_key.len() + 1 + consumed_val.len,
            format!("{key_slice}={}", consumed_val.text),
        ));
    }

    // Handle optional closing quote before `:` in JSON keys like `"visitorData": "secret"`.
    let (pre_colon, after_pre_colon) = match after_key.strip_prefix('"') {
        Some(rest) if cursor > 0 && text.as_bytes().get(cursor - 1) == Some(&b'"') => {
            let ws_len = rest
                .find(|c: char| !matches!(c, ' ' | '\t'))
                .unwrap_or(rest.len());
            let ws = rest.get(..ws_len).unwrap_or("");
            (format!("\"{ws}"), rest.get(ws_len..).unwrap_or(""))
        }
        _ => (String::new(), after_key),
    };

    let after_colon = after_pre_colon.strip_prefix(':')?;
    let ws_len = after_colon
        .find(|c: char| !matches!(c, ' ' | '\t'))
        .unwrap_or(after_colon.len());
    let ws = after_colon.get(..ws_len).unwrap_or("");
    let val_tail = after_colon.get(ws_len..).unwrap_or("");
    let allow_spaces = pre_colon.is_empty() && matches!(matched_key, "cookie" | "authorization");
    let consumed_val = consume_redacted_value(val_tail, allow_spaces)?;
    let consumed = matched_key.len() + pre_colon.len() + 1 + ws_len + consumed_val.len;
    Some((
        consumed,
        format!("{key_slice}{pre_colon}:{ws}{}", consumed_val.text),
    ))
}

struct RedactedSlice {
    len: usize,
    text: String,
}

fn consume_redacted_value(tail: &str, allow_spaces: bool) -> Option<RedactedSlice> {
    if tail.starts_with("[REDACTED]") {
        return Some(RedactedSlice {
            len: "[REDACTED]".len(),
            text: "[REDACTED]".to_string(),
        });
    }

    if let Some(quote) = tail.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let inner = tail.get(quote.len_utf8()..).unwrap_or("");
        if inner.starts_with("[REDACTED]") {
            return None;
        }
        let mut escaped = false;
        let mut end_offset = None;
        for (idx, ch) in inner.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == quote {
                end_offset = Some(idx);
                break;
            }
        }
        let inner_end = end_offset.unwrap_or(inner.len());
        let closing_len = if end_offset.is_some() {
            quote.len_utf8()
        } else {
            0
        };
        return Some(RedactedSlice {
            len: quote.len_utf8() + inner_end + closing_len,
            text: format!("{quote}[REDACTED]{quote}"),
        });
    }

    let val_end = tail
        .find(|c: char| {
            if allow_spaces {
                matches!(
                    c,
                    '\r' | '\n' | '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}'
                )
            } else {
                c.is_whitespace()
                    || matches!(
                        c,
                        '&' | ';'
                            | ','
                            | '"'
                            | '\''
                            | '<'
                            | '>'
                            | '('
                            | ')'
                            | '['
                            | ']'
                            | '{'
                            | '}'
                    )
            }
        })
        .unwrap_or(tail.len());
    let raw_val = tail.get(..val_end).unwrap_or("");
    if raw_val.trim().is_empty() {
        return None;
    }

    Some(RedactedSlice {
        len: val_end,
        text: "[REDACTED]".to_string(),
    })
}

fn redact_query_values(raw_url: &str) -> String {
    let (before_frag, frag) = match raw_url.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (raw_url, None),
    };
    let (base, query) = match before_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (before_frag, None),
    };

    let clean_base = strip_userinfo(base);
    let mut result = match query {
        Some(q) => {
            let redacted_q = q
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((k, v)) => {
                        let lower = k.to_ascii_lowercase();
                        if SENSITIVE_QUERY_KEYS.contains(&lower.as_str()) {
                            format!("{k}=[REDACTED]")
                        } else {
                            format!("{k}={v}")
                        }
                    }
                    None => pair.to_string(),
                })
                .collect::<Vec<String>>()
                .join("&");
            format!("{clean_base}?{redacted_q}")
        }
        None => clean_base,
    };

    if let Some(f) = frag {
        result.push('#');
        result.push_str(f);
    }

    result
}

fn strip_userinfo(base: &str) -> String {
    let Some((scheme, rest)) = base.split_once("://") else {
        return base.to_string();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = rest.get(..authority_end).unwrap_or("");
    let path = rest.get(authority_end..).unwrap_or("");
    let stripped_authority = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };
    format!("{scheme}://{stripped_authority}{path}")
}

#[cfg(test)]
mod tests {
    use crate::domain::{AudioCodec, ProviderId, TrackId};

    use super::*;

    #[test]
    fn summarize_url_for_log_strips_secrets_and_shows_only_safe_metadata() {
        let raw = "https://user:pass@rr1---sn-abc.googlevideo.com/videoplayback?itag=140&sig=SECRET_SIG&s=CIPHER_S&n=THROTTLE_N&pot=PO_SECRET&key=KEY_SECRET&expire=1800000000";
        let summary = summarize_url_for_log(raw);

        assert!(summary.starts_with("https://rr1---sn-abc.googlevideo.com/videoplayback"));
        assert!(!summary.contains("user:pass"));
        assert!(!summary.contains("SECRET_SIG"));
        assert!(!summary.contains("CIPHER_S"));
        assert!(!summary.contains("THROTTLE_N"));
        assert!(!summary.contains("PO_SECRET"));
        assert!(!summary.contains("KEY_SECRET"));
        assert!(!summary.contains("1800000000"));
        assert!(summary.contains("itag=140"));
        assert!(summary.contains("sig=present"));
        assert!(summary.contains("n=present"));
        assert!(summary.contains("pot=present"));
        assert!(summary.contains("expire=present"));
        assert!(summary.contains("params=7"));
    }

    #[test]
    fn summarize_url_for_log_handles_empty_and_plain_urls() {
        assert_eq!(summarize_url_for_log("   "), "<empty-url>");
        assert_eq!(
            summarize_url_for_log("https://cdn.example/audio/track.m4a"),
            "https://cdn.example/audio/track.m4a"
        );
    }

    #[test]
    fn redact_sensitive_text_masks_tokens_and_userinfo() {
        let raw = "error opening https://a:b@cdn.test/v?sig=secret1&n=secret2&pot=secret3&key=secret4&visitorData=vdSecret&x-goog-visitor-id=xgSecret&itag=140";
        let redacted = redact_sensitive_text(raw);
        assert!(!redacted.contains("a:b@"));
        assert!(!redacted.contains("secret1"));
        assert!(!redacted.contains("secret2"));
        assert!(!redacted.contains("secret3"));
        assert!(!redacted.contains("secret4"));
        assert!(!redacted.contains("vdSecret"));
        assert!(!redacted.contains("xgSecret"));
        assert!(redacted.contains("sig=[REDACTED]"));
        assert!(redacted.contains("n=[REDACTED]"));
        assert!(redacted.contains("pot=[REDACTED]"));
        assert!(redacted.contains("key=[REDACTED]"));
        assert!(redacted.contains("visitorData=[REDACTED]"));
        assert!(redacted.contains("x-goog-visitor-id=[REDACTED]"));
        assert!(redacted.contains("itag=140"));
    }

    #[test]
    fn redact_sensitive_text_masks_freeform_visitor_data_cookie_and_po_token() {
        let raw = concat!(
            "has_visitor_data=true visitorData=CgtVisitor123== ",
            "X-Goog-Visitor-Id: CgtHeaderVisitor999 ",
            "Cookie: SID=secret_sid; HSID=secret_hsid\n",
            "poToken=PoTokenSecret123 ",
            r#"json={"visitorData": "JsonVisitorSecret", "poToken": "JsonPotSecret"}"#,
        );
        let redacted = redact_sensitive_text(raw);

        assert!(redacted.contains("has_visitor_data=true"));
        assert!(!redacted.contains("CgtVisitor123"));
        assert!(!redacted.contains("CgtHeaderVisitor999"));
        assert!(!redacted.contains("secret_sid"));
        assert!(!redacted.contains("secret_hsid"));
        assert!(!redacted.contains("PoTokenSecret123"));
        assert!(!redacted.contains("JsonVisitorSecret"));
        assert!(!redacted.contains("JsonPotSecret"));

        assert!(redacted.contains("visitorData=[REDACTED]"));
        assert!(redacted.contains("X-Goog-Visitor-Id: [REDACTED]"));
        assert!(redacted.contains("Cookie: [REDACTED]\n"));
        assert!(redacted.contains("poToken=[REDACTED]"));
        assert!(redacted.contains(r#""visitorData": "[REDACTED]""#));
        assert!(redacted.contains(r#""poToken": "[REDACTED]""#));
    }

    #[test]
    fn playback_error_variant_maps_all_variants() {
        let tid = TrackId {
            provider: ProviderId::YouTube,
            external_id: "x".to_string(),
        };
        assert_eq!(
            playback_error_variant(&PlaybackError::DecodeFailed {
                codec: Some(AudioCodec::Aac),
                detail: String::new(),
                recoverable: false
            }),
            "DecodeFailed"
        );
        assert_eq!(
            playback_error_variant(&PlaybackError::StreamExpired {
                track_id: tid,
                recoverable: true
            }),
            "StreamExpired"
        );
        assert_eq!(
            playback_error_variant(&PlaybackError::AudioOutputUnavailable {
                detail: String::new(),
                recoverable: true
            }),
            "AudioOutputUnavailable"
        );
    }
}
