#[cfg(any(target_os = "android", test))]
use std::ffi::c_int;

#[cfg(any(target_os = "android", test))]
use flumusic_core::logging::{redact_sensitive_text, LogLevel};

#[cfg(any(target_os = "android", test))]
const ANDROID_LOG_DEBUG: c_int = 3;
#[cfg(any(target_os = "android", test))]
const ANDROID_LOG_INFO: c_int = 4;
#[cfg(any(target_os = "android", test))]
const ANDROID_LOG_WARN: c_int = 5;
#[cfg(any(target_os = "android", test))]
const ANDROID_LOG_ERROR: c_int = 6;

#[cfg(any(target_os = "android", test))]
const MAX_LOG_BYTES: usize = 1024;
#[cfg(any(target_os = "android", test))]
const INFO_LOG_PREFIX: &str = "[INFO] ";
#[cfg(any(target_os = "android", test))]
const ESCALATE_INFO_TO_WARN: bool = cfg!(debug_assertions);

#[cfg(any(target_os = "android", test))]
fn android_priority_with_escalation(level: LogLevel, escalate_info: bool) -> c_int {
    match level {
        LogLevel::Debug => ANDROID_LOG_DEBUG,
        // Only escalate Info -> WARN in debug/diagnostic builds (`cfg!(debug_assertions)`)
        // so OEM Android ROMs (e.g., Unisoc/MyOS) that drop priorities below WARN retain
        // diagnostics without polluting release user logcat with false warnings.
        LogLevel::Info if escalate_info => ANDROID_LOG_WARN,
        LogLevel::Info => ANDROID_LOG_INFO,
        LogLevel::Warn => ANDROID_LOG_WARN,
        LogLevel::Error => ANDROID_LOG_ERROR,
    }
}

#[cfg(any(target_os = "android", test))]
fn android_priority(level: LogLevel) -> c_int {
    android_priority_with_escalation(level, ESCALATE_INFO_TO_WARN)
}

#[cfg(any(target_os = "android", test))]
fn format_logcat_payload_with_escalation(
    level: LogLevel,
    message: &str,
    escalate_info: bool,
) -> Vec<u8> {
    let prefix = if level == LogLevel::Info && escalate_info {
        INFO_LOG_PREFIX
    } else {
        ""
    };
    let redacted = redact_sensitive_text(message);
    let prefix_bytes = prefix.as_bytes();
    let remaining = MAX_LOG_BYTES.saturating_sub(prefix_bytes.len());
    let msg_bytes = redacted.as_bytes();
    let mut msg_cap = msg_bytes.len().min(remaining);
    while msg_cap > 0 && !redacted.is_char_boundary(msg_cap) {
        msg_cap -= 1;
    }

    let mut buf = Vec::with_capacity(prefix_bytes.len() + msg_cap + 1);
    buf.extend_from_slice(prefix_bytes);
    for &b in msg_bytes.get(..msg_cap).unwrap_or(&[]) {
        buf.push(if b == 0 { b' ' } else { b });
    }
    buf.push(0);
    buf
}

#[cfg(any(target_os = "android", test))]
fn format_logcat_payload(level: LogLevel, message: &str) -> Vec<u8> {
    format_logcat_payload_with_escalation(level, message, ESCALATE_INFO_TO_WARN)
}

#[cfg(target_os = "android")]
mod android_logcat {
    use std::ffi::{c_char, c_int};
    use std::sync::Once;

    use flumusic_core::logging::{register_log_sink, LogLevel};

    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    fn write_logcat(level: LogLevel, message: &str) {
        let prio = super::android_priority(level);
        let buf = super::format_logcat_payload(level, message);

        // SAFETY: `c"Flumusic"` is a static NUL-terminated string, and `buf` is guaranteed
        // to be NUL-terminated with no interior NUL bytes.
        unsafe {
            let _ = __android_log_write(prio, c"Flumusic".as_ptr(), buf.as_ptr().cast::<c_char>());
        }
    }

    pub fn ensure_initialized() {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            register_log_sink(write_logcat);
        });
    }
}

/// Ensures the Android `logcat` sink (`tag = "Flumusic"`) is registered on Android targets.
///
/// On non-Android hosts this is a zero-cost no-op.
pub fn ensure_initialized() {
    #[cfg(target_os = "android")]
    android_logcat::ensure_initialized();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload_as_str(buf: &[u8]) -> &str {
        assert_eq!(buf.last(), Some(&0));
        let body = &buf[..buf.len() - 1];
        assert!(!body.contains(&0));
        std::str::from_utf8(body).unwrap()
    }

    #[test]
    fn release_mode_keeps_info_priority_without_escalation() {
        assert_eq!(
            android_priority_with_escalation(LogLevel::Debug, false),
            ANDROID_LOG_DEBUG
        );
        assert_eq!(
            android_priority_with_escalation(LogLevel::Info, false),
            ANDROID_LOG_INFO
        );
        assert_eq!(ANDROID_LOG_INFO, 4);
        assert_eq!(
            android_priority_with_escalation(LogLevel::Warn, false),
            ANDROID_LOG_WARN
        );
        assert_eq!(
            android_priority_with_escalation(LogLevel::Error, false),
            ANDROID_LOG_ERROR
        );

        let info_buf = format_logcat_payload_with_escalation(LogLevel::Info, "hello\0world", false);
        assert_eq!(payload_as_str(&info_buf), "hello world");

        let warn_buf = format_logcat_payload_with_escalation(LogLevel::Warn, "warn\0msg", false);
        assert_eq!(payload_as_str(&warn_buf), "warn msg");
    }

    #[test]
    fn debug_mode_escalates_info_to_warn_with_prefix() {
        assert_eq!(
            android_priority_with_escalation(LogLevel::Debug, true),
            ANDROID_LOG_DEBUG
        );
        assert_eq!(
            android_priority_with_escalation(LogLevel::Info, true),
            ANDROID_LOG_WARN
        );
        assert_eq!(ANDROID_LOG_WARN, 5);
        assert_eq!(
            android_priority_with_escalation(LogLevel::Warn, true),
            ANDROID_LOG_WARN
        );
        assert_eq!(
            android_priority_with_escalation(LogLevel::Error, true),
            ANDROID_LOG_ERROR
        );

        let info_buf = format_logcat_payload_with_escalation(LogLevel::Info, "hello\0world", true);
        assert_eq!(payload_as_str(&info_buf), "[INFO] hello world");

        let warn_buf = format_logcat_payload_with_escalation(LogLevel::Warn, "warn\0msg", true);
        assert_eq!(payload_as_str(&warn_buf), "warn msg");
    }

    #[test]
    fn default_delegation_matches_debug_assertions_flag() {
        assert_eq!(ESCALATE_INFO_TO_WARN, cfg!(debug_assertions));
        assert_eq!(
            android_priority(LogLevel::Info),
            android_priority_with_escalation(LogLevel::Info, cfg!(debug_assertions))
        );
        assert_eq!(
            format_logcat_payload(LogLevel::Info, "diag"),
            format_logcat_payload_with_escalation(LogLevel::Info, "diag", cfg!(debug_assertions))
        );
    }

    #[test]
    fn redacts_secrets_sanitizes_nul_and_truncates_utf8_safely() {
        let secret_msg = concat!(
            "stream https://cdn.example/videoplayback?sig=TopSecretSig123&itag=140 ",
            "visitorData=SecretVisitor456 ",
            "Cookie: SID=SecretCookie789; HSID=SecretHsid000\n",
            "ok\0tail"
        );
        for escalate in [false, true] {
            let buf = format_logcat_payload_with_escalation(LogLevel::Info, secret_msg, escalate);
            let text = payload_as_str(&buf);
            assert!(!text.contains("TopSecretSig123"));
            assert!(!text.contains("SecretVisitor456"));
            assert!(!text.contains("SecretCookie789"));
            assert!(!text.contains("SecretHsid000"));
            assert!(text.contains("sig=[REDACTED]"));
            assert!(text.contains("visitorData=[REDACTED] Cookie: [REDACTED]"));
            assert!(text.contains("itag=140"));
            assert!(text.ends_with("\nok tail"));
        }

        // Release mode truncation: 1023 ASCII + two 2-byte 'é' => backs off to 1023 bytes (no partial char).
        let mut release_edge = "a".repeat(1023);
        release_edge.push_str("éé");
        let capped_release =
            format_logcat_payload_with_escalation(LogLevel::Info, &release_edge, false);
        assert_eq!(capped_release.len(), 1023 + 1);
        let release_text = payload_as_str(&capped_release);
        assert!(!release_text.starts_with(INFO_LOG_PREFIX));
        assert_eq!(release_text.len(), 1023);

        // Release mode exact 1024 bytes with 1 'é': 1022 ASCII + 'é' (2 bytes) = 1024 bytes.
        let mut release_fit = "a".repeat(1022);
        release_fit.push_str("éé");
        let fit_release =
            format_logcat_payload_with_escalation(LogLevel::Info, &release_fit, false);
        assert_eq!(fit_release.len(), MAX_LOG_BYTES + 1);
        let fit_text = payload_as_str(&fit_release);
        assert_eq!(fit_text.chars().filter(|&c| c == 'é').count(), 1);

        // Debug mode truncation: 7-byte "[INFO] " + 1015 ASCII + 2-byte 'é' => 1024 bytes.
        let mut debug_edge = "a".repeat(1015);
        debug_edge.push_str("éé");
        let capped_debug = format_logcat_payload_with_escalation(LogLevel::Info, &debug_edge, true);
        assert_eq!(capped_debug.len(), MAX_LOG_BYTES + 1);
        let debug_text = payload_as_str(&capped_debug);
        assert!(debug_text.starts_with(INFO_LOG_PREFIX));
        assert_eq!(debug_text.chars().filter(|&c| c == 'é').count(), 1);
    }
}
