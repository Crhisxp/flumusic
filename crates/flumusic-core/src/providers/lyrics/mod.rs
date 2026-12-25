pub mod composite;
pub mod lrc;
pub mod lrclib;
pub mod normalize;

use crate::domain::{LyricsLine, LyricsSource, PlaybackError, Track};

pub use composite::CompositeLyricsProvider;
pub use lrc::parse_lrc;
pub use lrclib::{LrclibProvider, LRCLIB_BASE_URL, LRCLIB_USER_AGENT};
pub use normalize::{
    is_duration_within_tolerance, normalize_artist, normalize_title, DURATION_TOLERANCE_MS,
};

/// Contract for fetching synchronized lyrics for a canonical `Track`.
pub trait LyricsProvider: Send + Sync {
    fn fetch_lyrics(&self, track: &Track)
        -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError>;
}
