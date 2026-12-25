pub mod client;
pub mod innertube;
pub mod resilience;

use crate::domain::{PlaybackError, ProviderId, SearchResult, StreamSource, TrackId};

pub use client::YouTubeAudioSourceProvider;
pub use innertube::{
    build_innertube_request, build_player_payload, build_search_payload, extract_expire_epoch_ms,
    parse_player_response, parse_search_response, InnerTubeClient, INNERTUBE_BASE_URL,
    INNERTUBE_CASCADE, INNERTUBE_PLAYER_PATH, INNERTUBE_SEARCH_PATH,
};
pub use resilience::{
    backoff_delay_ms, clamp_jitter, is_stream_usable, is_transient_status, parse_retry_after_ms,
    rate_limited_error, retry_with_backoff, send_with_backoff, Clock, DefaultJitter,
    JitterStrategy, ResolutionLimiter, ResolutionPermit, Sleeper, StdSleeper, SystemClock,
    BACKOFF_BASE_MS, JITTER_PERCENT, MAX_CONCURRENT_RESOLUTIONS, MAX_RETRY_ATTEMPTS,
    STREAM_EXPIRY_MARGIN_MS,
};

/// Provider abstraction for searching tracks and resolving playable `StreamSource`s.
pub trait AudioSourceProvider: Send + Sync {
    fn provider_id(&self) -> ProviderId;
    fn search(&self, query: &str) -> Result<SearchResult, PlaybackError>;
    fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError>;
}

/// Optional proof-of-origin token provider injected into InnerTube Web requests.
pub trait PoTokenProvider: Send + Sync {
    fn fetch_po_token(&self, video_id: &str) -> Result<Option<String>, PlaybackError>;
}
