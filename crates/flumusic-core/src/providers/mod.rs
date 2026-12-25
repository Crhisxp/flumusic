pub mod http;
#[cfg(feature = "http-client")]
pub mod http_client;
pub mod lyrics;
pub mod youtube;

pub use http::{
    HttpBytesResponse, HttpClient, HttpMethod, HttpRequest, HttpResponse, IpMode,
    DEFAULT_CONNECT_TIMEOUT_MS, DEFAULT_READ_TIMEOUT_MS,
};
#[cfg(feature = "http-client")]
pub use http_client::{
    filter_ipv4_addrs, redact_sensitive_url, redact_urls_in_text, RustlsHttpClient,
};
pub use lyrics::{
    is_duration_within_tolerance, normalize_artist, normalize_title, parse_lrc,
    CompositeLyricsProvider, LrclibProvider, LyricsProvider, DURATION_TOLERANCE_MS,
    LRCLIB_BASE_URL, LRCLIB_USER_AGENT,
};
pub use youtube::{
    backoff_delay_ms, build_innertube_request, build_player_payload, build_search_payload,
    clamp_jitter, extract_expire_epoch_ms, is_stream_usable, is_transient_status,
    parse_player_response, parse_retry_after_ms, parse_search_response, rate_limited_error,
    retry_with_backoff, send_with_backoff, AudioSourceProvider, Clock, DefaultJitter,
    InnerTubeClient, JitterStrategy, PoTokenProvider, ResolutionLimiter, ResolutionPermit, Sleeper,
    StdSleeper, SystemClock, YouTubeAudioSourceProvider, BACKOFF_BASE_MS, INNERTUBE_BASE_URL,
    INNERTUBE_CASCADE, INNERTUBE_PLAYER_PATH, INNERTUBE_SEARCH_PATH, JITTER_PERCENT,
    MAX_CONCURRENT_RESOLUTIONS, MAX_RETRY_ATTEMPTS, STREAM_EXPIRY_MARGIN_MS,
};
