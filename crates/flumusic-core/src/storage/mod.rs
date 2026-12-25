pub mod sqlite;

use crate::domain::{LyricsLine, LyricsSource, PlaybackError, Playlist, Track, TrackId};

pub use sqlite::SqliteMetadataStore;

/// Lyrics cache time-to-live: 30 days in milliseconds (`30 * 24 * 60 * 60 * 1000`).
pub const LYRICS_CACHE_TTL_MS: u64 = 2_592_000_000;

/// Persistence and synchronization contract for user library metadata and lyrics cache.
///
/// Uses exclusively canonical domain types from `SPEC-CONTRACT-01`.
pub trait MetadataSyncProvider: Send + Sync {
    // Favorites
    fn add_favorite(&self, track: &Track, added_at_epoch_ms: u64) -> Result<(), PlaybackError>;
    fn remove_favorite(&self, track_id: &TrackId) -> Result<bool, PlaybackError>;
    fn list_favorites(&self) -> Result<Vec<Track>, PlaybackError>;
    fn is_favorite(&self, track_id: &TrackId) -> Result<bool, PlaybackError>;

    // Local playlists
    fn create_playlist(
        &self,
        id: &str,
        name: &str,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError>;
    fn rename_playlist(
        &self,
        playlist_id: &str,
        new_name: &str,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError>;
    fn delete_playlist(&self, playlist_id: &str) -> Result<bool, PlaybackError>;
    fn add_track_to_playlist(
        &self,
        playlist_id: &str,
        track: &Track,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError>;
    fn remove_track_from_playlist(
        &self,
        playlist_id: &str,
        track_id: &TrackId,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError>;
    fn reorder_playlist_tracks(
        &self,
        playlist_id: &str,
        ordered_track_ids: &[TrackId],
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError>;
    fn list_playlists(&self) -> Result<Vec<Playlist>, PlaybackError>;

    // Playback history
    fn record_playback(&self, track: &Track, played_at_epoch_ms: u64) -> Result<(), PlaybackError>;
    fn list_recent_history(&self, limit: usize) -> Result<Vec<(Track, u64)>, PlaybackError>;

    // Lyrics cache (30-day TTL = 2_592_000_000 ms)
    fn save_lyrics_cache(
        &self,
        track_id: &TrackId,
        source: LyricsSource,
        lines: &[LyricsLine],
        cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError>;
    fn load_lyrics_cache(
        &self,
        track_id: &TrackId,
        now_epoch_ms: u64,
    ) -> Result<Option<(Vec<LyricsLine>, LyricsSource)>, PlaybackError>;
    fn clear_expired_lyrics_cache(&self, now_epoch_ms: u64) -> Result<u64, PlaybackError>;
}
