use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

use symphonia::core::io::MediaSource;

use crate::domain::{PlaybackError, StreamSource};
use crate::providers::http::{HttpBytesResponse, HttpClient, HttpRequest, IpMode};
use crate::providers::youtube::AudioSourceProvider;

/// Default HTTP Range chunk size (64 KiB) for streaming audio playback.
pub const DEFAULT_RANGE_CHUNK_BYTES: usize = 65_536;

/// Seekable HTTP Range stream reader backed by [`HttpClient`] with IPv4 fallback and
/// one-shot reactive stream URL renewal on HTTP `403`/`410`.
pub struct RangeHttpStreamReader {
    http: Arc<dyn HttpClient>,
    source: StreamSource,
    renewer: Option<Arc<dyn AudioSourceProvider>>,
    ip_mode: IpMode,
    chunk_size: usize,
    offset: u64,
    total_len: Option<u64>,
    buf: Vec<u8>,
    buf_start: u64,
    buf_cursor: usize,
    renewed_once: bool,
    last_error: Option<PlaybackError>,
}

impl RangeHttpStreamReader {
    /// Creates a new [`RangeHttpStreamReader`] for `source` using [`DEFAULT_RANGE_CHUNK_BYTES`].
    pub fn new(http: Arc<dyn HttpClient>, source: StreamSource) -> Self {
        Self {
            http,
            source,
            renewer: None,
            ip_mode: IpMode::Auto,
            chunk_size: DEFAULT_RANGE_CHUNK_BYTES,
            offset: 0,
            total_len: None,
            buf: Vec::new(),
            buf_start: 0,
            buf_cursor: 0,
            renewed_once: false,
            last_error: None,
        }
    }

    /// Attaches an optional [`AudioSourceProvider`] used for one-shot URL renewal on `403`/`410`.
    pub fn with_renewer(mut self, renewer: Option<Arc<dyn AudioSourceProvider>>) -> Self {
        self.renewer = renewer;
        self
    }

    /// Overrides the HTTP Range chunk size in bytes (clamped to at least 1 byte).
    pub fn with_chunk_size(mut self, chunk_size: usize) -> Self {
        self.chunk_size = chunk_size.max(1);
        self
    }

    /// Sets the initial [`IpMode`] used for chunk requests.
    pub fn with_ip_mode(mut self, ip_mode: IpMode) -> Self {
        self.ip_mode = ip_mode;
        self
    }

    /// Returns the last [`PlaybackError`] encountered during a `Read` or `Seek` operation, if any.
    pub fn last_error(&self) -> Option<&PlaybackError> {
        self.last_error.as_ref()
    }

    /// Returns the active [`StreamSource`] (which may have been updated by a one-shot renewal).
    pub fn source(&self) -> &StreamSource {
        &self.source
    }

    /// Returns the discovered total byte length of the stream, if known.
    pub fn total_len(&self) -> Option<u64> {
        self.total_len
    }

    fn build_range_request(&self, start: u64, end_inclusive: u64) -> HttpRequest {
        let mut req = HttpRequest::get(self.source.uri.clone()).with_ip_mode(self.ip_mode);
        for (name, value) in &self.source.headers {
            if !name.eq_ignore_ascii_case("range") {
                req = req.with_header(name.clone(), value.clone());
            }
        }
        req.with_header("Range", format!("bytes={start}-{end_inclusive}"))
    }

    fn fetch_chunk(&mut self) -> Result<bool, PlaybackError> {
        if let Some(total) = self.total_len {
            if self.offset >= total {
                self.buf.clear();
                self.buf_start = self.offset;
                self.buf_cursor = 0;
                return Ok(false);
            }
        }

        let span =
            u64::try_from(self.chunk_size.max(1)).unwrap_or(DEFAULT_RANGE_CHUNK_BYTES as u64);
        let mut end = self.offset.saturating_add(span.saturating_sub(1));
        if let Some(total) = self.total_len {
            end = end.min(total.saturating_sub(1));
        }

        loop {
            let req = self.build_range_request(self.offset, end);
            let resp = match self.http.get_bytes(&req) {
                Ok(resp) => resp,
                Err(err) => {
                    if matches!(err, PlaybackError::NetworkUnavailable { .. })
                        && self.ip_mode == IpMode::Auto
                    {
                        self.ip_mode = IpMode::ForceIpv4;
                        continue;
                    }
                    return Err(redact_playback_error(err));
                }
            };

            if resp.status == 403 && self.ip_mode == IpMode::Auto {
                self.ip_mode = IpMode::ForceIpv4;
                continue;
            }

            if resp.status == 403 || resp.status == 410 {
                if !self.renewed_once {
                    if let Some(renewer) = &self.renewer {
                        self.renewed_once = true;
                        match renewer.resolve_stream(&self.source.track_id) {
                            Ok(new_source) => {
                                self.source = new_source;
                                continue;
                            }
                            Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
                            Err(_) => {
                                return Err(PlaybackError::StreamExpired {
                                    track_id: self.source.track_id.clone(),
                                    recoverable: true,
                                });
                            }
                        }
                    }
                }
                return Err(PlaybackError::StreamExpired {
                    track_id: self.source.track_id.clone(),
                    recoverable: true,
                });
            }

            if resp.status == 429 {
                let retry_after_ms = resp
                    .header("retry-after")
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .map(|s| s.saturating_mul(1_000));
                return Err(PlaybackError::RateLimited {
                    provider: self.source.track_id.provider.clone(),
                    retry_after_ms,
                    recoverable: true,
                });
            }

            if resp.status == 416 {
                if let Some(total) = resp
                    .header("content-range")
                    .and_then(parse_content_range_total)
                {
                    self.total_len = Some(total);
                    if self.offset >= total {
                        self.buf.clear();
                        self.buf_start = self.offset;
                        self.buf_cursor = 0;
                        return Ok(false);
                    }
                }
                return Err(PlaybackError::NetworkUnavailable {
                    detail: format!(
                        "range not satisfiable for {} at offset {}",
                        redact_text(&self.source.uri),
                        self.offset
                    ),
                    recoverable: false,
                });
            }

            if resp.status != 200 && resp.status != 206 {
                return Err(PlaybackError::NetworkUnavailable {
                    detail: format!(
                        "stream request to {} returned HTTP {}",
                        redact_text(&self.source.uri),
                        resp.status
                    ),
                    recoverable: resp.status >= 500,
                });
            }

            return self.ingest_success_response(resp);
        }
    }

    fn ingest_success_response(&mut self, resp: HttpBytesResponse) -> Result<bool, PlaybackError> {
        if resp.status == 206 {
            if let Some(total) = resp
                .header("content-range")
                .and_then(parse_content_range_total)
            {
                self.total_len = Some(total);
            }
            self.buf = resp.body;
        } else {
            // 200 OK: server ignored Range or returned full payload.
            if self.total_len.is_none() {
                if let Some(len) = resp
                    .header("content-length")
                    .and_then(|v| v.trim().parse::<u64>().ok())
                {
                    self.total_len = Some(len);
                } else {
                    self.total_len = Some(resp.body.len() as u64);
                }
            }

            if self.offset == 0 {
                self.buf = resp.body;
            } else {
                let start = usize::try_from(self.offset).unwrap_or(usize::MAX);
                if let Some(slice) = resp.body.get(start..) {
                    self.buf = slice.to_vec();
                } else {
                    self.buf.clear();
                }
            }
        }

        self.buf_start = self.offset;
        self.buf_cursor = 0;
        Ok(!self.buf.is_empty())
    }

    fn ensure_total_len(&mut self) -> Result<u64, PlaybackError> {
        if let Some(total) = self.total_len {
            return Ok(total);
        }
        let saved_offset = self.offset;
        let saved_buf = std::mem::take(&mut self.buf);
        let saved_buf_start = self.buf_start;
        let saved_buf_cursor = self.buf_cursor;

        self.offset = 0;
        let res = self.fetch_chunk();

        // Restore position; keep fetched chunk only if saved_offset == 0 and it succeeded.
        if saved_offset == 0 && res.is_ok() {
            // Keep the newly fetched chunk at offset 0.
        } else {
            self.offset = saved_offset;
            self.buf = saved_buf;
            self.buf_start = saved_buf_start;
            self.buf_cursor = saved_buf_cursor;
        }
        res?;

        self.total_len
            .ok_or_else(|| PlaybackError::NetworkUnavailable {
                detail: format!(
                    "stream length unknown for {}",
                    redact_text(&self.source.uri)
                ),
                recoverable: false,
            })
    }
}

impl Read for RangeHttpStreamReader {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }

        self.last_error = None;

        if self.buf_cursor >= self.buf.len() {
            match self.fetch_chunk() {
                Ok(true) => {}
                Ok(false) => return Ok(0),
                Err(err) => {
                    let msg = err.to_string();
                    self.last_error = Some(err);
                    return Err(io::Error::other(msg));
                }
            }
        }

        let Some(available) = self.buf.get(self.buf_cursor..) else {
            return Ok(0);
        };
        let to_copy = available.len().min(dst.len());
        if let (Some(src_slice), Some(dst_slice)) =
            (available.get(..to_copy), dst.get_mut(..to_copy))
        {
            dst_slice.copy_from_slice(src_slice);
        }

        self.buf_cursor = self.buf_cursor.saturating_add(to_copy);
        self.offset = self.offset.saturating_add(to_copy as u64);
        Ok(to_copy)
    }
}

impl Seek for RangeHttpStreamReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.last_error = None;

        let target = match pos {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(delta) => self.offset.checked_add_signed(delta).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "seek before start or overflow")
            })?,
            SeekFrom::End(delta) => {
                let total = match self.ensure_total_len() {
                    Ok(len) => len,
                    Err(err) => {
                        let msg = err.to_string();
                        self.last_error = Some(err);
                        return Err(io::Error::new(io::ErrorKind::Unsupported, msg));
                    }
                };
                total.checked_add_signed(delta).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "seek before start or overflow")
                })?
            }
        };

        let buf_end = self.buf_start.saturating_add(self.buf.len() as u64);
        if target >= self.buf_start && target <= buf_end && !self.buf.is_empty() {
            self.buf_cursor = usize::try_from(target - self.buf_start).unwrap_or(0);
        } else {
            self.buf.clear();
            self.buf_start = target;
            self.buf_cursor = 0;
        }

        self.offset = target;
        Ok(target)
    }
}

impl MediaSource for RangeHttpStreamReader {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.total_len
    }
}

fn parse_content_range_total(header_val: &str) -> Option<u64> {
    let (_, total_part) = header_val.trim().rsplit_once('/')?;
    let trimmed = total_part.trim();
    if trimmed == "*" {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

fn redact_playback_error(err: PlaybackError) -> PlaybackError {
    match err {
        PlaybackError::NetworkUnavailable {
            detail,
            recoverable,
        } => PlaybackError::NetworkUnavailable {
            detail: redact_text(&detail),
            recoverable,
        },
        other => other,
    }
}

fn redact_text(text: &str) -> String {
    #[cfg(feature = "http-client")]
    {
        crate::providers::http_client::redact_urls_in_text(text)
    }
    #[cfg(not(feature = "http-client"))]
    {
        redact_urls_fallback(text)
    }
}

#[cfg(not(feature = "http-client"))]
fn redact_urls_fallback(text: &str) -> String {
    const SENSITIVE_KEYS: &[&str] = &[
        "sig",
        "s",
        "signature",
        "lsig",
        "token",
        "po_token",
        "pot",
        "key",
        "api_key",
        "access_token",
        "auth",
        "authorization",
        "cookie",
        "sp",
        "sparams",
        "password",
        "secret",
        "n",
    ];

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while let Some(slice) = text.get(cursor..) {
        let next_http = slice.find("http://");
        let next_https = slice.find("https://");
        let rel_start = match (next_http, next_https) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => {
                out.push_str(slice);
                break;
            }
        };

        if let Some(prefix) = slice.get(..rel_start) {
            out.push_str(prefix);
        }

        let url_start = cursor + rel_start;
        let url_tail = text.get(url_start..).unwrap_or("");
        let rel_end = url_tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')'))
            .unwrap_or(url_tail.len());
        let raw_url = url_tail.get(..rel_end).unwrap_or("");

        if let Some((base, query)) = raw_url.split_once('?') {
            out.push_str(base);
            out.push('?');
            let mut first = true;
            for pair in query.split('&') {
                if !first {
                    out.push('&');
                }
                first = false;
                if let Some((k, v)) = pair.split_once('=') {
                    if SENSITIVE_KEYS.contains(&k.to_ascii_lowercase().as_str()) {
                        out.push_str(k);
                        out.push_str("=[REDACTED]");
                    } else {
                        out.push_str(k);
                        out.push('=');
                        out.push_str(v);
                    }
                } else {
                    out.push_str(pair);
                }
            }
        } else {
            out.push_str(raw_url);
        }

        cursor = url_start + rel_end;
    }

    out
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use crate::domain::{AudioCodec, AudioQuality, ProviderId, TrackId};
    use crate::providers::http::HttpResponse;

    use super::*;

    type HandlerResponse = Result<HttpBytesResponse, PlaybackError>;

    struct ScriptedHttpClient {
        responses: Mutex<VecDeque<HandlerResponse>>,
        recorded: Mutex<Vec<HttpRequest>>,
    }

    impl ScriptedHttpClient {
        fn new(responses: Vec<HandlerResponse>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                recorded: Mutex::new(Vec::new()),
            }
        }

        fn recorded(&self) -> Vec<HttpRequest> {
            self.recorded.lock().unwrap().clone()
        }
    }

    impl HttpClient for ScriptedHttpClient {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            unreachable!("RangeHttpStreamReader uses get_bytes")
        }

        fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
            self.recorded.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| {
                    Err(PlaybackError::NetworkUnavailable {
                        detail: "no scripted response".to_string(),
                        recoverable: false,
                    })
                })
        }
    }

    struct MockRenewer {
        outcome: Mutex<Option<Result<StreamSource, PlaybackError>>>,
        calls: Mutex<usize>,
    }

    impl MockRenewer {
        fn new(outcome: Result<StreamSource, PlaybackError>) -> Self {
            Self {
                outcome: Mutex::new(Some(outcome)),
                calls: Mutex::new(0),
            }
        }

        fn calls(&self) -> usize {
            *self.calls.lock().unwrap()
        }
    }

    impl AudioSourceProvider for MockRenewer {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }

        fn search(&self, _query: &str) -> Result<crate::domain::SearchResult, PlaybackError> {
            unreachable!()
        }

        fn resolve_stream(&self, _track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            *self.calls.lock().unwrap() += 1;
            self.outcome.lock().unwrap().take().unwrap_or_else(|| {
                Err(PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    detail: "already consumed".to_string(),
                    recoverable: false,
                })
            })
        }
    }

    fn sample_source(uri: &str) -> StreamSource {
        StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-123".to_string(),
            },
            uri: uri.to_string(),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 256,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: vec![("User-Agent".to_string(), "FlumusicTest".to_string())],
            expires_at_epoch_ms: None,
            is_local: false,
        }
    }

    fn partial_resp(start: u64, end: u64, total: u64, body: &[u8]) -> HttpBytesResponse {
        HttpBytesResponse {
            status: 206,
            headers: vec![(
                "Content-Range".to_string(),
                format!("bytes {start}-{end}/{total}"),
            )],
            body: body.to_vec(),
        }
    }

    #[test]
    fn reads_range_chunks_parses_content_range_and_seeks() {
        let payload: Vec<u8> = (0..10u8).collect();
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Ok(partial_resp(0, 3, 10, &payload[0..4])),
            Ok(partial_resp(4, 7, 10, &payload[4..8])),
            Ok(partial_resp(8, 9, 10, &payload[8..10])),
            Ok(partial_resp(2, 5, 10, &payload[2..6])),
        ]));

        let mut reader =
            RangeHttpStreamReader::new(http.clone(), sample_source("https://cdn.test/a"))
                .with_chunk_size(4);
        assert!(reader.is_seekable());
        assert_eq!(reader.byte_len(), None);

        let mut full = Vec::new();
        reader.read_to_end(&mut full).unwrap();
        assert_eq!(full, payload);
        assert_eq!(reader.byte_len(), Some(10));
        assert_eq!(reader.total_len(), Some(10));

        // Seek from end (-8 => offset 2) and read 4 bytes.
        let pos = reader.seek(SeekFrom::End(-8)).unwrap();
        assert_eq!(pos, 2);
        let mut slice = [0u8; 4];
        reader.read_exact(&mut slice).unwrap();
        assert_eq!(slice, [2, 3, 4, 5]);

        // Seeking backwards inside the active chunk [2..6) does not issue another HTTP request.
        assert_eq!(reader.seek(SeekFrom::Current(-2)).unwrap(), 4);
        let mut two = [0u8; 2];
        reader.read_exact(&mut two).unwrap();
        assert_eq!(two, [4, 5]);

        let recorded = http.recorded();
        assert_eq!(recorded.len(), 4);
        assert_eq!(recorded[0].header_value("Range"), Some("bytes=0-3"));
        assert_eq!(recorded[1].header_value("Range"), Some("bytes=4-7"));
        assert_eq!(recorded[2].header_value("Range"), Some("bytes=8-9"));
        assert_eq!(recorded[3].header_value("Range"), Some("bytes=2-5"));
    }

    trait ReqHeaderExt {
        fn header_value(&self, name: &str) -> Option<&str>;
    }
    impl ReqHeaderExt for HttpRequest {
        fn header_value(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    #[test]
    fn falls_back_to_force_ipv4_on_403_and_network_error() {
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Err(PlaybackError::NetworkUnavailable {
                detail: "v6 unreachable".to_string(),
                recoverable: true,
            }),
            Ok(partial_resp(0, 3, 4, b"abcd")),
        ]));

        let mut reader =
            RangeHttpStreamReader::new(http.clone(), sample_source("https://cdn.test/v4"))
                .with_chunk_size(4);
        let mut out = [0u8; 4];
        reader.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"abcd");

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].ip_mode, IpMode::Auto);
        assert_eq!(reqs[1].ip_mode, IpMode::ForceIpv4);
    }

    #[test]
    fn renews_once_on_403_or_410_and_emits_stream_expired_on_second_failure() {
        // First 403 triggers ForceIpv4; second 403 triggers 1-shot renewal; renewed URL succeeds.
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Ok(HttpBytesResponse {
                status: 403,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            Ok(HttpBytesResponse {
                status: 403,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            Ok(partial_resp(0, 3, 4, b"good")),
        ]));
        let renewer = Arc::new(MockRenewer::new(Ok(sample_source(
            "https://cdn.test/fresh",
        ))));

        let mut reader =
            RangeHttpStreamReader::new(http.clone(), sample_source("https://cdn.test/old"))
                .with_renewer(Some(renewer.clone()))
                .with_chunk_size(4);
        let mut out = [0u8; 4];
        reader.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"good");
        assert_eq!(renewer.calls(), 1);
        assert_eq!(reader.source().uri, "https://cdn.test/fresh");

        // Now if renewed stream returns 410, it must NOT renew a second time and must set StreamExpired.
        let http_expired = Arc::new(ScriptedHttpClient::new(vec![
            Ok(HttpBytesResponse {
                status: 410,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            Ok(HttpBytesResponse {
                status: 410,
                headers: Vec::new(),
                body: Vec::new(),
            }),
        ]));
        let renewer2 = Arc::new(MockRenewer::new(Ok(sample_source(
            "https://cdn.test/fresh2",
        ))));
        let mut reader2 =
            RangeHttpStreamReader::new(http_expired, sample_source("https://cdn.test/old2"))
                .with_renewer(Some(renewer2.clone()))
                .with_chunk_size(4);
        let err = reader2.read(&mut out).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert_eq!(renewer2.calls(), 1);
        assert!(matches!(
            reader2.last_error(),
            Some(PlaybackError::StreamExpired {
                recoverable: true,
                ..
            })
        ));
    }

    #[test]
    fn redacts_sensitive_urls_in_network_unavailable_errors() {
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Err(PlaybackError::NetworkUnavailable {
                detail: "failed https://cdn.test/s?sig=topsecret&id=42&pot=xyz".to_string(),
                recoverable: true,
            }),
            Err(PlaybackError::NetworkUnavailable {
                detail: "failed https://cdn.test/s?sig=topsecret&id=42&pot=xyz".to_string(),
                recoverable: true,
            }),
        ]));

        let mut reader = RangeHttpStreamReader::new(
            http,
            sample_source("https://cdn.test/s?sig=topsecret&id=42&pot=xyz"),
        );
        let mut buf = [0u8; 8];
        let _ = reader.read(&mut buf).unwrap_err();
        match reader.last_error() {
            Some(PlaybackError::NetworkUnavailable { detail, .. }) => {
                assert!(!detail.contains("topsecret"));
                assert!(!detail.contains("xyz"));
                assert!(detail.contains("[REDACTED]"));
                assert!(detail.contains("id=42"));
            }
            other => panic!("expected NetworkUnavailable, got {other:?}"),
        }
    }

    #[cfg(feature = "http-client")]
    #[test]
    fn reads_chunks_over_local_tcp_http_server() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::thread;

        use crate::providers::http_client::RustlsHttpClient;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let full_body = b"0123456789ABCDEF".to_vec();
        let server_body = full_body.clone();

        let handle = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 1024];
                let n = stream.read(&mut req_buf).unwrap();
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let range_line = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .unwrap_or("range: bytes=0-7");
                let (_, spec) = range_line.split_once('=').unwrap();
                let (s, e) = spec.trim().split_once('-').unwrap();
                let start: usize = s.parse().unwrap();
                let end: usize = e.parse::<usize>().unwrap().min(server_body.len() - 1);
                let chunk = &server_body[start..=end];
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_body.len(),
                    chunk.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream.write_all(chunk).unwrap();
            }
        });

        let http = Arc::new(RustlsHttpClient::new());
        let mut reader =
            RangeHttpStreamReader::new(http, sample_source(&format!("http://{addr}/stream.m4a")))
                .with_chunk_size(8);

        let mut received = Vec::new();
        reader.read_to_end(&mut received).unwrap();
        handle.join().unwrap();
        assert_eq!(received, full_body);
        assert_eq!(reader.byte_len(), Some(16));
    }

    #[test]
    fn handles_200_ok_429_416_500_404_and_seek_edge_cases() {
        // 200 OK with Content-Length and offset > 0 + SeekFrom::Start + empty read
        let http_200 = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 200,
            headers: vec![("Content-Length".to_string(), "6".to_string())],
            body: b"abcdef".to_vec(),
        })]));
        let mut src = sample_source("https://cdn.test/full");
        src.headers
            .push(("Range".to_string(), "bytes=0-0".to_string()));
        let mut reader = RangeHttpStreamReader::new(http_200, src)
            .with_ip_mode(IpMode::ForceIpv4)
            .with_chunk_size(6);
        assert_eq!(reader.read(&mut []).unwrap(), 0);
        assert!(reader.last_error().is_none());
        assert_eq!(reader.seek(SeekFrom::Start(2)).unwrap(), 2);
        let mut buf = [0u8; 4];
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"cdef");
        assert_eq!(reader.total_len(), Some(6));
        assert_eq!(reader.read(&mut buf).unwrap(), 0);

        // SeekFrom::Current underflow & SeekFrom::End underflow
        assert_eq!(
            reader.seek(SeekFrom::Current(-100)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            reader.seek(SeekFrom::End(-100)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );

        // 429 RateLimited
        let http_429 = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 429,
            headers: vec![("Retry-After".to_string(), "12".to_string())],
            body: Vec::new(),
        })]));
        let mut r429 = RangeHttpStreamReader::new(http_429, sample_source("https://cdn.test/429"));
        assert!(r429.read(&mut buf).is_err());
        assert!(matches!(
            r429.last_error(),
            Some(PlaybackError::RateLimited {
                retry_after_ms: Some(12_000),
                ..
            })
        ));

        // 416 with Content-Range: bytes */4 at offset >= 4 -> clean EOF
        let http_416_eof = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 416,
            headers: vec![("Content-Range".to_string(), "bytes */4".to_string())],
            body: Vec::new(),
        })]));
        let mut r416_eof =
            RangeHttpStreamReader::new(http_416_eof, sample_source("https://cdn.test/416"));
        r416_eof.seek(SeekFrom::Start(4)).unwrap();
        assert_eq!(r416_eof.read(&mut buf).unwrap(), 0);

        // 416 at offset < total -> NetworkUnavailable
        let http_416_err = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 416,
            headers: vec![("Content-Range".to_string(), "bytes */10".to_string())],
            body: Vec::new(),
        })]));
        let mut r416_err =
            RangeHttpStreamReader::new(http_416_err, sample_source("https://cdn.test/416b"));
        assert!(r416_err.read(&mut buf).is_err());
        assert!(matches!(
            r416_err.last_error(),
            Some(PlaybackError::NetworkUnavailable {
                recoverable: false,
                ..
            })
        ));

        // 500 recoverable vs 404 non-recoverable
        let http_500 = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 500,
            headers: Vec::new(),
            body: Vec::new(),
        })]));
        let mut r500 = RangeHttpStreamReader::new(http_500, sample_source("https://cdn.test/500"));
        assert!(r500.read(&mut buf).is_err());
        assert!(matches!(
            r500.last_error(),
            Some(PlaybackError::NetworkUnavailable {
                recoverable: true,
                ..
            })
        ));

        let http_404 = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
        })]));
        let mut r404 = RangeHttpStreamReader::new(http_404, sample_source("https://cdn.test/404"));
        assert!(r404.read(&mut buf).is_err());
        assert!(matches!(
            r404.last_error(),
            Some(PlaybackError::NetworkUnavailable {
                recoverable: false,
                ..
            })
        ));

        // 410 without renewer -> StreamExpired, and 410 with renewer returning RateLimited
        let http_410 = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 410,
            headers: Vec::new(),
            body: Vec::new(),
        })]));
        let mut r410 = RangeHttpStreamReader::new(http_410, sample_source("https://cdn.test/410"));
        assert!(r410.read(&mut buf).is_err());
        assert!(matches!(
            r410.last_error(),
            Some(PlaybackError::StreamExpired { .. })
        ));

        let http_410_rl = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 410,
            headers: Vec::new(),
            body: Vec::new(),
        })]));
        let renewer_rl = Arc::new(MockRenewer::new(Err(PlaybackError::RateLimited {
            provider: ProviderId::YouTube,
            retry_after_ms: Some(5_000),
            recoverable: true,
        })));
        let mut r410_rl =
            RangeHttpStreamReader::new(http_410_rl, sample_source("https://cdn.test/410rl"))
                .with_renewer(Some(renewer_rl));
        assert!(r410_rl.read(&mut buf).is_err());
        assert!(matches!(
            r410_rl.last_error(),
            Some(PlaybackError::RateLimited {
                retry_after_ms: Some(5_000),
                ..
            })
        ));

        // SeekFrom::End when total_len is unknown and server returns wildcard Content-Range
        let http_wild = Arc::new(ScriptedHttpClient::new(vec![Ok(HttpBytesResponse {
            status: 206,
            headers: vec![("Content-Range".to_string(), "bytes 0-3/*".to_string())],
            body: b"abcd".to_vec(),
        })]));
        let mut r_wild =
            RangeHttpStreamReader::new(http_wild, sample_source("https://cdn.test/wild"));
        assert_eq!(
            r_wild.seek(SeekFrom::End(-1)).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
