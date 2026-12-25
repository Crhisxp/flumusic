pub mod http;
pub mod lyrics;

pub use http::{HttpClient, HttpRequest, HttpResponse};
pub use lyrics::{
    is_duration_within_tolerance, normalize_artist, normalize_title, parse_lrc,
    CompositeLyricsProvider, LrclibProvider, LyricsProvider, DURATION_TOLERANCE_MS,
    LRCLIB_BASE_URL, LRCLIB_USER_AGENT,
};
