use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use symphonia::core::io::MediaSource;

use crate::domain::{PlaybackError, StreamSource};
use crate::logging;
use crate::providers::http::{
    is_internal_stream_header, stream_ip_mode, stream_winning_client, HttpBytesResponse,
    HttpClient, HttpRequest, IpMode,
};
use crate::providers::youtube::AudioSourceProvider;

/// Default HTTP Range chunk size (256 KiB) for streaming audio playback.
pub const DEFAULT_RANGE_CHUNK_BYTES: usize = 262_144;

/// Maximum number of client-exclusion renewals allowed on repeated HTTP `403` responses.
pub const MAX_CLIENT_FALLBACK_RENEWALS: usize = 4;

const MAX_403_DIAG_CHARS: usize = 160;
const SAFE_403_DIAG_HEADERS: &[&str] = &[
    "x-error",
    "x-goog-error",
    "x-reject-reason",
    "server",
    "content-type",
    "www-authenticate",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RangeMode {
    #[default]
    Header,
    Query,
}

/// Seekable HTTP Range stream reader backed by [`HttpClient`] with IPv4 fallback,
/// query `range=` fallback on `403`, and reactive stream URL renewal with client exclusion.
pub struct RangeHttpStreamReader {
    http: Arc<dyn HttpClient>,
    source: StreamSource,
    renewer: Option<Arc<dyn AudioSourceProvider>>,
    ip_mode: IpMode,
    winning_client: Option<String>,
    range_mode: RangeMode,
    tried_query_range: bool,
    excluded_clients: Vec<String>,
    chunk_size: usize,
    offset: u64,
    total_len: Option<u64>,
    unseekable_stream: bool,
    logged_open: bool,
    head_buf: Option<Vec<u8>>,
    buf: Vec<u8>,
    buf_start: u64,
    buf_cursor: usize,
    renewed_once: bool,
    last_error: Option<PlaybackError>,
    error_sink: Option<Arc<Mutex<Option<PlaybackError>>>>,
}

impl RangeHttpStreamReader {
    /// Creates a new [`RangeHttpStreamReader`] for `source` using [`DEFAULT_RANGE_CHUNK_BYTES`].
    pub fn new(http: Arc<dyn HttpClient>, source: StreamSource) -> Self {
        let ip_mode = stream_ip_mode(&source);
        let winning_client = stream_winning_client(&source).map(ToString::to_string);
        let total_len = extract_clen_from_url(&source.uri);
        let has_ua = source
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("user-agent") && !v.trim().is_empty());
        logging::info(&format!(
            "stream_reader init codec={:?} sample_rate={} ch={} winning_client={} ip_mode={ip_mode:?} has_user_agent={} initial_total_len={total_len:?} target={}",
            source.codec,
            source.sample_rate_hz,
            source.channels,
            winning_client.as_deref().unwrap_or("none"),
            has_ua,
            logging::summarize_url_for_log(&source.uri),
        ));
        Self {
            http,
            source,
            renewer: None,
            ip_mode,
            winning_client,
            range_mode: RangeMode::Header,
            tried_query_range: false,
            excluded_clients: Vec::new(),
            chunk_size: DEFAULT_RANGE_CHUNK_BYTES,
            offset: 0,
            total_len,
            unseekable_stream: false,
            logged_open: false,
            head_buf: None,
            buf: Vec::new(),
            buf_start: 0,
            buf_cursor: 0,
            renewed_once: false,
            last_error: None,
            error_sink: None,
        }
    }

    /// Attaches an optional shared error sink so wrappers like [`SymphoniaAudioDecoder`] can
    /// recover the exact underlying [`PlaybackError`] if an I/O failure occurs inside Symphonia.
    pub fn with_error_sink(mut self, sink: Option<Arc<Mutex<Option<PlaybackError>>>>) -> Self {
        self.error_sink = sink;
        self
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
        let url = match self.range_mode {
            RangeMode::Header => self.source.uri.clone(),
            RangeMode::Query => with_query_range(&self.source.uri, start, end_inclusive),
        };
        let mut req = HttpRequest::get(url).with_ip_mode(self.ip_mode);
        let mut last_user_agent: Option<&str> = None;
        for (name, value) in &self.source.headers {
            if is_internal_stream_header(name) || name.eq_ignore_ascii_case("range") {
                continue;
            }
            if name.eq_ignore_ascii_case("user-agent") {
                if !value.trim().is_empty() {
                    last_user_agent = Some(value.as_str());
                }
                continue;
            }
            req = req.with_header(name.clone(), value.clone());
        }
        if let Some(ua) = last_user_agent {
            req = req.with_header("User-Agent", ua);
        }
        if self.range_mode == RangeMode::Header {
            req = req.with_header("Range", format!("bytes={start}-{end_inclusive}"));
        }
        req
    }

    fn apply_renewed_source(&mut self, new_source: StreamSource, next_client: Option<String>) {
        self.ip_mode = stream_ip_mode(&new_source);
        self.winning_client = next_client;
        self.total_len = extract_clen_from_url(&new_source.uri);
        self.source = new_source;
        self.range_mode = RangeMode::Header;
        self.tried_query_range = false;
        self.unseekable_stream = false;
        self.logged_open = false;
        self.head_buf = None;
    }

    fn try_renew_stream(&mut self, status: u16) -> Result<bool, PlaybackError> {
        let Some(renewer) = self.renewer.clone() else {
            return Ok(false);
        };

        if status == 403 {
            if let Some(client_name) = self.winning_client.clone() {
                let already_excluded = self
                    .excluded_clients
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&client_name));
                if already_excluded || self.excluded_clients.len() >= MAX_CLIENT_FALLBACK_RENEWALS {
                    return Ok(false);
                }
                self.excluded_clients.push(client_name);
                logging::warn(&format!(
                    "stream_reader http_status=403 action=renew_stream excluded_clients={} target={}",
                    self.excluded_clients.join(","),
                    logging::summarize_url_for_log(&self.source.uri),
                ));
                let excluded_refs: Vec<&str> =
                    self.excluded_clients.iter().map(String::as_str).collect();
                let new_source =
                    match renewer.resolve_stream_excluding(&self.source.track_id, &excluded_refs) {
                        Ok(src) => src,
                        Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
                        Err(_) => return Ok(false),
                    };
                let next_client = stream_winning_client(&new_source).map(ToString::to_string);
                if let Some(ref next) = next_client {
                    if self
                        .excluded_clients
                        .iter()
                        .any(|ex| ex.eq_ignore_ascii_case(next))
                    {
                        return Ok(false);
                    }
                } else if self.renewed_once {
                    return Ok(false);
                } else {
                    self.renewed_once = true;
                }
                self.apply_renewed_source(new_source, next_client);
                return Ok(true);
            }
        }

        if self.renewed_once {
            return Ok(false);
        }
        self.renewed_once = true;
        logging::warn(&format!(
            "stream_reader http_status={status} action=renew_stream target={}",
            logging::summarize_url_for_log(&self.source.uri),
        ));
        let new_source = match renewer.resolve_stream(&self.source.track_id) {
            Ok(src) => src,
            Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
            Err(_) => return Ok(false),
        };
        let next_client = stream_winning_client(&new_source).map(ToString::to_string);
        self.apply_renewed_source(new_source, next_client);
        Ok(true)
    }

    fn log_http_403(&self, req: &HttpRequest, resp: &HttpBytesResponse) {
        let sent_range_mode = match self.range_mode {
            RangeMode::Header => "header",
            RangeMode::Query => "query",
        };
        let sent_origin = req
            .headers
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case("origin"))
            .map(|(_, v)| logging::redact_sensitive_text(v.trim()))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "none".to_string());
        let content_length = resp
            .header("content-length")
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("none");
        let response_diag = format_403_response_diag(resp);
        logging::warn(&format!(
            "stream_reader http_403 winning_client={} ip_mode={:?} sent_range_mode={sent_range_mode} sent_origin={sent_origin} http_status=403 content_length={content_length} response_diag={response_diag} target={}",
            self.winning_client.as_deref().unwrap_or("none"),
            self.ip_mode,
            logging::summarize_url_for_log(&self.source.uri),
        ));
    }

    fn record_error(&mut self, err: PlaybackError) -> PlaybackError {
        if let Some(ref sink) = self.error_sink {
            let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(err.clone());
        }
        self.last_error = Some(err.clone());
        err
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

        if let Some(ref head) = self.head_buf {
            if self.offset < head.len() as u64 {
                self.buf = head.clone();
                self.buf_start = 0;
                self.buf_cursor = usize::try_from(self.offset).unwrap_or(0);
                return Ok(!self.buf.is_empty());
            }
        }

        let span =
            u64::try_from(self.chunk_size.max(1)).unwrap_or(DEFAULT_RANGE_CHUNK_BYTES as u64);
        let mut end = self.offset.saturating_add(span.saturating_sub(1));
        if let Some(total) = self.total_len {
            end = end.min(total.saturating_sub(1));
        }
        let requested_span = end.saturating_sub(self.offset).saturating_add(1);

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

            if resp.status == 403 {
                self.log_http_403(&req, &resp);
                if self.range_mode == RangeMode::Header && !self.tried_query_range {
                    self.range_mode = RangeMode::Query;
                    self.tried_query_range = true;
                    continue;
                }
                if self.ip_mode == IpMode::Auto {
                    self.ip_mode = IpMode::ForceIpv4;
                    continue;
                }
                if self.try_renew_stream(403)? {
                    continue;
                }
                return Err(PlaybackError::StreamExpired {
                    track_id: self.source.track_id.clone(),
                    recoverable: true,
                });
            }

            if resp.status == 410 {
                if self.try_renew_stream(410)? {
                    continue;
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

            return self.ingest_success_response(resp, requested_span);
        }
    }

    fn ingest_success_response(
        &mut self,
        resp: HttpBytesResponse,
        requested_span: u64,
    ) -> Result<bool, PlaybackError> {
        let mime = resp.header("content-type").unwrap_or("none").to_string();
        let content_length = resp.header("content-length").unwrap_or("none").to_string();
        let content_range = resp.header("content-range").unwrap_or("none").to_string();
        let status = resp.status;

        if status == 206 {
            if let Some(total) = resp
                .header("content-range")
                .and_then(parse_content_range_total)
            {
                self.total_len = Some(total);
                self.unseekable_stream = false;
            } else if self.total_len.is_none() {
                self.unseekable_stream = true;
            }
            self.buf = resp.body;
        } else if self.range_mode == RangeMode::Query {
            // In `RangeMode::Query`, googlevideo responds `200 OK` with ONLY the requested
            // `[offset .. offset + body.len())` slice rather than the full payload from byte 0.
            if self.total_len.is_none() {
                self.total_len = resp
                    .header("content-range")
                    .and_then(parse_content_range_total)
                    .or_else(|| extract_clen_from_url(&self.source.uri));
            }
            self.buf = resp.body;
            if (self.buf.len() as u64) < requested_span {
                self.total_len = Some(self.offset.saturating_add(self.buf.len() as u64));
            }
            self.unseekable_stream = self.total_len.is_none();
        } else {
            // 200 OK in Header mode: server ignored Range or returned full payload.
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
            self.unseekable_stream = false;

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

        if !self.logged_open {
            self.logged_open = true;
            logging::info(&format!(
                "stream_reader opened http_status={status} codec={:?} mime={} content_length={} content_range={} total_len={:?} seekable={} chunk_bytes={} target={}",
                self.source.codec,
                mime,
                content_length,
                content_range,
                self.total_len,
                !self.unseekable_stream,
                self.buf.len(),
                logging::summarize_url_for_log(&self.source.uri),
            ));
        }

        if self.offset == 0 && self.head_buf.is_none() && !self.buf.is_empty() {
            let cache_len = self.buf.len().min(self.chunk_size);
            if let Some(head_slice) = self.buf.get(..cache_len) {
                self.head_buf = Some(head_slice.to_vec());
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
                    let stored = self.record_error(err);
                    logging::warn(&format!(
                        "stream_reader read_error variant={} detail={}",
                        logging::playback_error_variant(&stored),
                        logging::redact_sensitive_text(&stored.to_string()),
                    ));
                    return Err(io::Error::other(stored.to_string()));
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
                        let stored = self.record_error(err);
                        logging::warn(&format!(
                            "stream_reader seek_error variant={} detail={}",
                            logging::playback_error_variant(&stored),
                            logging::redact_sensitive_text(&stored.to_string()),
                        ));
                        return Err(io::Error::new(
                            io::ErrorKind::Unsupported,
                            stored.to_string(),
                        ));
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
        !self.unseekable_stream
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

fn with_query_range(url: &str, start: u64, end_inclusive: u64) -> String {
    let (before_frag, frag) = match url.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (url, None),
    };
    let mut result = match before_frag.split_once('?') {
        Some((base, query)) => {
            let mut pairs: Vec<String> = query
                .split('&')
                .filter(|pair| !pair.is_empty())
                .filter(|pair| {
                    let key = pair.split_once('=').map_or(*pair, |(k, _)| k).trim();
                    !key.eq_ignore_ascii_case("range")
                })
                .map(ToString::to_string)
                .collect();
            pairs.push(format!("range={start}-{end_inclusive}"));
            format!("{base}?{}", pairs.join("&"))
        }
        None => format!("{before_frag}?range={start}-{end_inclusive}"),
    };
    if let Some(fragment) = frag {
        result.push('#');
        result.push_str(fragment);
    }
    result
}

fn extract_clen_from_url(url: &str) -> Option<u64> {
    let (before_frag, _) = url.split_once('#').unwrap_or((url, ""));
    let (_, query) = before_frag.split_once('?')?;
    for pair in query.split('&') {
        if let Some((key, val)) = pair.split_once('=') {
            if key.trim().eq_ignore_ascii_case("clen") {
                return val.trim().parse::<u64>().ok();
            }
        }
    }
    None
}

fn format_403_response_diag(resp: &HttpBytesResponse) -> String {
    let mut parts = Vec::new();
    for &header_name in SAFE_403_DIAG_HEADERS {
        if let Some(val) = resp.header(header_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                parts.push(format!("{header_name}={trimmed}"));
            }
        }
    }

    if !resp.body.is_empty() {
        if let Ok(text) = std::str::from_utf8(&resp.body) {
            let is_printable = text
                .chars()
                .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));
            if is_printable {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    parts.push(format!("body={trimmed}"));
                }
            }
        }
    }

    if parts.is_empty() {
        return "none".to_string();
    }

    let combined = parts.join("; ");
    let redacted = logging::redact_sensitive_text(&combined);
    let normalized = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return "none".to_string();
    }

    truncate_utf8_chars(&normalized, MAX_403_DIAG_CHARS)
}

fn truncate_utf8_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => text.get(..byte_idx).unwrap_or(text).to_string(),
        None => text.to_string(),
    }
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
    logging::redact_sensitive_text(text)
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
            Ok(partial_resp(4, 7, 10, &payload[4..8])),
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

        // Seek from end (-8 => offset 2): [2, 3] come from cached head_buf, [4, 5] from bytes=4-7.
        let pos = reader.seek(SeekFrom::End(-8)).unwrap();
        assert_eq!(pos, 2);
        let mut slice = [0u8; 4];
        reader.read_exact(&mut slice).unwrap();
        assert_eq!(slice, [2, 3, 4, 5]);

        // Seeking backwards inside the active chunk [4..8) does not issue another HTTP request.
        assert_eq!(reader.seek(SeekFrom::Current(-2)).unwrap(), 4);
        let mut two = [0u8; 2];
        reader.read_exact(&mut two).unwrap();
        assert_eq!(two, [4, 5]);

        let recorded = http.recorded();
        assert_eq!(recorded.len(), 4);
        assert_eq!(recorded[0].header_value("Range"), Some("bytes=0-3"));
        assert_eq!(recorded[1].header_value("Range"), Some("bytes=4-7"));
        assert_eq!(recorded[2].header_value("Range"), Some("bytes=8-9"));
        assert_eq!(recorded[3].header_value("Range"), Some("bytes=4-7"));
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
        // 1st 403 -> Query range; 2nd 403 -> ForceIpv4; 3rd 403 -> 1-shot renewal; renewed URL succeeds.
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

    #[test]
    fn propagates_user_agent_marks_wildcard_range_unseekable_and_records_error_sink() {
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Ok(HttpBytesResponse {
                status: 206,
                headers: vec![
                    ("Content-Type".to_string(), "audio/mp4".to_string()),
                    ("Content-Range".to_string(), "bytes 0-3/*".to_string()),
                ],
                body: b"ftyp".to_vec(),
            }),
            Ok(HttpBytesResponse {
                status: 410,
                headers: Vec::new(),
                body: Vec::new(),
            }),
        ]));

        let error_sink = Arc::new(Mutex::new(None));
        let mut source = sample_source("https://cdn.test/itag140");
        source.headers = vec![
            ("User-Agent".to_string(), "VisionOS-UA/0.1".to_string()),
            ("Origin".to_string(), "https://www.youtube.com".to_string()),
        ];

        let mut reader = RangeHttpStreamReader::new(http.clone(), source)
            .with_chunk_size(4)
            .with_error_sink(Some(Arc::clone(&error_sink)));

        let mut buf = [0u8; 4];
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ftyp");
        assert!(!reader.is_seekable());
        assert_eq!(reader.byte_len(), None);

        let err = reader.read(&mut buf).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert!(matches!(
            *error_sink.lock().unwrap(),
            Some(PlaybackError::StreamExpired { .. })
        ));

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].header_value("User-Agent"), Some("VisionOS-UA/0.1"));
        assert_eq!(reqs[1].header_value("User-Agent"), Some("VisionOS-UA/0.1"));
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

    #[test]
    fn propagates_internal_ip_mode_origin_referer_and_strips_internal_headers() {
        use crate::providers::http::{set_stream_ip_mode, set_stream_winning_client};

        let http = Arc::new(ScriptedHttpClient::new(vec![Ok(partial_resp(
            0, 3, 4, b"data",
        ))]));
        let mut source = sample_source("https://cdn.test/videoplayback?itag=140");
        source.headers = vec![
            ("User-Agent".to_string(), "WebEmbed-UA".to_string()),
            ("Origin".to_string(), "https://www.youtube.com".to_string()),
            (
                "Referer".to_string(),
                "https://www.youtube.com/".to_string(),
            ),
            ("X-Flumusic-Custom".to_string(), "secret".to_string()),
        ];
        set_stream_ip_mode(&mut source, IpMode::ForceIpv4);
        set_stream_winning_client(&mut source, "WEB_EMBEDDED_PLAYER");

        let mut reader = RangeHttpStreamReader::new(http.clone(), source).with_chunk_size(4);
        let mut out = [0u8; 4];
        reader.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"data");

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].ip_mode, IpMode::ForceIpv4);
        assert_eq!(reqs[0].header_value("User-Agent"), Some("WebEmbed-UA"));
        assert_eq!(
            reqs[0].header_value("Origin"),
            Some("https://www.youtube.com")
        );
        assert_eq!(
            reqs[0].header_value("Referer"),
            Some("https://www.youtube.com/")
        );
        assert!(!reqs[0]
            .headers
            .iter()
            .any(|(k, _)| is_internal_stream_header(k)));
    }

    #[test]
    fn falls_back_to_query_range_on_403_persists_across_200_ok_chunks_with_and_without_clen() {
        // 1. With clen=10 and existing range=0-0 + #frag: 403 -> Query mode, 200 OK multi-chunk + clean EOF.
        let full = b"0123456789".to_vec();
        let http_clen = Arc::new(ScriptedHttpClient::new(vec![
            Ok(HttpBytesResponse {
                status: 403,
                headers: vec![("x-reject-reason".to_string(), "range_hdr".to_string())],
                body: Vec::new(),
            }),
            Ok(HttpBytesResponse {
                status: 200,
                headers: vec![("Content-Length".to_string(), "4".to_string())],
                body: full[0..4].to_vec(),
            }),
            Ok(HttpBytesResponse {
                status: 200,
                headers: vec![("Content-Length".to_string(), "4".to_string())],
                body: full[4..8].to_vec(),
            }),
            Ok(HttpBytesResponse {
                status: 200,
                headers: vec![("Content-Length".to_string(), "2".to_string())],
                body: full[8..10].to_vec(),
            }),
        ]));

        let mut reader = RangeHttpStreamReader::new(
            http_clen.clone(),
            sample_source("https://cdn.test/videoplayback?itag=140&range=0-0&clen=10#frag"),
        )
        .with_chunk_size(4);

        let mut received = Vec::new();
        reader.read_to_end(&mut received).unwrap();
        assert_eq!(received, full);
        assert!(reader.is_seekable());
        assert_eq!(reader.byte_len(), Some(10));

        let reqs = http_clen.recorded();
        assert_eq!(reqs.len(), 4);
        assert_eq!(reqs[0].header_value("Range"), Some("bytes=0-3"));
        assert!(!reqs[0].url.contains("range=0-3"));

        for (idx, expected_range) in ["range=0-3", "range=4-7", "range=8-9"].iter().enumerate() {
            let req = &reqs[idx + 1];
            assert_eq!(req.header_value("Range"), None);
            assert!(req.url.contains(expected_range), "url was {}", req.url);
            assert!(req.url.ends_with("#frag"));
            assert_eq!(req.url.matches("range=").count(), 1);
            assert_eq!(req.ip_mode, IpMode::Auto);
        }

        // 2. Without clen=: 200 OK returns 4 bytes then short 2-byte chunk -> marks unseekable initially,
        //    then fixes total_len on short chunk and reaches clean EOF.
        let http_no_clen = Arc::new(ScriptedHttpClient::new(vec![
            Ok(HttpBytesResponse {
                status: 403,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            Ok(HttpBytesResponse {
                status: 200,
                headers: vec![("Content-Length".to_string(), "4".to_string())],
                body: b"abcd".to_vec(),
            }),
            Ok(HttpBytesResponse {
                status: 200,
                headers: vec![("Content-Length".to_string(), "2".to_string())],
                body: b"ef".to_vec(),
            }),
        ]));

        let mut reader_no_clen = RangeHttpStreamReader::new(
            http_no_clen.clone(),
            sample_source("https://cdn.test/videoplayback?itag=140"),
        )
        .with_chunk_size(4);

        let mut first_four = [0u8; 4];
        reader_no_clen.read_exact(&mut first_four).unwrap();
        assert_eq!(&first_four, b"abcd");
        assert!(!reader_no_clen.is_seekable());
        assert_eq!(reader_no_clen.byte_len(), None);

        let mut rest = Vec::new();
        reader_no_clen.read_to_end(&mut rest).unwrap();
        assert_eq!(&rest, b"ef");
        assert_eq!(reader_no_clen.byte_len(), Some(6));
    }

    #[test]
    fn excludes_winning_client_on_403_renewal_rejects_repeated_client_and_caps_at_max_renewals() {
        use crate::providers::http::{set_stream_ip_mode, set_stream_winning_client};

        struct CascadeRenewer {
            calls: Mutex<Vec<Vec<String>>>,
            next_sources: Mutex<VecDeque<Result<StreamSource, PlaybackError>>>,
        }

        impl AudioSourceProvider for CascadeRenewer {
            fn provider_id(&self) -> ProviderId {
                ProviderId::YouTube
            }
            fn search(&self, _query: &str) -> Result<crate::domain::SearchResult, PlaybackError> {
                unreachable!()
            }
            fn resolve_stream(&self, _track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
                unreachable!("should call resolve_stream_excluding on 403")
            }
            fn resolve_stream_excluding(
                &self,
                _track_id: &TrackId,
                excluded_clients: &[&str],
            ) -> Result<StreamSource, PlaybackError> {
                self.calls
                    .lock()
                    .unwrap()
                    .push(excluded_clients.iter().map(|s| (*s).to_string()).collect());
                self.next_sources.lock().unwrap().pop_front().unwrap()
            }
        }

        fn source_with_client(uri: &str, client: &str, ip_mode: IpMode) -> StreamSource {
            let mut s = sample_source(uri);
            set_stream_winning_client(&mut s, client);
            set_stream_ip_mode(&mut s, ip_mode);
            s
        }

        // 1. ANDROID_VR fails 403 (Header -> Query; ForceIpv4 already set), renews excluding ANDROID_VR -> ANDROID succeeds.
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
            Ok(partial_resp(0, 3, 4, b"ok!!")),
        ]));
        let renewer = Arc::new(CascadeRenewer {
            calls: Mutex::new(Vec::new()),
            next_sources: Mutex::new(VecDeque::from(vec![Ok(source_with_client(
                "https://cdn.test/android",
                "ANDROID",
                IpMode::Auto,
            ))])),
        });

        let mut reader = RangeHttpStreamReader::new(
            http,
            source_with_client("https://cdn.test/vr", "ANDROID_VR", IpMode::ForceIpv4),
        )
        .with_renewer(Some(renewer.clone()))
        .with_chunk_size(4);

        let mut out = [0u8; 4];
        reader.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"ok!!");
        assert_eq!(
            *renewer.calls.lock().unwrap(),
            vec![vec!["ANDROID_VR".to_string()]]
        );

        // 2. If resolve_stream_excluding returns a source from an already-excluded client, fail with StreamExpired.
        let http_dup = Arc::new(ScriptedHttpClient::new(vec![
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
        ]));
        let renewer_dup = Arc::new(CascadeRenewer {
            calls: Mutex::new(Vec::new()),
            next_sources: Mutex::new(VecDeque::from(vec![Ok(source_with_client(
                "https://cdn.test/vr-again",
                "ANDROID_VR",
                IpMode::ForceIpv4,
            ))])),
        });
        let mut reader_dup = RangeHttpStreamReader::new(
            http_dup,
            source_with_client("https://cdn.test/vr", "ANDROID_VR", IpMode::ForceIpv4),
        )
        .with_renewer(Some(renewer_dup))
        .with_chunk_size(4);
        assert!(reader_dup.read(&mut out).is_err());
        assert!(matches!(
            reader_dup.last_error(),
            Some(PlaybackError::StreamExpired { .. })
        ));

        // 3. Cap renewals at MAX_CLIENT_FALLBACK_RENEWALS (4).
        let mut responses_cap = Vec::new();
        // Initial + 4 renewed clients = 5 clients total, each failing Header(403) + Query(403) on ForceIpv4.
        for _ in 0..(MAX_CLIENT_FALLBACK_RENEWALS + 1) * 2 {
            responses_cap.push(Ok(HttpBytesResponse {
                status: 403,
                headers: Vec::new(),
                body: Vec::new(),
            }));
        }
        let renewer_cap = Arc::new(CascadeRenewer {
            calls: Mutex::new(Vec::new()),
            next_sources: Mutex::new(VecDeque::from(vec![
                Ok(source_with_client(
                    "https://cdn.test/c1",
                    "C1",
                    IpMode::ForceIpv4,
                )),
                Ok(source_with_client(
                    "https://cdn.test/c2",
                    "C2",
                    IpMode::ForceIpv4,
                )),
                Ok(source_with_client(
                    "https://cdn.test/c3",
                    "C3",
                    IpMode::ForceIpv4,
                )),
                Ok(source_with_client(
                    "https://cdn.test/c4",
                    "C4",
                    IpMode::ForceIpv4,
                )),
            ])),
        });
        let mut reader_cap = RangeHttpStreamReader::new(
            Arc::new(ScriptedHttpClient::new(responses_cap)),
            source_with_client("https://cdn.test/c0", "C0", IpMode::ForceIpv4),
        )
        .with_renewer(Some(renewer_cap.clone()))
        .with_chunk_size(4);
        assert!(reader_cap.read(&mut out).is_err());
        assert_eq!(
            renewer_cap.calls.lock().unwrap().len(),
            MAX_CLIENT_FALLBACK_RENEWALS
        );
        assert!(matches!(
            reader_cap.last_error(),
            Some(PlaybackError::StreamExpired { .. })
        ));
    }

    #[test]
    fn http_403_logs_required_redacted_fields_and_ignores_binary_bodies() {
        use crate::providers::http::{set_stream_ip_mode, set_stream_winning_client};

        let long_body = format!(
            "forbidden https://cdn.test/x?sig=SECRET_SIG&pot=SECRET_POT visitorData=SECRET_VD {}",
            "z".repeat(200)
        );
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Ok(HttpBytesResponse {
                status: 403,
                headers: vec![
                    ("Content-Length".to_string(), long_body.len().to_string()),
                    ("X-Error".to_string(), "denied".to_string()),
                    ("X-Goog-Error".to_string(), "bot_check".to_string()),
                    ("Server".to_string(), "gvs 1.0".to_string()),
                    ("Content-Type".to_string(), "text/plain".to_string()),
                ],
                body: long_body.into_bytes(),
            }),
            // Binary body on query attempt must be ignored in response_diag
            Ok(HttpBytesResponse {
                status: 403,
                headers: vec![("Content-Length".to_string(), "4".to_string())],
                body: vec![0x00, 0xff, 0xfe, 0x01],
            }),
        ]));

        let mut src = sample_source("https://cdn.test/videoplayback?itag=140&sig=URL_SECRET");
        src.headers = vec![
            ("User-Agent".to_string(), "WebUA".to_string()),
            ("Origin".to_string(), "https://www.youtube.com".to_string()),
        ];
        set_stream_ip_mode(&mut src, IpMode::ForceIpv4);
        set_stream_winning_client(&mut src, "WEB");

        let mut reader = RangeHttpStreamReader::new(http, src).with_chunk_size(4);
        let mut buf = [0u8; 4];
        let (res, logs) = logging::capture_logs(|| reader.read(&mut buf));
        assert!(res.is_err());

        let warn_403: Vec<&str> = logs
            .iter()
            .filter(|(lvl, msg)| {
                *lvl == logging::LogLevel::Warn && msg.contains("stream_reader http_403 ")
            })
            .map(|(_, msg)| msg.as_str())
            .collect();
        assert_eq!(warn_403.len(), 2);

        let line1 = warn_403[0];
        assert!(line1.contains("winning_client=WEB"));
        assert!(line1.contains("ip_mode=ForceIpv4"));
        assert!(line1.contains("sent_range_mode=header"));
        assert!(line1.contains("sent_origin=https://www.youtube.com"));
        assert!(line1.contains("http_status=403"));
        assert!(line1.contains("content_length="));
        assert!(line1.contains("response_diag="));
        assert!(line1.contains("target="));
        assert!(!line1.contains("SECRET_SIG"));
        assert!(!line1.contains("SECRET_POT"));
        assert!(!line1.contains("SECRET_VD"));
        assert!(!line1.contains("URL_SECRET"));

        // Verify response_diag <= 160 chars
        let diag_part = line1
            .split("response_diag=")
            .nth(1)
            .unwrap()
            .split(" target=")
            .next()
            .unwrap();
        assert!(
            diag_part.chars().count() <= 160,
            "diag was {}",
            diag_part.chars().count()
        );

        let line2 = warn_403[1];
        assert!(line2.contains("sent_range_mode=query"));
        assert!(line2.contains("response_diag=none"));
    }

    #[cfg(feature = "http-client")]
    #[test]
    fn local_server_exercises_query_range_fallback_and_strips_internal_headers() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::thread;

        use crate::providers::http::{set_stream_ip_mode, set_stream_winning_client};
        use crate::providers::http_client::RustlsHttpClient;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let full_body = b"0123456789AB".to_vec();
        let server_body = full_body.clone();

        let handle = thread::spawn(move || {
            let mut captured = Vec::new();
            // 1. Header Range -> 403
            // 2. Query range=0-5 -> 200 OK (slice 0..6)
            // 3. Query range=6-11 -> 200 OK (slice 6..12)
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap();
                let req_str = String::from_utf8_lossy(&req_buf[..n]).into_owned();
                captured.push(req_str.clone());

                if idx == 0 {
                    let resp = "HTTP/1.1 403 Forbidden\r\nX-Error: range-header-blocked\r\nContent-Length: 7\r\nConnection: close\r\n\r\nblocked";
                    stream.write_all(resp.as_bytes()).unwrap();
                } else {
                    let first_line = req_str.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("");
                    let range_param = path
                        .split_once('?')
                        .and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("range=")))
                        .unwrap();
                    let (s, e) = range_param.split_once('-').unwrap();
                    let start: usize = s.parse().unwrap();
                    let end: usize = e.parse::<usize>().unwrap().min(server_body.len() - 1);
                    let slice = &server_body[start..=end];
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        slice.len()
                    );
                    stream.write_all(header.as_bytes()).unwrap();
                    stream.write_all(slice).unwrap();
                }
            }
            captured
        });

        let mut source = sample_source(&format!(
            "http://{addr}/videoplayback?itag=140&clen={}",
            full_body.len()
        ));
        source.headers = vec![
            ("User-Agent".to_string(), "M5F-Test-UA".to_string()),
            ("Origin".to_string(), "https://www.youtube.com".to_string()),
            (
                "Referer".to_string(),
                "https://www.youtube.com/".to_string(),
            ),
        ];
        set_stream_ip_mode(&mut source, IpMode::ForceIpv4);
        set_stream_winning_client(&mut source, "WEB_EMBEDDED_PLAYER");

        let http = Arc::new(RustlsHttpClient::new());
        let mut reader = RangeHttpStreamReader::new(http, source).with_chunk_size(6);
        let mut received = Vec::new();
        reader.read_to_end(&mut received).unwrap();
        let captured = handle.join().unwrap();

        assert_eq!(received, full_body);
        assert_eq!(captured.len(), 3);
        for raw_req in &captured {
            let lower = raw_req.to_ascii_lowercase();
            assert!(!lower.contains("x-flumusic-"));
            assert!(lower.contains("origin: https://www.youtube.com"));
            assert!(lower.contains("referer: https://www.youtube.com/"));
        }
        assert!(captured[1].contains("range=0-5"));
        assert!(!captured[1].to_ascii_lowercase().contains("\r\nrange:"));
        assert!(captured[2].contains("range=6-11"));
        assert!(!captured[2].to_ascii_lowercase().contains("\r\nrange:"));
    }

    #[test]
    fn default_chunk_is_256kib_prepopulates_clen_and_caches_head_buf_without_refetch() {
        assert_eq!(DEFAULT_RANGE_CHUNK_BYTES, 262_144);

        let payload: Vec<u8> = (0..16u8).collect();
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Ok(partial_resp(0, 3, 16, &payload[0..4])),
            Ok(partial_resp(12, 15, 16, &payload[12..16])),
            // After seeking back to offset 0 and reading past head_buf[0..4], offset 4 is fetched.
            Ok(partial_resp(4, 7, 16, &payload[4..8])),
        ]));

        let mut reader = RangeHttpStreamReader::new(
            http.clone(),
            sample_source("https://cdn.test/videoplayback?itag=140&clen=16"),
        )
        .with_chunk_size(4);

        // Pre-populated total_len from clen= avoids extra HTTP request on SeekFrom::End before any read.
        assert_eq!(reader.byte_len(), Some(16));
        assert_eq!(reader.total_len(), Some(16));

        let mut head = [0u8; 4];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(head, [0, 1, 2, 3]);

        // Seek near end (uses pre-populated clen=16 without extra offset-0 request).
        assert_eq!(reader.seek(SeekFrom::End(-4)).unwrap(), 12);
        let mut tail = [0u8; 4];
        reader.read_exact(&mut tail).unwrap();
        assert_eq!(tail, [12, 13, 14, 15]);

        // Seek back to offset 0 and offset 2 during probe: served from head_buf with ZERO HTTP requests!
        assert_eq!(reader.seek(SeekFrom::Start(0)).unwrap(), 0);
        let mut head_again = [0u8; 4];
        reader.read_exact(&mut head_again).unwrap();
        assert_eq!(head_again, [0, 1, 2, 3]);

        assert_eq!(reader.seek(SeekFrom::Start(2)).unwrap(), 2);
        let mut sub_head = [0u8; 2];
        reader.read_exact(&mut sub_head).unwrap();
        assert_eq!(sub_head, [2, 3]);

        // Advancing past head_buf into offset 4 triggers the next chunk fetch.
        let mut next_chunk = [0u8; 4];
        reader.read_exact(&mut next_chunk).unwrap();
        assert_eq!(next_chunk, [4, 5, 6, 7]);

        let reqs = http.recorded();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[0].header_value("Range"), Some("bytes=0-3"));
        assert_eq!(reqs[1].header_value("Range"), Some("bytes=12-15"));
        assert_eq!(reqs[2].header_value("Range"), Some("bytes=4-7"));
    }

    #[test]
    fn renewal_clears_head_buf_and_updates_clen_from_new_source() {
        let http = Arc::new(ScriptedHttpClient::new(vec![
            Ok(partial_resp(0, 3, 12, b"old0")),
            Ok(HttpBytesResponse {
                status: 410,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            Ok(partial_resp(4, 7, 20, b"new1")),
            Ok(partial_resp(0, 3, 20, b"new0")),
        ]));
        let renewer = Arc::new(MockRenewer::new(Ok(sample_source(
            "https://cdn.test/fresh?clen=20",
        ))));

        let mut reader =
            RangeHttpStreamReader::new(http.clone(), sample_source("https://cdn.test/old?clen=12"))
                .with_renewer(Some(renewer))
                .with_chunk_size(4);

        assert_eq!(reader.total_len(), Some(12));
        let mut buf = [0u8; 4];
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"old0");

        // Next read at offset 4 gets 410 -> renews source -> clears head_buf & updates total_len to 20.
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"new1");
        assert_eq!(reader.total_len(), Some(20));

        // Seeking back to 0 must NOT return stale "old0" from old head_buf; it fetches "new0".
        reader.seek(SeekFrom::Start(0)).unwrap();
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"new0");
    }
}
