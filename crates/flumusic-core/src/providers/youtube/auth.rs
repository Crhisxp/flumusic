use std::fmt;

use crate::domain::{PlaybackError, ProviderId, YouTubeAuthStatus};
use crate::providers::http::HttpRequest;

/// Origin used by YouTube Music `WEB_REMIX` for `SAPISIDHASH` authentication.
pub const YOUTUBE_MUSIC_ORIGIN: &str = "https://music.youtube.com";

/// Authenticated YouTube Music session parsed from user-supplied browser cookies.
///
/// Raw cookie values and `SAPISID` are strictly redacted in `Debug` output and
/// never exposed back through error messages or status structs.
#[derive(Clone, PartialEq, Eq)]
pub struct YouTubeAuthSession {
    cookie_header: String,
    sapisid: String,
    cookie_count: u32,
}

impl fmt::Debug for YouTubeAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YouTubeAuthSession")
            .field("cookie_header", &"<redacted>")
            .field("sapisid", &"<redacted>")
            .field("cookie_count", &self.cookie_count)
            .finish()
    }
}

impl YouTubeAuthSession {
    /// Parses a raw browser cookie header (e.g. `Cookie: __Secure-3PAPISID=...; SID=...`),
    /// semicolon-separated pairs, or Netscape `cookies.txt` lines into a validated session.
    ///
    /// Never includes raw cookie contents in returned error messages.
    pub fn parse(raw_cookies: &str) -> Result<Self, PlaybackError> {
        let trimmed = raw_cookies.trim();
        if trimmed.is_empty() {
            return Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "Las cookies de sesión están vacías".to_string(),
                recoverable: true,
            });
        }

        let mut pairs: Vec<(String, String)> = Vec::new();
        let mut sapisid_3p: Option<String> = None;
        let mut sapisid_plain: Option<String> = None;
        let mut sapisid_1p: Option<String> = None;

        for line in trimmed.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            // Support Netscape cookies.txt tab-separated format (domain\tflag\tpath\tsecure\texp\tname\tvalue).
            if line.contains('\t') {
                let cols: Vec<&str> = line.split('\t').collect();
                if let (Some(raw_name), Some(raw_val)) = (cols.get(5), cols.get(6)) {
                    let name = raw_name.trim();
                    let val = raw_val.trim();
                    if is_valid_cookie_pair(name, val) {
                        record_cookie_pair(
                            name,
                            val,
                            &mut pairs,
                            &mut sapisid_3p,
                            &mut sapisid_plain,
                            &mut sapisid_1p,
                        );
                    }
                    continue;
                }
            }

            // Strip optional leading `Cookie:` prefix.
            let stripped = match (line.get(..7), line.get(7..)) {
                (Some(prefix), Some(rest)) if prefix.eq_ignore_ascii_case("cookie:") => rest.trim(),
                _ => line,
            };

            for segment in stripped.split(';') {
                let segment = segment.trim();
                let Some((raw_name, raw_val)) = segment.split_once('=') else {
                    continue;
                };
                let name = raw_name.trim();
                let val = raw_val.trim();
                if is_valid_cookie_pair(name, val) {
                    record_cookie_pair(
                        name,
                        val,
                        &mut pairs,
                        &mut sapisid_3p,
                        &mut sapisid_plain,
                        &mut sapisid_1p,
                    );
                }
            }
        }

        if pairs.is_empty() {
            return Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "Formato de cookies inválido; pega el encabezado Cookie o cookies.txt"
                    .to_string(),
                recoverable: true,
            });
        }

        let sapisid = sapisid_3p.or(sapisid_plain).or(sapisid_1p).ok_or_else(|| {
            PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "Falta la cookie SAPISID o __Secure-3PAPISID de YouTube Music".to_string(),
                recoverable: true,
            }
        })?;

        let cookie_header = pairs
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        let cookie_count = u32::try_from(pairs.len()).unwrap_or(u32::MAX);

        Ok(Self {
            cookie_header,
            sapisid,
            cookie_count,
        })
    }

    /// Returns the sanitized `Cookie` header string for persistence or HTTP attachment.
    pub fn cookie_header(&self) -> &str {
        &self.cookie_header
    }

    /// Returns safe, non-secret status metadata suitable for UI display.
    pub fn status(&self) -> YouTubeAuthStatus {
        YouTubeAuthStatus {
            signed_in: true,
            has_sapisid: !self.sapisid.is_empty(),
            cookie_count: self.cookie_count,
        }
    }

    /// Computes the YouTube Music `Authorization` header value (`SAPISIDHASH <ts>_<sha1>`).
    pub fn sapisidhash(&self, origin: &str, timestamp_secs: u64) -> String {
        compute_sapisidhash(&self.sapisid, timestamp_secs, origin)
    }

    /// Attaches `Cookie`, `Authorization: SAPISIDHASH ...`, `X-Origin`, and `X-Goog-AuthUser`
    /// headers onto an outgoing YouTube Music InnerTube request.
    pub fn apply_headers(&self, req: &mut HttpRequest, origin: &str, timestamp_secs: u64) {
        req.headers.retain(|(k, _)| {
            !k.eq_ignore_ascii_case("cookie")
                && !k.eq_ignore_ascii_case("authorization")
                && !k.eq_ignore_ascii_case("x-origin")
                && !k.eq_ignore_ascii_case("x-goog-authuser")
        });
        req.headers
            .push(("Cookie".to_string(), self.cookie_header.clone()));
        req.headers.push((
            "Authorization".to_string(),
            self.sapisidhash(origin, timestamp_secs),
        ));
        req.headers
            .push(("X-Origin".to_string(), origin.to_string()));
        req.headers
            .push(("X-Goog-AuthUser".to_string(), "0".to_string()));
    }
}

/// Computes `SAPISIDHASH {timestamp_secs}_{sha1_hex("{timestamp_secs} {sapisid} {origin}")}`.
pub fn compute_sapisidhash(sapisid: &str, timestamp_secs: u64, origin: &str) -> String {
    let input = format!("{timestamp_secs} {} {}", sapisid.trim(), origin.trim());
    let digest = sha1_hex(input.as_bytes());
    format!("SAPISIDHASH {timestamp_secs}_{digest}")
}

/// Returns the signed-out [`YouTubeAuthStatus`] value.
pub fn signed_out_auth_status() -> YouTubeAuthStatus {
    YouTubeAuthStatus {
        signed_in: false,
        has_sapisid: false,
        cookie_count: 0,
    }
}

fn is_valid_cookie_pair(name: &str, val: &str) -> bool {
    !name.is_empty()
        && !val.is_empty()
        && !name
            .bytes()
            .any(|b| b.is_ascii_control() || b == b';' || b == b' ')
        && !val.bytes().any(|b| b.is_ascii_control() || b == b';')
}

fn record_cookie_pair(
    name: &str,
    val: &str,
    pairs: &mut Vec<(String, String)>,
    sapisid_3p: &mut Option<String>,
    sapisid_plain: &mut Option<String>,
    sapisid_1p: &mut Option<String>,
) {
    if let Some(existing) = pairs.iter_mut().find(|(k, _)| k == name) {
        existing.1 = val.to_string();
    } else {
        pairs.push((name.to_string(), val.to_string()));
    }

    if name == "__Secure-3PAPISID" {
        *sapisid_3p = Some(val.to_string());
    } else if name == "SAPISID" {
        *sapisid_plain = Some(val.to_string());
    } else if name == "__Secure-1PAPISID" {
        *sapisid_1p = Some(val.to_string());
    }
}

/// Pure-Rust RFC 3174 SHA-1 implementation used exclusively for YouTube Music
/// `SAPISIDHASH` header generation without external crypto crate bloat.
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    let (blocks, _) = padded.as_chunks::<64>();
    for chunk in blocks {
        let (words, _) = chunk.as_chunks::<4>();
        for (slot, bytes) in w.iter_mut().zip(words.iter()) {
            *slot = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            let v = w.get(i - 3).copied().unwrap_or(0)
                ^ w.get(i - 8).copied().unwrap_or(0)
                ^ w.get(i - 14).copied().unwrap_or(0)
                ^ w.get(i - 16).copied().unwrap_or(0);
            if let Some(slot) = w.get_mut(i) {
                *slot = v.rotate_left(1);
            }
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC_u32),
                _ => (b ^ c ^ d, 0xCA62_C1D6_u32),
            };

            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_fips_180_4_test_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn compute_sapisidhash_matches_youtube_music_formula() {
        let hash = compute_sapisidhash("test_sapisid_value", 1_700_000_000, YOUTUBE_MUSIC_ORIGIN);
        let expected = format!(
            "SAPISIDHASH 1700000000_{}",
            sha1_hex(b"1700000000 test_sapisid_value https://music.youtube.com")
        );
        assert_eq!(hash, expected);
    }

    #[test]
    fn parses_header_and_netscape_cookies_and_redacts_debug() {
        let session = YouTubeAuthSession::parse(
            "Cookie: SID=sid_val; SAPISID=plain_sap; __Secure-3PAPISID=secure_3p_sap; HSID=hsid_val",
        )
        .expect("valid cookies should parse");

        assert_eq!(
            session.status(),
            YouTubeAuthStatus {
                signed_in: true,
                has_sapisid: true,
                cookie_count: 4,
            }
        );

        // Prefers __Secure-3PAPISID over plain SAPISID.
        assert_eq!(
            session.sapisidhash(YOUTUBE_MUSIC_ORIGIN, 1_700_000_000),
            compute_sapisidhash("secure_3p_sap", 1_700_000_000, YOUTUBE_MUSIC_ORIGIN)
        );

        let debug_str = format!("{session:?}");
        assert!(!debug_str.contains("secure_3p_sap"));
        assert!(!debug_str.contains("sid_val"));
        assert!(debug_str.contains("<redacted>"));

        // Netscape format support.
        let netscape = "\
# Netscape HTTP Cookie File
.youtube.com\tTRUE\t/\tTRUE\t1999999999\tSAPISID\tnetscape_sap_token
.youtube.com\tTRUE\t/\tTRUE\t1999999999\tSID\tnetscape_sid_token
";
        let ns_session = YouTubeAuthSession::parse(netscape).expect("netscape cookies parse");
        assert_eq!(ns_session.status().cookie_count, 2);
        assert_eq!(
            ns_session.sapisidhash(YOUTUBE_MUSIC_ORIGIN, 100),
            compute_sapisidhash("netscape_sap_token", 100, YOUTUBE_MUSIC_ORIGIN)
        );
    }

    #[test]
    fn rejects_empty_or_missing_sapisid_without_leaking_cookie_values() {
        assert!(YouTubeAuthSession::parse("   ").is_err());

        let err = YouTubeAuthSession::parse("SID=secret_sid_12345; HSID=secret_hsid_67890")
            .expect_err("missing SAPISID must fail");
        let msg = err.to_string();
        assert!(!msg.contains("secret_sid_12345"));
        assert!(!msg.contains("secret_hsid_67890"));
    }

    #[test]
    fn apply_headers_sets_cookie_and_sapisidhash() {
        let session = YouTubeAuthSession::parse("SAPISID=abc123; SID=xyz").expect("parse");
        let mut req = HttpRequest::post("https://music.youtube.com/youtubei/v1/browse", "{}")
            .with_header("Cookie", "stale=1");
        session.apply_headers(&mut req, YOUTUBE_MUSIC_ORIGIN, 1_700_000_001);

        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "Cookie" && v == "SAPISID=abc123; SID=xyz"));
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v.starts_with("SAPISIDHASH 1700000001_")));
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "X-Origin" && v == YOUTUBE_MUSIC_ORIGIN));
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "X-Goog-AuthUser" && v == "0"));
    }

    #[test]
    fn parse_handles_invalid_format_duplicates_1p_sapisid_and_signed_out_status() {
        // Comments, malformed segments, invalid control chars, and short Netscape lines -> invalid format error.
        let invalid = "\
# comment only
not_a_cookie_pair; bad name=val; emptyval=; ctrl=\x07bad
.youtube.com\tTRUE\t/\tTRUE\t1999999999\tONLY_SIX_COLS
.youtube.com\tTRUE\t/\tTRUE\t1999999999\tBAD_VAL\t
";
        let err = YouTubeAuthSession::parse(invalid).expect_err("malformed cookies must fail");
        assert!(err.to_string().contains("Formato de cookies inválido"));

        // Duplicate keys overwrite previous values, __Secure-1PAPISID acts as fallback, and cookie_header exposes sanitized pairs.
        let session = YouTubeAuthSession::parse(
            "SID=old_sid; __Secure-1PAPISID=first_1p; SID=new_sid; __Secure-1PAPISID=latest_1p; ignored_segment",
        )
        .expect("1P SAPISID session should parse");

        assert_eq!(session.status().cookie_count, 2);
        assert_eq!(
            session.cookie_header(),
            "SID=new_sid; __Secure-1PAPISID=latest_1p"
        );
        assert_eq!(
            session.sapisidhash(YOUTUBE_MUSIC_ORIGIN, 1_700_000_002),
            compute_sapisidhash("latest_1p", 1_700_000_002, YOUTUBE_MUSIC_ORIGIN)
        );

        assert_eq!(
            signed_out_auth_status(),
            YouTubeAuthStatus {
                signed_in: false,
                has_sapisid: false,
                cookie_count: 0,
            }
        );
    }
}
