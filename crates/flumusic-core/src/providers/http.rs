use crate::domain::PlaybackError;

/// Default connection timeout in milliseconds (`ADR-003` §5.2).
pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 8_000;

/// Default read timeout in milliseconds (`ADR-003` §5.2).
pub const DEFAULT_READ_TIMEOUT_MS: u64 = 12_000;

/// IP selection strategy for outgoing HTTP requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IpMode {
    #[default]
    Auto,
    ForceIpv4,
}

/// Supported HTTP methods for provider transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

/// Outgoing HTTP request descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub ip_mode: IpMode,
    pub connect_timeout_ms: u64,
    pub read_timeout_ms: u64,
}

impl HttpRequest {
    /// Creates an HTTP GET request with default timeouts and `IpMode::Auto`.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            ip_mode: IpMode::Auto,
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            read_timeout_ms: DEFAULT_READ_TIMEOUT_MS,
        }
    }

    /// Creates an HTTP POST request with a payload, default timeouts, and `IpMode::Auto`.
    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Some(body.into()),
            ip_mode: IpMode::Auto,
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            read_timeout_ms: DEFAULT_READ_TIMEOUT_MS,
        }
    }

    /// Appends a header pair to the request.
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Overrides the IP selection strategy for the request.
    pub fn with_ip_mode(mut self, ip_mode: IpMode) -> Self {
        self.ip_mode = ip_mode;
        self
    }

    /// Overrides connection and read timeouts (clamped to at least 1 ms).
    pub fn with_timeouts(mut self, connect_timeout_ms: u64, read_timeout_ms: u64) -> Self {
        self.connect_timeout_ms = connect_timeout_ms.max(1);
        self.read_timeout_ms = read_timeout_ms.max(1);
        self
    }
}

/// Incoming HTTP response payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponse {
    /// Looks up the first header matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Incoming binary HTTP response payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpBytesResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpBytesResponse {
    /// Looks up the first header matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Synchronous HTTP transport abstraction for providers.
pub trait HttpClient: Send + Sync {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError>;

    fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
        let resp = self.get(request)?;
        Ok(HttpBytesResponse {
            status: resp.status,
            headers: resp.headers,
            body: resp.body.into_bytes(),
        })
    }

    fn post(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        Err(PlaybackError::NetworkUnavailable {
            detail: "HTTP POST is not supported by this client".to_string(),
            recoverable: false,
        })
    }

    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        match request.method {
            HttpMethod::Get => self.get(request),
            HttpMethod::Post => self.post(request),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GetOnlyClient;

    impl HttpClient for GetOnlyClient {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: "ok".to_string(),
            })
        }
    }

    #[test]
    fn header_lookup_is_case_insensitive() {
        let response = HttpResponse {
            status: 429,
            headers: vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("Retry-After".to_string(), "45".to_string()),
            ],
            body: String::new(),
        };

        assert_eq!(response.header("retry-after"), Some("45"));
        assert_eq!(response.header("RETRY-AFTER"), Some("45"));
        assert_eq!(response.header("Content-Type"), Some("application/json"));
        assert_eq!(response.header("X-Missing"), None);
    }

    #[test]
    fn request_builders_set_defaults_and_overrides() {
        let get_req = HttpRequest::get("https://example.com/a")
            .with_header("User-Agent", "Flumusic")
            .with_ip_mode(IpMode::ForceIpv4)
            .with_timeouts(0, 5_000);

        assert_eq!(get_req.method, HttpMethod::Get);
        assert_eq!(get_req.url, "https://example.com/a");
        assert_eq!(get_req.body, None);
        assert_eq!(get_req.ip_mode, IpMode::ForceIpv4);
        assert_eq!(get_req.connect_timeout_ms, 1);
        assert_eq!(get_req.read_timeout_ms, 5_000);
        assert_eq!(
            get_req.headers,
            vec![("User-Agent".to_string(), "Flumusic".to_string())]
        );

        let post_req = HttpRequest::post("https://example.com/b", "{\"k\":1}");
        assert_eq!(post_req.method, HttpMethod::Post);
        assert_eq!(post_req.body.as_deref(), Some("{\"k\":1}"));
        assert_eq!(post_req.ip_mode, IpMode::default());
        assert_eq!(post_req.ip_mode, IpMode::Auto);
        assert_eq!(post_req.connect_timeout_ms, DEFAULT_CONNECT_TIMEOUT_MS);
        assert_eq!(post_req.read_timeout_ms, DEFAULT_READ_TIMEOUT_MS);
    }

    #[test]
    fn send_dispatches_get_and_default_post_errors() {
        let client = GetOnlyClient;

        let get_res = client
            .send(&HttpRequest::get("https://example.com"))
            .unwrap();
        assert_eq!(get_res.status, 200);
        assert_eq!(get_res.body, "ok");

        let post_err = client
            .send(&HttpRequest::post("https://example.com", "{}"))
            .unwrap_err();
        assert!(matches!(
            post_err,
            PlaybackError::NetworkUnavailable {
                recoverable: false,
                ..
            }
        ));
    }

    #[test]
    fn default_get_bytes_falls_back_to_get_and_supports_header_lookup() {
        let client = GetOnlyClient;
        let bytes_resp = client
            .get_bytes(&HttpRequest::get("https://example.com"))
            .unwrap();
        assert_eq!(bytes_resp.status, 200);
        assert_eq!(bytes_resp.body, b"ok");
        assert_eq!(bytes_resp.header("X-Missing"), None);

        let with_headers = HttpBytesResponse {
            status: 206,
            headers: vec![("Content-Range".to_string(), "bytes 0-1/10".to_string())],
            body: vec![1, 2],
        };
        assert_eq!(with_headers.header("content-range"), Some("bytes 0-1/10"));
    }
}
