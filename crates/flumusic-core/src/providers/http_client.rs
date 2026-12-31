use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ureq::config::{Config, IpFamily};
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::Agent;
use url::Url;

use crate::domain::PlaybackError;
use crate::providers::http::{
    HttpBytesResponse, HttpClient, HttpMethod, HttpRequest, HttpResponse, IpMode,
    DEFAULT_CONNECT_TIMEOUT_MS, DEFAULT_READ_TIMEOUT_MS,
};

const MAX_BYTES_RESPONSE_SIZE: u64 = 8 * 1024 * 1024;
type RawHttpResponse = (u16, Vec<(String, String)>, ureq::http::Response<ureq::Body>);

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

/// Synchronous [`HttpClient`] backed by `ureq` with pure-Rust `rustls` TLS.
#[derive(Debug, Clone)]
pub struct RustlsHttpClient {
    auto_agent: Arc<Agent>,
    ipv4_agent: Arc<Agent>,
}

impl Default for RustlsHttpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl RustlsHttpClient {
    /// Creates a new [`RustlsHttpClient`] and ensures the `ring` TLS crypto provider is installed.
    pub fn new() -> Self {
        install_ring_crypto_provider();
        Self {
            auto_agent: Arc::new(build_agent(
                IpMode::Auto,
                DEFAULT_CONNECT_TIMEOUT_MS,
                DEFAULT_READ_TIMEOUT_MS,
            )),
            ipv4_agent: Arc::new(build_agent(
                IpMode::ForceIpv4,
                DEFAULT_CONNECT_TIMEOUT_MS,
                DEFAULT_READ_TIMEOUT_MS,
            )),
        }
    }

    fn send_raw(
        &self,
        request: &HttpRequest,
        method: HttpMethod,
    ) -> Result<RawHttpResponse, PlaybackError> {
        let connect_ms = request.connect_timeout_ms.max(1);
        let read_ms = request.read_timeout_ms.max(1);
        let agent = match request.ip_mode {
            IpMode::Auto => self.auto_agent.as_ref(),
            IpMode::ForceIpv4 => self.ipv4_agent.as_ref(),
        };
        let custom_timeouts =
            connect_ms != DEFAULT_CONNECT_TIMEOUT_MS || read_ms != DEFAULT_READ_TIMEOUT_MS;

        let response = match method {
            HttpMethod::Get => {
                let mut builder = agent.get(&request.url);
                if custom_timeouts {
                    builder = builder
                        .config()
                        .timeout_connect(Some(Duration::from_millis(connect_ms)))
                        .timeout_recv_response(Some(Duration::from_millis(read_ms)))
                        .timeout_recv_body(Some(Duration::from_millis(read_ms)))
                        .build();
                }
                for (name, value) in &request.headers {
                    builder = builder.header(name.as_str(), value.as_str());
                }
                builder
                    .call()
                    .map_err(|err| map_ureq_error(&request.url, &err))?
            }
            HttpMethod::Post => {
                let mut builder = agent.post(&request.url);
                if custom_timeouts {
                    builder = builder
                        .config()
                        .timeout_connect(Some(Duration::from_millis(connect_ms)))
                        .timeout_recv_response(Some(Duration::from_millis(read_ms)))
                        .timeout_recv_body(Some(Duration::from_millis(read_ms)))
                        .build();
                }
                for (name, value) in &request.headers {
                    builder = builder.header(name.as_str(), value.as_str());
                }
                let payload = request.body.as_deref().unwrap_or("");
                builder
                    .send(payload)
                    .map_err(|err| map_ureq_error(&request.url, &err))?
            }
        };

        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                let value_str = match value.to_str() {
                    Ok(valid) => valid.to_string(),
                    Err(_) => String::from_utf8_lossy(value.as_bytes()).into_owned(),
                };
                (name.as_str().to_string(), value_str)
            })
            .collect();

        Ok((status, headers, response))
    }

    fn execute(
        &self,
        request: &HttpRequest,
        method: HttpMethod,
    ) -> Result<HttpResponse, PlaybackError> {
        let (status, headers, mut response) = self.send_raw(request, method)?;

        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|err| map_ureq_error(&request.url, &err))?;

        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

impl HttpClient for RustlsHttpClient {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        self.execute(request, HttpMethod::Get)
    }

    fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
        let (status, headers, mut response) = self.send_raw(request, HttpMethod::Get)?;
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES_RESPONSE_SIZE)
            .read_to_vec()
            .map_err(|err| map_ureq_error(&request.url, &err))?;

        Ok(HttpBytesResponse {
            status,
            headers,
            body,
        })
    }

    fn post(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        self.execute(request, HttpMethod::Post)
    }
}

#[derive(Debug, Default)]
struct Ipv4OnlyResolver {
    inner: DefaultResolver,
}

impl Resolver for Ipv4OnlyResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let resolved = self.inner.resolve(uri, config, timeout)?;
        let ipv4_only = filter_ipv4_addrs(resolved.iter().copied());
        if ipv4_only.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        let mut out = self.empty();
        for addr in ipv4_only {
            if out.len() < 16 {
                out.push(addr);
            }
        }
        Ok(out)
    }
}

#[allow(deprecated)] // Intentional `ring` provider for Android NDK compatibility (no `aws-lc-sys` / `cmake`).
fn install_ring_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn build_agent(ip_mode: IpMode, connect_timeout_ms: u64, read_timeout_ms: u64) -> Agent {
    let connect_timeout = Duration::from_millis(connect_timeout_ms.max(1));
    let read_timeout = Duration::from_millis(read_timeout_ms.max(1));
    let tls_config = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .build();

    let mut config_builder = Agent::config_builder()
        .http_status_as_error(false)
        .tls_config(tls_config)
        .timeout_connect(Some(connect_timeout))
        .timeout_recv_response(Some(read_timeout))
        .timeout_recv_body(Some(read_timeout));

    if ip_mode == IpMode::ForceIpv4 {
        config_builder = config_builder.ip_family(IpFamily::Ipv4Only);
    }

    let config = config_builder.build();
    match ip_mode {
        IpMode::Auto => Agent::new_with_config(config),
        IpMode::ForceIpv4 => Agent::with_parts(
            config,
            DefaultConnector::default(),
            Ipv4OnlyResolver::default(),
        ),
    }
}

/// Filters a collection of socket addresses to keep only IPv4 addresses.
pub fn filter_ipv4_addrs(addrs: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    addrs.into_iter().filter(SocketAddr::is_ipv4).collect()
}

/// Redacts sensitive query parameters and userinfo from a URL string.
pub fn redact_sensitive_url(raw_url: &str) -> String {
    if let Ok(mut parsed) = Url::parse(raw_url) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);

        if parsed.query().is_some() {
            let pairs: Vec<(String, String)> = parsed
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();

            if pairs.is_empty() {
                parsed.set_query(Some(""));
            } else {
                let redacted_query = pairs
                    .into_iter()
                    .map(|(key, value)| {
                        let encoded_key: String =
                            url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
                        if is_sensitive_query_key(&key) {
                            format!("{encoded_key}=[REDACTED]")
                        } else {
                            let encoded_val: String =
                                url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
                            format!("{encoded_key}={encoded_val}")
                        }
                    })
                    .collect::<Vec<String>>()
                    .join("&");
                parsed.set_query(Some(&redacted_query));
            }
        }

        return parsed.to_string();
    }

    redact_invalid_url_fallback(raw_url)
}

/// Finds `http://` and `https://` URLs inside freeform text and redacts each one.
pub fn redact_urls_in_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while let Some(slice) = text.get(cursor..) {
        let next_http = slice.find("http://");
        let next_https = slice.find("https://");
        let rel_start = match (next_http, next_https) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => {
                output.push_str(slice);
                break;
            }
        };

        if let Some(prefix) = slice.get(..rel_start) {
            output.push_str(prefix);
        }

        let url_start = cursor + rel_start;
        let url_tail = text.get(url_start..).unwrap_or("");
        let rel_end = url_tail.find(is_url_terminator).unwrap_or(url_tail.len());

        if let Some(raw_url) = url_tail.get(..rel_end) {
            output.push_str(&redact_sensitive_url(raw_url));
        }

        cursor = url_start + rel_end;
    }

    output
}

fn is_sensitive_query_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase();
    SENSITIVE_QUERY_KEYS.contains(&normalized.as_str())
}

fn is_url_terminator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}'
        )
}

fn redact_invalid_url_fallback(raw_url: &str) -> String {
    let (before_fragment, fragment) = match raw_url.split_once('#') {
        Some((prefix, frag)) => (prefix, Some(frag)),
        None => (raw_url, None),
    };

    let (base, query) = match before_fragment.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (before_fragment, None),
    };

    let redacted_base = strip_userinfo_fallback(base);
    let mut result = match query {
        Some(q) => {
            let redacted_q = q
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((k, v)) => {
                        if is_sensitive_query_key(k) {
                            format!("{k}=[REDACTED]")
                        } else {
                            format!("{k}={v}")
                        }
                    }
                    None => pair.to_string(),
                })
                .collect::<Vec<String>>()
                .join("&");
            format!("{redacted_base}?{redacted_q}")
        }
        None => redacted_base,
    };

    if let Some(frag) = fragment {
        result.push('#');
        result.push_str(frag);
    }

    result
}

fn strip_userinfo_fallback(base: &str) -> String {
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

fn map_ureq_error(url: &str, err: &ureq::Error) -> PlaybackError {
    let recoverable = !matches!(
        err,
        ureq::Error::BadUri(_) | ureq::Error::InvalidProxyUrl | ureq::Error::Protocol(_)
    );
    let redacted_url = redact_sensitive_url(url);
    let redacted_err = redact_urls_in_text(&err.to_string());
    PlaybackError::NetworkUnavailable {
        detail: format!("request to {redacted_url} failed: {redacted_err}"),
        recoverable,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};
    use std::thread;

    use super::*;

    fn spawn_single_response_server(
        status_line: &str,
        extra_headers: &[(&str, &str)],
        body: &str,
        delay: Option<Duration>,
    ) -> (SocketAddr, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let addr = listener.local_addr().expect("local addr");
        let status_line = status_line.to_string();
        let extra_headers: Vec<(String, String)> = extra_headers
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let body = body.to_string();

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept client");
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];

            let header_end = loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break buf.len();
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };

            let header_text = String::from_utf8_lossy(&buf[..header_end]);
            let content_len: usize = header_text
                .lines()
                .find_map(|line| {
                    let (name, val) = line.split_once(':')?;
                    if name.trim().eq_ignore_ascii_case("content-length") {
                        val.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);

            while buf.len() < header_end + content_len {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }

            let raw_req = String::from_utf8_lossy(&buf).into_owned();

            if let Some(wait) = delay {
                thread::sleep(wait);
            }

            let mut response = format!(
                "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in extra_headers {
                response.push_str(&format!("{k}: {v}\r\n"));
            }
            response.push_str("\r\n");
            response.push_str(&body);

            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            raw_req
        });

        (addr, handle)
    }

    #[test]
    fn get_with_custom_headers_returns_200_headers_and_body() {
        let (addr, handle) = spawn_single_response_server(
            "HTTP/1.1 200 OK",
            &[
                ("Content-Type", "text/plain"),
                ("X-Server", "flumusic-test"),
            ],
            "hello world",
            None,
        );
        let client = RustlsHttpClient::new();
        let req = HttpRequest::get(format!("http://{addr}/hello?q=1"))
            .with_header("X-Custom", "abc123")
            .with_header("User-Agent", "FlumusicTest/1.0");

        let resp = client.send(&req).expect("GET succeeds");
        let captured_req = handle.join().expect("server thread");

        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "hello world");
        assert_eq!(resp.header("content-type"), Some("text/plain"));
        assert_eq!(resp.header("x-server"), Some("flumusic-test"));
        assert!(captured_req.contains("GET /hello?q=1 HTTP/1.1"));
        assert!(captured_req
            .to_ascii_lowercase()
            .contains("x-custom: abc123"));
        assert!(captured_req
            .to_ascii_lowercase()
            .contains("user-agent: flumusictest/1.0"));
    }

    #[test]
    fn post_with_json_body_and_headers_sends_payload() {
        let (addr, handle) = spawn_single_response_server(
            "HTTP/1.1 200 OK",
            &[("Content-Type", "application/json")],
            r#"{"ok":true}"#,
            None,
        );
        let client = RustlsHttpClient::new();
        let req = HttpRequest::post(format!("http://{addr}/api/player"), r#"{"videoId":"abc"}"#)
            .with_header("Content-Type", "application/json");

        let resp = client.send(&req).expect("POST succeeds");
        let captured_req = handle.join().expect("server thread");

        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, r#"{"ok":true}"#);
        assert!(captured_req.starts_with("POST /api/player HTTP/1.1"));
        assert!(captured_req.contains(r#"{"videoId":"abc"}"#));
    }

    #[test]
    fn non_2xx_statuses_are_returned_as_ok_http_response() {
        let (addr_403, handle_403) =
            spawn_single_response_server("HTTP/1.1 403 Forbidden", &[], "forbidden", None);
        let client = RustlsHttpClient::new();
        let resp_403 = client
            .get(&HttpRequest::get(format!("http://{addr_403}/stream")))
            .expect("403 should be Ok(HttpResponse)");
        let _ = handle_403.join();
        assert_eq!(resp_403.status, 403);
        assert_eq!(resp_403.body, "forbidden");

        let (addr_429, handle_429) = spawn_single_response_server(
            "HTTP/1.1 429 Too Many Requests",
            &[("Retry-After", "42")],
            "slow down",
            None,
        );
        let resp_429 = client
            .get(&HttpRequest::get(format!("http://{addr_429}/rate")))
            .expect("429 should be Ok(HttpResponse)");
        let _ = handle_429.join();
        assert_eq!(resp_429.status, 429);
        assert_eq!(resp_429.header("retry-after"), Some("42"));
        assert_eq!(resp_429.body, "slow down");
    }

    #[test]
    fn force_ipv4_request_succeeds_against_local_server() {
        let (addr, handle) = spawn_single_response_server("HTTP/1.1 200 OK", &[], "ipv4-ok", None);
        let client = RustlsHttpClient::new();
        let req = HttpRequest::get(format!("http://{addr}/v4")).with_ip_mode(IpMode::ForceIpv4);

        let resp = client.send(&req).expect("ForceIpv4 request succeeds");
        let _ = handle.join();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "ipv4-ok");
    }

    #[test]
    fn connection_failure_and_timeout_map_to_network_unavailable_with_redacted_url() {
        // Reserve and immediately drop a listener to obtain an unused local port.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let closed_addr = listener.local_addr().expect("local addr");
        drop(listener);

        let client = RustlsHttpClient::new();
        let sensitive_url =
            format!("https://user:pass@{closed_addr}/videoplayback?sig=topsecret&id=123&pot=abc");
        let err = client
            .get(&HttpRequest::get(sensitive_url).with_timeouts(500, 500))
            .expect_err("closed port must fail");

        match err {
            PlaybackError::NetworkUnavailable {
                detail,
                recoverable,
            } => {
                assert!(recoverable);
                assert!(!detail.contains("topsecret"));
                assert!(!detail.contains("user:pass"));
                assert!(!detail.contains("abc"));
                assert!(detail.contains("[REDACTED]"));
                assert!(detail.contains("id=123"));
            }
            other => panic!("expected NetworkUnavailable, got {other:?}"),
        }

        // Read timeout test
        let (slow_addr, slow_handle) = spawn_single_response_server(
            "HTTP/1.1 200 OK",
            &[],
            "late",
            Some(Duration::from_millis(250)),
        );
        let timeout_req = HttpRequest::get(format!("http://{slow_addr}/slow?token=secret_tok"))
            .with_timeouts(500, 50);
        let timeout_err = client.get(&timeout_req).expect_err("should time out");
        let _ = slow_handle.join();

        match timeout_err {
            PlaybackError::NetworkUnavailable { detail, .. } => {
                assert!(!detail.contains("secret_tok"));
                assert!(detail.contains("token=[REDACTED]"));
            }
            other => panic!("expected NetworkUnavailable, got {other:?}"),
        }
    }

    #[test]
    fn filter_ipv4_addrs_handles_mixed_v6_only_and_empty() {
        let v4_a = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 80);
        let v4_b = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)), 443);
        let v6_a = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 80);

        assert_eq!(filter_ipv4_addrs([v6_a, v4_a, v4_b]), vec![v4_a, v4_b]);
        assert!(filter_ipv4_addrs([v6_a]).is_empty());
        assert!(filter_ipv4_addrs(Vec::<SocketAddr>::new()).is_empty());
    }

    #[test]
    fn redact_sensitive_url_masks_secrets_and_userinfo_and_preserves_safe_params() {
        let raw = "https://alice:s3cr3t@music.example.com/stream?id=xyz&SIG=abc123&po_token=p1&n=nval&mime=audio%2Fwebm&API_KEY=k9&visitor_data=vd1&visitorData=vd2&X-Goog-Visitor-Id=vd3";
        let redacted = redact_sensitive_url(raw);

        assert!(!redacted.contains("alice"));
        assert!(!redacted.contains("s3cr3t"));
        assert!(!redacted.contains("abc123"));
        assert!(!redacted.contains("p1"));
        assert!(!redacted.contains("nval"));
        assert!(!redacted.contains("k9"));
        assert!(!redacted.contains("vd1"));
        assert!(!redacted.contains("vd2"));
        assert!(!redacted.contains("vd3"));
        assert!(redacted.contains("id=xyz"));
        assert!(redacted.contains("SIG=[REDACTED]"));
        assert!(redacted.contains("po_token=[REDACTED]"));
        assert!(redacted.contains("n=[REDACTED]"));
        assert!(redacted.contains("API_KEY=[REDACTED]"));
        assert!(redacted.contains("visitor_data=[REDACTED]"));
        assert!(redacted.contains("visitorData=[REDACTED]"));
        assert!(redacted.contains("X-Goog-Visitor-Id=[REDACTED]"));
        assert!(redacted.contains("mime=audio%2Fwebm"));

        let invalid = "not_a_valid_url://user:pw@host/path?token=sec&keep=yes#frag";
        let redacted_invalid = redact_sensitive_url(invalid);
        assert!(!redacted_invalid.contains("pw"));
        assert!(!redacted_invalid.contains("sec"));
        assert!(redacted_invalid.contains("token=[REDACTED]"));
        assert!(redacted_invalid.contains("keep=yes"));
        assert!(redacted_invalid.ends_with("#frag"));
    }

    #[test]
    fn redact_urls_in_text_redacts_all_embedded_urls() {
        let msg = "failed fetching https://u:p@example.com/a?sig=111&v=2 and http://example.org/b?access_token=222";
        let redacted = redact_urls_in_text(msg);

        assert!(!redacted.contains("111"));
        assert!(!redacted.contains("222"));
        assert!(!redacted.contains("u:p@"));
        assert!(redacted.contains("sig=[REDACTED]"));
        assert!(redacted.contains("v=2"));
        assert!(redacted.contains("access_token=[REDACTED]"));
        assert_eq!(
            redact_urls_in_text("plain error without urls"),
            "plain error without urls"
        );
    }

    #[test]
    fn get_bytes_returns_raw_binary_payload_and_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let addr = listener.local_addr().expect("local addr");
        let binary_body: Vec<u8> = vec![0x00, 0xFF, 0x42, 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A];
        let expected = binary_body.clone();

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept client");
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let mut resp = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-8/100\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                binary_body.len()
            )
            .into_bytes();
            resp.extend_from_slice(&binary_body);
            let _ = stream.write_all(&resp);
            let _ = stream.flush();
        });

        let client = RustlsHttpClient::new();
        let req =
            HttpRequest::get(format!("http://{addr}/chunk")).with_header("Range", "bytes=0-8");
        let resp = client.get_bytes(&req).expect("get_bytes succeeds");
        handle.join().expect("server thread");

        assert_eq!(resp.status, 206);
        assert_eq!(resp.header("content-range"), Some("bytes 0-8/100"));
        assert_eq!(resp.body, expected);
    }

    #[test]
    fn reuses_keep_alive_connection_across_sequential_requests_for_auto_and_ipv4() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        fn read_one_http_request(stream: &mut std::net::TcpStream) -> Option<String> {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 512];
            loop {
                let n = stream.read(&mut chunk).ok()?;
                if n == 0 {
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Some(String::from_utf8_lossy(&buf).into_owned())
        }

        for ip_mode in [IpMode::Auto, IpMode::ForceIpv4] {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
            let addr = listener.local_addr().expect("local addr");
            let accept_count = Arc::new(AtomicUsize::new(0));
            let accept_count_srv = Arc::clone(&accept_count);

            let handle = thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept first keep-alive conn");
                accept_count_srv.fetch_add(1, Ordering::SeqCst);

                let req1 = read_one_http_request(&mut stream).expect("read req1");
                let resp1 = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/8\r\nContent-Length: 4\r\n\r\nabcd";
                stream.write_all(resp1.as_bytes()).expect("write resp1");
                stream.flush().expect("flush resp1");

                let req2 = read_one_http_request(&mut stream).expect("read req2 on same socket");
                let resp2 = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-7/8\r\nContent-Length: 4\r\nConnection: close\r\n\r\nefgh";
                stream.write_all(resp2.as_bytes()).expect("write resp2");
                stream.flush().expect("flush resp2");

                (req1, req2)
            });

            let client = RustlsHttpClient::default().clone();
            let _debug = format!("{client:?}");

            let r1 = client
                .get_bytes(
                    &HttpRequest::get(format!("http://{addr}/part1"))
                        .with_ip_mode(ip_mode)
                        .with_header("Range", "bytes=0-3"),
                )
                .expect("first keep-alive request succeeds");
            let r2 = client
                .get_bytes(
                    &HttpRequest::get(format!("http://{addr}/part2"))
                        .with_ip_mode(ip_mode)
                        .with_header("Range", "bytes=4-7"),
                )
                .expect("second keep-alive request reuses same TCP connection");

            let (req1, req2) = handle.join().expect("server thread");
            assert_eq!(accept_count.load(Ordering::SeqCst), 1);
            assert_eq!(r1.body, b"abcd");
            assert_eq!(r2.body, b"efgh");
            assert!(req1.starts_with("GET /part1 HTTP/1.1"));
            assert!(req2.starts_with("GET /part2 HTTP/1.1"));
        }
    }

    #[test]
    fn patch2_custom_timeouts_reuse_keep_alive_connection_pool() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        fn read_one_http_request(stream: &mut std::net::TcpStream) -> Option<String> {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 512];
            loop {
                let n = stream.read(&mut chunk).ok()?;
                if n == 0 {
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Some(String::from_utf8_lossy(&buf).into_owned())
        }

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");
        let accept_count = Arc::new(AtomicUsize::new(0));
        let accept_count_srv = Arc::clone(&accept_count);

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept first keep-alive conn");
            let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
            accept_count_srv.fetch_add(1, Ordering::SeqCst);

            let req1 = read_one_http_request(&mut stream).expect("read req1");
            let resp1 = "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\none";
            stream.write_all(resp1.as_bytes()).expect("write resp1");
            stream.flush().expect("flush resp1");

            let req2 = read_one_http_request(&mut stream);
            if req2.is_some() {
                let resp2 = "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\ntwo";
                let _ = stream.write_all(resp2.as_bytes());
                let _ = stream.flush();
            } else {
                // Accept fallback second socket so client doesn't block forever when pool is broken.
                if let Ok((mut s2, _)) = listener.accept() {
                    accept_count_srv.fetch_add(1, Ordering::SeqCst);
                    let _ = read_one_http_request(&mut s2);
                    let resp2 =
                        "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\ntwo";
                    let _ = s2.write_all(resp2.as_bytes());
                    let _ = s2.flush();
                }
            }
            (req1, req2)
        });

        let client = RustlsHttpClient::new();
        let r1 = client
            .get(&HttpRequest::get(format!("http://{addr}/search")).with_timeouts(3_500, 4_000))
            .expect("first custom-timeout request succeeds");
        let r2 = client
            .get(&HttpRequest::get(format!("http://{addr}/home")).with_timeouts(2_500, 4_500))
            .expect("second custom-timeout request succeeds");

        let (req1, req2) = handle.join().expect("server thread");
        assert_eq!(r1.body, "one");
        assert_eq!(r2.body, "two");
        assert!(req1.starts_with("GET /search HTTP/1.1"));
        assert!(
            req2.is_some(),
            "second request with custom timeout MUST reuse pooled keep-alive socket"
        );
        assert_eq!(accept_count.load(Ordering::SeqCst), 1);
    }
}
