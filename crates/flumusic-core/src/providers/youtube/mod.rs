pub mod album;
pub mod artist;
pub mod auth;
pub mod client;
pub mod genres;
pub mod home;
pub mod innertube;
pub mod music_search;
pub mod radio;
pub mod resilience;

use crate::domain::{PlaybackError, ProviderId, SearchResult, StreamSource, Track, TrackId};

pub use album::{
    build_album_browse_payload, parse_album_browse_response, AlbumDetailResolver,
    DEFAULT_ALBUM_CACHE_TTL_MS, DEFAULT_ALBUM_TIMEOUT_MS, MAX_ALBUM_CACHE_ENTRIES,
};
pub use artist::{
    build_artist_browse_payload, build_artist_search_payload, parse_artist_browse_response,
    parse_artist_search_browse_id, ArtistDetailResolver, ARTIST_SEARCH_PARAMS,
    DEFAULT_ARTIST_TIMEOUT_MS,
};
pub use auth::{
    compute_sapisidhash, sha1_hex, signed_out_auth_status, YouTubeAuthSession, YOUTUBE_MUSIC_ORIGIN,
};

pub use client::{
    YouTubeAudioSourceProvider, YouTubeSessionConfig, DEFAULT_CLIENT_BLACKLIST_TTL_MS,
    MAX_STREAM_CACHE_ENTRIES,
};
pub use genres::{
    build_genre_category_payload, build_moods_and_genres_payload, parse_genre_category_response,
    parse_moods_and_genres_response, resolve_genre_params, MusicGenresResolver,
    DEFAULT_GENRES_CACHE_TTL_MS, DEFAULT_GENRES_TIMEOUT_MS, MAX_GENRE_CACHE_ENTRIES,
    MOODS_AND_GENRES_BROWSE_ID, MOODS_AND_GENRES_CATEGORY_BROWSE_ID,
};
pub use home::{
    build_home_browse_payload, normalize_country_code, parse_home_browse_response,
    HomeFeedResolver, ParsedBrowseHome, CHARTS_BROWSE_ID, DEFAULT_HOME_COUNTRY_CODE,
    DEFAULT_HOME_MEMORY_TTL_MS, DEFAULT_HOME_SQLITE_TTL_MS, DEFAULT_HOME_TIMEOUT_MS,
    HOME_BROWSE_ID, LIKED_PLAYLISTS_BROWSE_ID,
};
pub use innertube::{
    build_innertube_request, build_innertube_request_with_options, build_player_payload,
    build_player_payload_with_context, build_player_payload_with_locale, build_search_payload,
    build_search_payload_with_locale, build_visitor_id_payload, extract_expire_epoch_ms,
    parse_hls_audio_playlist_url, parse_player_response, parse_player_response_with_diagnostics,
    parse_player_response_with_options, parse_search_response, parse_sw_js_data_visitor_data,
    parse_visitor_id_response, InnerTubeClient, PlayerResponseDiagnostics, StreamSelectOptions,
    DEFAULT_VISITOR_DATA_TTL_MS, INNERTUBE_BASE_URL, INNERTUBE_CASCADE, INNERTUBE_PLAYER_PATH,
    INNERTUBE_SEARCH_PATH, INNERTUBE_VISITOR_ID_PATH, VISIONOS_HLS_CLIENT_NAME,
    YOUTUBE_SW_JS_DATA_PATH,
};
pub use music_search::{
    build_music_search_payload, music_search_params, parse_music_search_response,
    MusicSearchResolver, COUNTERPART_DURATION_TOLERANCE_MS, DEFAULT_MUSIC_SEARCH_CACHE_TTL_MS,
    DEFAULT_MUSIC_SEARCH_TIMEOUT_MS, MAX_MUSIC_SEARCH_CACHE_ENTRIES, MUSIC_SEARCH_ALBUMS_PARAMS,
    MUSIC_SEARCH_ARTISTS_PARAMS, MUSIC_SEARCH_SONGS_PARAMS, MUSIC_SEARCH_VIDEOS_PARAMS,
};
pub use radio::{
    build_music_next_payload, build_music_next_request, build_radio_playlist_id,
    canonical_track_key, has_radio_video_title_tag, is_blocked_combined_title,
    is_valid_radio_duration, parse_music_next_candidates, parse_music_next_response,
    resolve_autoplay_atv_counterpart, upgrade_autoplay_candidates_to_atv, RadioCandidate,
    RadioSessionState, INNERTUBE_NEXT_PATH, RADIO_ANCHOR_LISTEN_PERCENT,
    RADIO_EARLY_SKIP_THRESHOLD_MS, RADIO_MAX_ANCHOR_TRACKS, RADIO_MAX_DURATION_MS,
    RADIO_MIN_DURATION_MS, RADIO_PLAYLIST_PREFIX, YOUTUBE_MUSIC_BASE_URL,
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
    fn resolve_stream_excluding(
        &self,
        track_id: &TrackId,
        excluded_clients: &[&str],
    ) -> Result<StreamSource, PlaybackError> {
        let _ = excluded_clients;
        self.resolve_stream(track_id)
    }
    /// Resolves a playable stream optimized for platform-native players (e.g. Android Media3/ExoPlayer)
    /// that decode `Opus` (`itag 251`) natively and support HLS fallback (`VISIONOS_HLS`), using
    /// the in-memory URL cache when `excluded_clients` is empty.
    fn resolve_stream_native(
        &self,
        track_id: &TrackId,
        excluded_clients: &[&str],
    ) -> Result<StreamSource, PlaybackError> {
        if excluded_clients.is_empty() {
            self.resolve_stream(track_id)
        } else {
            self.resolve_stream_excluding(track_id, excluded_clients)
        }
    }
    fn fetch_radio_tracks(&self, seed_video_id: &str) -> Result<Vec<Track>, PlaybackError> {
        let _ = seed_video_id;
        Ok(Vec::new())
    }
    fn fetch_radio_candidates(
        &self,
        seed_video_id: &str,
    ) -> Result<Vec<RadioCandidate>, PlaybackError> {
        Ok(self
            .fetch_radio_tracks(seed_video_id)?
            .into_iter()
            .map(RadioCandidate::from_track)
            .collect())
    }
    fn resolve_autoplay_atv_counterpart(&self, track: &Track) -> Option<Track> {
        let _ = track;
        None
    }
    /// Updates the active YouTube Music authentication session in-place (optional no-op for mocks).
    fn set_auth_session(&self, session: Option<YouTubeAuthSession>) {
        let _ = session;
    }
    /// Updates the active `(hl, gl)` content locale in-place (optional no-op for mocks).
    fn set_content_locale(&self, hl: &str, gl: &str) {
        let _ = (hl, gl);
    }
    /// Advances the cancellation generation so any superseded in-flight resolution aborts cleanly.
    fn bump_resolution_generation(&self) -> u64 {
        0
    }
    /// Non-disruptively pre-resolves and caches the native stream URL for `track_id` (`N+1` prefetch).
    fn prefetch_stream_native(&self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let _ = track_id;
        Ok(false)
    }
    /// Clears any in-memory cached stream URLs (optional no-op for mocks).
    fn clear_stream_cache(&self) {}
}

/// Optional proof-of-origin token provider injected into InnerTube Web requests.
pub trait PoTokenProvider: Send + Sync {
    fn fetch_po_token(&self, video_id: &str) -> Result<Option<String>, PlaybackError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AudioCodec, AudioQuality};

    struct DefaultExcludingProvider;

    impl AudioSourceProvider for DefaultExcludingProvider {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }

        fn search(&self, _query: &str) -> Result<SearchResult, PlaybackError> {
            Ok(SearchResult {
                tracks: Vec::new(),
                artists: Vec::new(),
                albums: Vec::new(),
            })
        }

        fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            Ok(StreamSource {
                track_id: track_id.clone(),
                uri: "https://cdn.test/default".to_string(),
                codec: AudioCodec::Aac,
                quality: AudioQuality::High,
                bitrate_kbps: 128,
                sample_rate_hz: 44_100,
                channels: 2,
                headers: Vec::new(),
                expires_at_epoch_ms: None,
                is_local: false,
            })
        }
    }

    #[test]
    fn default_resolve_stream_excluding_delegates_to_resolve_stream() {
        let provider = DefaultExcludingProvider;
        assert_eq!(provider.provider_id(), ProviderId::YouTube);
        assert!(provider.search("query").unwrap().tracks.is_empty());

        let track_id = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-default".to_string(),
        };
        let src = provider
            .resolve_stream_excluding(&track_id, &["ANDROID_VR"])
            .unwrap();
        assert_eq!(src.uri, "https://cdn.test/default");
        assert_eq!(
            provider.resolve_stream_native(&track_id, &[]).unwrap().uri,
            "https://cdn.test/default"
        );
        assert_eq!(
            provider
                .resolve_stream_native(&track_id, &["ANDROID_VR"])
                .unwrap()
                .uri,
            "https://cdn.test/default"
        );
        assert!(provider
            .fetch_radio_tracks("vid-default")
            .unwrap()
            .is_empty());
        assert!(provider
            .fetch_radio_candidates("vid-default")
            .unwrap()
            .is_empty());
        provider.set_auth_session(None);
        provider.set_content_locale("es", "PE");
        assert_eq!(provider.bump_resolution_generation(), 0);
        assert!(!provider.prefetch_stream_native(&track_id).unwrap());
        provider.clear_stream_cache();

        let dummy_track = Track {
            id: track_id,
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        };
        assert!(provider
            .resolve_autoplay_atv_counterpart(&dummy_track)
            .is_none());
    }
}
