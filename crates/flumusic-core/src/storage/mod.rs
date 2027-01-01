pub mod sqlite;

use crate::audio::EqProfile;
use crate::domain::{
    AppPreferences, AudioQueue, CacheClearScope, DownloadedTrackInfo, LyricsLine, LyricsPayload,
    LyricsSource, PlaybackError, Playlist, QueueSnapshot, StorageStats, Track, TrackId,
};

pub use sqlite::SqliteMetadataStore;

/// Lyrics cache time-to-live: 30 days in milliseconds (`30 * 24 * 60 * 60 * 1000`).
pub const LYRICS_CACHE_TTL_MS: u64 = 2_592_000_000;

/// Lyrics translation/romanization cache time-to-live: 28 days in milliseconds.
pub const LYRICS_TRANSLATION_CACHE_TTL_MS: u64 = 28 * 24 * 60 * 60 * 1_000;

/// Negative lyrics cache time-to-live: 7 days in milliseconds (`7 * 24 * 60 * 60 * 1000`).
pub const LYRICS_NEGATIVE_CACHE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1_000;

/// Artwork cache time-to-live: 30 days in milliseconds (`30 * 24 * 60 * 60 * 1000`).
pub const ARTWORK_CACHE_TTL_MS: u64 = 2_592_000_000;

/// Negative artwork cache time-to-live: 7 days in milliseconds (`7 * 24 * 60 * 60 * 1000`).
pub const ARTWORK_NEGATIVE_CACHE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1_000;

/// Minimum user-configurable lyrics synchronization offset in milliseconds.
pub const LYRICS_OFFSET_MIN_MS: i32 = -1_500;

/// Maximum user-configurable lyrics synchronization offset in milliseconds.
pub const LYRICS_OFFSET_MAX_MS: i32 = 1_500;

/// Clamps a lyrics synchronization offset to `[LYRICS_OFFSET_MIN_MS, LYRICS_OFFSET_MAX_MS]`.
pub fn clamp_lyrics_offset_ms(offset_ms: i32) -> i32 {
    offset_ms.clamp(LYRICS_OFFSET_MIN_MS, LYRICS_OFFSET_MAX_MS)
}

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

    // Canonical lyrics cache (30-day TTL positive, 7-day TTL negative) and offset settings
    fn save_canonical_lyrics_cache(
        &self,
        _canonical_key: &str,
        _payload: &LyricsPayload,
        _cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn load_canonical_lyrics_cache(
        &self,
        _canonical_key: &str,
        _now_epoch_ms: u64,
    ) -> Result<Option<LyricsPayload>, PlaybackError> {
        Ok(None)
    }
    fn get_lyrics_offset_ms(&self) -> Result<i32, PlaybackError> {
        Ok(0)
    }
    fn set_lyrics_offset_ms(&self, offset_ms: i32) -> Result<i32, PlaybackError> {
        Ok(clamp_lyrics_offset_ms(offset_ms))
    }

    // Album/single artwork cache (30-day TTL positive, 7-day TTL negative)
    fn save_artwork_cache(
        &self,
        _canonical_key: &str,
        _artwork_url: Option<&str>,
        _cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn load_artwork_cache(
        &self,
        _canonical_key: &str,
        _now_epoch_ms: u64,
    ) -> Result<Option<Option<String>>, PlaybackError> {
        Ok(None)
    }

    // Optional YouTube Music session cookies (app-private storage; never logged)
    fn save_youtube_auth_cookies(&self, _cookie_header: &str) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn load_youtube_auth_cookies(&self) -> Result<Option<String>, PlaybackError> {
        Ok(None)
    }
    fn clear_youtube_auth_cookies(&self) -> Result<(), PlaybackError> {
        Ok(())
    }

    // Home feed offline/TTL cache
    fn save_home_feed_cache(
        &self,
        _cache_key: &str,
        _payload_json: &str,
        _cached_at_epoch_ms: u64,
        _ttl_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn load_home_feed_cache(
        &self,
        _cache_key: &str,
        _now_epoch_ms: u64,
    ) -> Result<Option<String>, PlaybackError> {
        Ok(None)
    }

    // Persisted application preferences (Patch 5 Settings contract)
    fn load_app_preferences(&self) -> Result<AppPreferences, PlaybackError> {
        Ok(AppPreferences::default())
    }
    fn save_app_preferences(
        &self,
        prefs: &AppPreferences,
    ) -> Result<AppPreferences, PlaybackError> {
        Ok(prefs.sanitized())
    }

    // Persistent playback queue + separated scalar position_ms
    fn save_queue_snapshot(
        &self,
        _queue: &AudioQueue,
        _position_ms: u64,
        _now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn update_queue_position_ms(
        &self,
        _position_ms: u64,
        _now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn load_queue_snapshot(&self) -> Result<Option<QueueSnapshot>, PlaybackError> {
        Ok(None)
    }

    // Storage stats and scoped cache clearing
    fn get_storage_stats(&self) -> Result<StorageStats, PlaybackError> {
        Ok(StorageStats {
            lyrics_entries: 0,
            artwork_entries: 0,
            home_feed_entries: 0,
            downloaded_tracks: 0,
            downloads_bytes: 0,
            database_bytes: 0,
        })
    }
    fn clear_cache(&self, _scope: CacheClearScope) -> Result<u64, PlaybackError> {
        Ok(0)
    }

    // Offline downloads + Smart Auto-Download metadata
    fn upsert_download(&self, _info: &DownloadedTrackInfo) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn get_download(
        &self,
        _track_id: &TrackId,
    ) -> Result<Option<DownloadedTrackInfo>, PlaybackError> {
        Ok(None)
    }
    fn list_downloads(&self) -> Result<Vec<DownloadedTrackInfo>, PlaybackError> {
        Ok(Vec::new())
    }
    fn delete_download(&self, _track_id: &TrackId) -> Result<Option<String>, PlaybackError> {
        Ok(None)
    }
    fn touch_download_last_played(
        &self,
        _track_id: &TrackId,
        _now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn list_most_played_tracks(&self, _limit: usize) -> Result<Vec<(Track, u64)>, PlaybackError> {
        Ok(Vec::new())
    }
    fn list_auto_downloads_lru(&self) -> Result<Vec<DownloadedTrackInfo>, PlaybackError> {
        Ok(Vec::new())
    }

    // Lyrics translation & romanization cache (28-day TTL)
    #[allow(clippy::too_many_arguments)]
    fn save_lyrics_translation_cache(
        &self,
        _canonical_key: &str,
        _mode: &str,
        _target_lang: &str,
        _lines_hash: &str,
        _lines_json: &str,
        _detected_lang: Option<&str>,
        _cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        Ok(())
    }
    fn load_lyrics_translation_cache(
        &self,
        _canonical_key: &str,
        _mode: &str,
        _target_lang: &str,
        _lines_hash: &str,
        _now_epoch_ms: u64,
    ) -> Result<Option<(String, Option<String>)>, PlaybackError> {
        Ok(None)
    }

    // Parametric EQ active state and saved/imported profiles
    fn load_active_eq_profile(&self) -> Result<Option<EqProfile>, PlaybackError> {
        Ok(None)
    }
    fn save_active_eq_profile(&self, profile: &EqProfile) -> Result<EqProfile, PlaybackError> {
        Ok(profile.sanitized())
    }
    fn list_eq_profiles(&self) -> Result<Vec<EqProfile>, PlaybackError> {
        Ok(Vec::new())
    }
    fn upsert_eq_profile(
        &self,
        profile: &EqProfile,
        _updated_at_epoch_ms: u64,
    ) -> Result<EqProfile, PlaybackError> {
        Ok(profile.sanitized())
    }
    fn delete_eq_profile(&self, _profile_id: &str) -> Result<bool, PlaybackError> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::ProviderId;

    use super::*;

    struct MinimalMetadataStore;

    fn dummy_playlist() -> Playlist {
        Playlist {
            id: "p".to_string(),
            name: "n".to_string(),
            track_ids: Vec::new(),
            created_at_epoch_ms: 0,
            updated_at_epoch_ms: 0,
        }
    }

    impl MetadataSyncProvider for MinimalMetadataStore {
        fn add_favorite(
            &self,
            _track: &Track,
            _added_at_epoch_ms: u64,
        ) -> Result<(), PlaybackError> {
            Ok(())
        }
        fn remove_favorite(&self, _track_id: &TrackId) -> Result<bool, PlaybackError> {
            Ok(false)
        }
        fn list_favorites(&self) -> Result<Vec<Track>, PlaybackError> {
            Ok(Vec::new())
        }
        fn is_favorite(&self, _track_id: &TrackId) -> Result<bool, PlaybackError> {
            Ok(false)
        }
        fn create_playlist(
            &self,
            _id: &str,
            _name: &str,
            _now_epoch_ms: u64,
        ) -> Result<Playlist, PlaybackError> {
            Ok(dummy_playlist())
        }
        fn rename_playlist(
            &self,
            _playlist_id: &str,
            _new_name: &str,
            _now_epoch_ms: u64,
        ) -> Result<Playlist, PlaybackError> {
            Ok(dummy_playlist())
        }
        fn delete_playlist(&self, _playlist_id: &str) -> Result<bool, PlaybackError> {
            Ok(false)
        }
        fn add_track_to_playlist(
            &self,
            _playlist_id: &str,
            _track: &Track,
            _now_epoch_ms: u64,
        ) -> Result<Playlist, PlaybackError> {
            Ok(dummy_playlist())
        }
        fn remove_track_from_playlist(
            &self,
            _playlist_id: &str,
            _track_id: &TrackId,
            _now_epoch_ms: u64,
        ) -> Result<Playlist, PlaybackError> {
            Ok(dummy_playlist())
        }
        fn reorder_playlist_tracks(
            &self,
            _playlist_id: &str,
            _ordered_track_ids: &[TrackId],
            _now_epoch_ms: u64,
        ) -> Result<Playlist, PlaybackError> {
            Ok(dummy_playlist())
        }
        fn list_playlists(&self) -> Result<Vec<Playlist>, PlaybackError> {
            Ok(Vec::new())
        }
        fn record_playback(
            &self,
            _track: &Track,
            _played_at_epoch_ms: u64,
        ) -> Result<(), PlaybackError> {
            Ok(())
        }
        fn list_recent_history(&self, _limit: usize) -> Result<Vec<(Track, u64)>, PlaybackError> {
            Ok(Vec::new())
        }
        fn save_lyrics_cache(
            &self,
            _track_id: &TrackId,
            _source: LyricsSource,
            _lines: &[LyricsLine],
            _cached_at_epoch_ms: u64,
        ) -> Result<(), PlaybackError> {
            Ok(())
        }
        fn load_lyrics_cache(
            &self,
            _track_id: &TrackId,
            _now_epoch_ms: u64,
        ) -> Result<Option<(Vec<LyricsLine>, LyricsSource)>, PlaybackError> {
            Ok(None)
        }
        fn clear_expired_lyrics_cache(&self, _now_epoch_ms: u64) -> Result<u64, PlaybackError> {
            Ok(0)
        }
    }

    #[test]
    fn clamp_and_default_trait_methods_work() {
        assert_eq!(clamp_lyrics_offset_ms(-5_000), LYRICS_OFFSET_MIN_MS);
        assert_eq!(clamp_lyrics_offset_ms(5_000), LYRICS_OFFSET_MAX_MS);
        assert_eq!(clamp_lyrics_offset_ms(250), 250);

        let store = MinimalMetadataStore;
        let track_id = TrackId {
            provider: ProviderId::YouTube,
            external_id: "x".to_string(),
        };
        let track = Track {
            id: track_id.clone(),
            title: "t".to_string(),
            artist: "a".to_string(),
            album: None,
            duration_ms: 1_000,
            artwork_url: None,
            explicit: false,
        };
        store.add_favorite(&track, 0).unwrap();
        assert!(!store.remove_favorite(&track_id).unwrap());
        assert!(store.list_favorites().unwrap().is_empty());
        assert!(!store.is_favorite(&track_id).unwrap());
        assert_eq!(store.create_playlist("p", "n", 0).unwrap().id, "p");
        assert_eq!(store.rename_playlist("p", "n", 0).unwrap().id, "p");
        assert!(!store.delete_playlist("p").unwrap());
        assert_eq!(store.add_track_to_playlist("p", &track, 0).unwrap().id, "p");
        assert_eq!(
            store
                .remove_track_from_playlist("p", &track_id, 0)
                .unwrap()
                .id,
            "p"
        );
        assert_eq!(
            store
                .reorder_playlist_tracks("p", std::slice::from_ref(&track_id), 0)
                .unwrap()
                .id,
            "p"
        );
        assert!(store.list_playlists().unwrap().is_empty());
        store.record_playback(&track, 0).unwrap();
        assert!(store.list_recent_history(5).unwrap().is_empty());
        store
            .save_lyrics_cache(&track_id, LyricsSource::None, &[], 0)
            .unwrap();
        assert!(store.load_lyrics_cache(&track_id, 0).unwrap().is_none());
        assert_eq!(store.clear_expired_lyrics_cache(0).unwrap(), 0);

        let payload = LyricsPayload {
            kind: crate::domain::LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        };
        store
            .save_canonical_lyrics_cache("k", &payload, 1_000)
            .unwrap();
        assert!(store
            .load_canonical_lyrics_cache("k", 2_000)
            .unwrap()
            .is_none());
        assert_eq!(store.get_lyrics_offset_ms().unwrap(), 0);
        assert_eq!(store.set_lyrics_offset_ms(-3_000).unwrap(), -1_500);
        store
            .save_artwork_cache("k", Some("https://example.com/art.jpg"), 1_000)
            .unwrap();
        assert!(store.load_artwork_cache("k", 2_000).unwrap().is_none());

        store
            .save_youtube_auth_cookies("SAPISID=abc; SID=def")
            .unwrap();
        assert!(store.load_youtube_auth_cookies().unwrap().is_none());
        store.clear_youtube_auth_cookies().unwrap();

        store
            .save_home_feed_cache("home:v1", "{}", 1_000, 60_000)
            .unwrap();
        assert!(store
            .load_home_feed_cache("home:v1", 2_000)
            .unwrap()
            .is_none());

        assert_eq!(
            store.load_app_preferences().unwrap(),
            AppPreferences::default()
        );
        let raw_prefs = AppPreferences {
            audio_cache_limit_mb: 1,
            smart_download_limit_mb: 99_999,
            lyrics_provider_order: Vec::new(),
            ..AppPreferences::default()
        };
        let saved_prefs = store.save_app_preferences(&raw_prefs).unwrap();
        assert_eq!(saved_prefs.audio_cache_limit_mb, 64);
        assert_eq!(saved_prefs.smart_download_limit_mb, 8_192);
        assert!(!saved_prefs.lyrics_provider_order.is_empty());

        store
            .save_queue_snapshot(&AudioQueue::new(), 1_234, 5_000)
            .unwrap();
        store.update_queue_position_ms(2_345, 6_000).unwrap();
        assert!(store.load_queue_snapshot().unwrap().is_none());

        let stats = store.get_storage_stats().unwrap();
        assert_eq!(stats.lyrics_entries, 0);
        assert_eq!(stats.artwork_entries, 0);
        assert_eq!(stats.home_feed_entries, 0);
        assert_eq!(stats.downloaded_tracks, 0);
        assert_eq!(stats.downloads_bytes, 0);
        assert_eq!(stats.database_bytes, 0);
        assert_eq!(store.clear_cache(CacheClearScope::All).unwrap(), 0);

        let dl_info = DownloadedTrackInfo {
            track: track.clone(),
            status: crate::domain::DownloadStatus::Downloaded,
            progress_percent: 100,
            file_path: Some("/tmp/x.m4a".to_string()),
            size_bytes: 1_024,
            is_auto_download: true,
            downloaded_at_epoch_ms: 1_000,
            last_played_at_epoch_ms: 2_000,
        };
        store.upsert_download(&dl_info).unwrap();
        assert!(store.get_download(&track_id).unwrap().is_none());
        assert!(store.list_downloads().unwrap().is_empty());
        assert!(store.delete_download(&track_id).unwrap().is_none());
        store.touch_download_last_played(&track_id, 9_000).unwrap();
        assert!(store.list_most_played_tracks(5).unwrap().is_empty());
        assert!(store.list_auto_downloads_lru().unwrap().is_empty());
        store
            .save_lyrics_translation_cache("k", "translate", "es", "h1", "[]", Some("en"), 1_000)
            .unwrap();
        assert!(store
            .load_lyrics_translation_cache("k", "translate", "es", "h1", 2_000)
            .unwrap()
            .is_none());

        assert!(store.load_active_eq_profile().unwrap().is_none());
        let eq = EqProfile::flat();
        assert_eq!(store.save_active_eq_profile(&eq).unwrap(), eq);
        assert!(store.list_eq_profiles().unwrap().is_empty());
        assert_eq!(store.upsert_eq_profile(&eq, 1_000).unwrap(), eq);
        assert!(!store.delete_eq_profile("custom").unwrap());
    }
}
