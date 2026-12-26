#[cfg(any(target_os = "android", test))]
use std::ffi::c_int;

#[cfg(any(target_os = "android", test))]
use flumusic_core::logging::LogLevel;

#[cfg(any(target_os = "android", test))]
const ANDROID_LOG_DEBUG: c_int = 3;
#[cfg(any(target_os = "android", test))]
#[allow(dead_code)]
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
fn android_priority(level: LogLevel) -> c_int {
    match level {
        LogLevel::Debug => ANDROID_LOG_DEBUG,
        // Map Info -> WARN so OEM Android builds (e.g., Unisoc/MyOS) that drop priorities
        // below WARN before `adb logcat -s Flumusic:V` still retain info diagnostics.
        LogLevel::Info | LogLevel::Warn => ANDROID_LOG_WARN,
        LogLevel::Error => ANDROID_LOG_ERROR,
    }
}

#[cfg(any(target_os = "android", test))]
fn format_logcat_payload(level: LogLevel, message: &str) -> Vec<u8> {
    let prefix = if level == LogLevel::Info {
        INFO_LOG_PREFIX
    } else {
        ""
    };
    let prefix_bytes = prefix.as_bytes();
    let remaining = MAX_LOG_BYTES.saturating_sub(prefix_bytes.len());
    let msg_bytes = message.as_bytes();
    let mut msg_cap = msg_bytes.len().min(remaining);
    while msg_cap > 0 && !message.is_char_boundary(msg_cap) {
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

    #[test]
    fn maps_info_to_android_warn_and_preserves_other_priorities() {
        assert_eq!(android_priority(LogLevel::Debug), ANDROID_LOG_DEBUG);
        assert_eq!(android_priority(LogLevel::Info), ANDROID_LOG_WARN);
        assert_eq!(android_priority(LogLevel::Warn), ANDROID_LOG_WARN);
        assert_eq!(android_priority(LogLevel::Error), ANDROID_LOG_ERROR);
    }

    #[test]
    fn formats_info_payload_with_prefix_sanitizes_nul_and_caps_at_max_log_bytes() {
        let info_buf = format_logcat_payload(LogLevel::Info, "hello\0world");
        assert_eq!(info_buf.last(), Some(&0));
        let info_body = &info_buf[..info_buf.len() - 1];
        assert!(!info_body.contains(&0));
        assert_eq!(
            std::str::from_utf8(info_body).unwrap(),
            "[INFO] hello world"
        );

        let warn_buf = format_logcat_payload(LogLevel::Warn, "warn\0msg");
        let warn_body = &warn_buf[..warn_buf.len() - 1];
        assert_eq!(std::str::from_utf8(warn_body).unwrap(), "warn msg");

        let long_ascii = "x".repeat(1500);
        let capped_info = format_logcat_payload(LogLevel::Info, &long_ascii);
        assert_eq!(capped_info.len(), MAX_LOG_BYTES + 1);
        assert_eq!(capped_info.last(), Some(&0));
        let capped_text = std::str::from_utf8(&capped_info[..capped_info.len() - 1]).unwrap();
        assert!(capped_text.starts_with("[INFO] "));

        // Verify UTF-8 boundary truncation: 1015 ASCII + 2 two-byte 'é' => 7 + 1015 + 2 = 1024 bytes.
        let mut utf8_edge = "a".repeat(1015);
        utf8_edge.push_str("éé");
        let capped_utf8 = format_logcat_payload(LogLevel::Info, &utf8_edge);
        assert_eq!(capped_utf8.len(), MAX_LOG_BYTES + 1);
        let valid = std::str::from_utf8(&capped_utf8[..capped_utf8.len() - 1]).unwrap();
        assert!(valid.ends_with('a'.to_string().as_str()) || valid.ends_with('é'));
        assert_eq!(valid.chars().filter(|&c| c == 'é').count(), 1);
    }
}
