use super::error::PlaybackError;
pub use super::error::{PlaybackErrorCode, PlaybackErrorDto};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProviderId {
    YouTube,
    Qobuz,
    Tidal,
    LocalFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrackId {
    pub provider: ProviderId,
    pub external_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Opus,
    Aac,
    Flac,
    Mp3,
    Pcm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioQuality {
    Standard,
    High,
    Lossless,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    One,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsSource {
    Lrclib,
    Embedded,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsKind {
    Enhanced,
    Synced,
    Plain,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsPayload {
    pub kind: LyricsKind,
    pub source: LyricsSource,
    pub lines: Vec<LyricsLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: TrackId,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: u64,
    pub artwork_url: Option<String>,
    pub explicit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSource {
    pub track_id: TrackId,
    pub uri: String,
    pub codec: AudioCodec,
    pub quality: AudioQuality,
    pub bitrate_kbps: u32,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub headers: Vec<(String, String)>,
    pub expires_at_epoch_ms: Option<u64>,
    pub is_local: bool,
}

/// Resolved playable media stream returned to platform-native players (e.g. Android Media3/ExoPlayer)
/// without starting the local Rust Symphonia/AAudio playback worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStreamSource {
    pub track_id: TrackId,
    pub url: String,
    pub mime_type: String,
    pub headers: Vec<(String, String)>,
    pub codec: AudioCodec,
    pub quality: AudioQuality,
    pub bitrate_kbps: u32,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub duration_ms: u64,
    pub expires_at_epoch_ms: Option<u64>,
    pub winning_client: Option<String>,
    /// Effective IP family mode used to resolve the stream (`"auto"` or `"force_ipv4"`),
    /// preserved across FFI so native players avoid IPv4/IPv6 `googlevideo.com` 403 mismatches.
    pub ip_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsLine {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub text: String,
    pub words: Option<Vec<LyricsWord>>,
}

/// Transformation mode supported by the lyrics romanizer/translator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsTransformMode {
    Romanize,
    Translate,
}

/// Outcome status returned by a lyrics romanization or translation request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsTransformStatus {
    Ready,
    AlreadyRomanized,
    SameLanguage,
    Unavailable,
}

/// Result of romanizing or translating a batch of lyrics lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsTransformResult {
    pub mode: LyricsTransformMode,
    pub status: LyricsTransformStatus,
    pub target_lang: String,
    pub detected_lang: Option<String>,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioQueue {
    pub items: Vec<Track>,
    pub current_index: Option<usize>,
    pub repeat_mode: RepeatMode,
    pub shuffle_enabled: bool,
    pub shuffle_order: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub position_ms: u64,
    pub buffered_ms: u64,
    pub duration_ms: u64,
    pub queue_index: Option<usize>,
    pub repeat_mode: RepeatMode,
    pub shuffle_enabled: bool,
    pub audio_focus_ducked: bool,
    pub output_latency_ms: u32,
    pub active_codec: Option<AudioCodec>,
    pub active_quality: Option<AudioQuality>,
    pub last_error: Option<PlaybackError>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Idle,
            current_track: None,
            position_ms: 0,
            buffered_ms: 0,
            duration_ms: 0,
            queue_index: None,
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            audio_focus_ducked: false,
            output_latency_ms: 0,
            active_codec: None,
            active_quality: None,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub track_ids: Vec<TrackId>,
    pub created_at_epoch_ms: u64,
    pub updated_at_epoch_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistImportReport {
    pub playlist: Playlist,
    pub source_name: String,
    pub total_found: u32,
    pub imported_count: u32,
    pub skipped_count: u32,
    pub not_found_count: u32,
    pub not_found_titles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub tracks: Vec<Track>,
    pub artists: Vec<String>,
    pub albums: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistAlbum {
    pub id: String,
    pub title: String,
    pub year: Option<String>,
    pub artwork_url: Option<String>,
    pub is_single: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistDetail {
    pub name: String,
    pub browse_id: Option<String>,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub top_tracks: Vec<Track>,
    pub albums: Vec<ArtistAlbum>,
    pub videos: Vec<Track>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicSearchFilter {
    All,
    Songs,
    Artists,
    Albums,
    Videos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicSearchItemKind {
    Song,
    Artist,
    Album,
    Video,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistSearchItem {
    pub name: String,
    pub browse_id: Option<String>,
    pub avatar_url: Option<String>,
    pub subscribers: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumSearchItem {
    pub browse_id: String,
    pub title: String,
    pub artist: String,
    pub year: Option<String>,
    pub artwork_url: Option<String>,
    pub is_single: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopSearchResult {
    pub kind: MusicSearchItemKind,
    pub title: String,
    pub subtitle: String,
    pub artwork_url: Option<String>,
    pub track: Option<Track>,
    pub artist: Option<ArtistSearchItem>,
    pub album: Option<AlbumSearchItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MusicSearchResult {
    pub top_result: Option<TopSearchResult>,
    pub songs: Vec<Track>,
    pub artists: Vec<ArtistSearchItem>,
    pub albums: Vec<AlbumSearchItem>,
    pub videos: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumDetail {
    pub browse_id: String,
    pub title: String,
    pub artist: String,
    pub artist_browse_id: Option<String>,
    pub year: Option<String>,
    pub artwork_url: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackMediaMode {
    Song,
    Video,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackCounterpart {
    pub mode: PlaybackMediaMode,
    pub track: Track,
    pub video_thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MusicGenreCategory {
    pub title: String,
    pub params: String,
    pub color_argb: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenrePlaylistItem {
    pub browse_id: String,
    pub playlist_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub artwork_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenreBrowseResult {
    pub title: String,
    pub playlists: Vec<GenrePlaylistItem>,
    pub albums: Vec<AlbumSearchItem>,
    pub songs: Vec<Track>,
    pub used_fallback_search: bool,
}

/// Safe, non-secret status of the optional YouTube Music cookie session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YouTubeAuthStatus {
    pub signed_in: bool,
    pub has_sapisid: bool,
    pub cookie_count: u32,
}

/// Album or playlist recommendation card displayed in the Home feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomePlaylistItem {
    pub browse_id: String,
    pub playlist_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub artwork_url: Option<String>,
    pub is_album: bool,
}

/// Aggregated Home screen recommendation sections resolved from YouTube Music.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeFeed {
    pub country_code: String,
    pub personalized: bool,
    pub based_on_seed_title: Option<String>,
    pub based_on_tracks: Vec<Track>,
    pub trending_tracks: Vec<Track>,
    pub recommended_collections: Vec<HomePlaylistItem>,
    pub user_playlists: Vec<HomePlaylistItem>,
}

/// Persisted backend audio, lyrics, cache, and offline download preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPreferences {
    pub audio_quality_wifi: AudioQuality,
    pub audio_quality_cellular: AudioQuality,
    pub autoplay_enabled: bool,
    pub lyrics_provider_order: Vec<String>,
    pub disabled_lyrics_providers: Vec<String>,
    pub prefer_word_by_word: bool,
    pub audio_cache_limit_mb: u32,
    pub offline_only_mode: bool,
    pub smart_download_enabled: bool,
    pub smart_download_wifi_only: bool,
    pub smart_download_limit_mb: u32,
}

/// Persisted playback queue snapshot with separated scalar `position_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSnapshot {
    pub queue: AudioQueue,
    pub position_ms: u64,
    pub updated_at_epoch_ms: u64,
}

/// Cache scope accepted by `clear_cache`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheClearScope {
    All,
    Lyrics,
    Artwork,
    HomeFeed,
    StreamUrls,
    Downloads,
}

/// Real local cache and offline storage telemetry reported to Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageStats {
    pub lyrics_entries: u64,
    pub artwork_entries: u64,
    pub home_feed_entries: u64,
    pub downloaded_tracks: u64,
    pub downloads_bytes: u64,
    pub database_bytes: u64,
}

/// Lifecycle state of an offline track download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadStatus {
    Available,
    Downloading,
    Downloaded,
    Failed,
}

/// Metadata and local file reference for a downloaded (or downloading) track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedTrackInfo {
    pub track: Track,
    pub status: DownloadStatus,
    pub progress_percent: u8,
    pub file_path: Option<String>,
    pub size_bytes: u64,
    pub is_auto_download: bool,
    pub downloaded_at_epoch_ms: u64,
    pub last_played_at_epoch_ms: u64,
}

/// Actionable plan computed for frequency-based smart auto-downloads and LRU eviction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartDownloadPlan {
    pub candidates_to_download: Vec<Track>,
    pub track_ids_to_evict: Vec<TrackId>,
    pub auto_download_bytes: u64,
    pub limit_bytes: u64,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn sample_track_id(id: &str) -> TrackId {
        TrackId {
            provider: ProviderId::YouTube,
            external_id: id.to_string(),
        }
    }

    fn sample_track(id: &str) -> Track {
        Track {
            id: sample_track_id(id),
            title: format!("Title {id}"),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            duration_ms: 180_000,
            artwork_url: Some("https://example.com/art.jpg".to_string()),
            explicit: false,
        }
    }

    #[test]
    fn provider_id_and_track_id_hash_and_eq() {
        let mut set = HashSet::new();
        let yt = sample_track_id("abc");
        let qobuz = TrackId {
            provider: ProviderId::Qobuz,
            external_id: "abc".to_string(),
        };
        let tidal = TrackId {
            provider: ProviderId::Tidal,
            external_id: "abc".to_string(),
        };
        let local = TrackId {
            provider: ProviderId::LocalFile,
            external_id: "abc".to_string(),
        };

        set.insert(yt.clone());
        set.insert(qobuz);
        set.insert(tidal);
        set.insert(local);

        assert_eq!(set.len(), 4);
        assert!(set.contains(&yt));
    }

    #[test]
    fn enums_copy_and_eq() {
        let codecs = [
            AudioCodec::Opus,
            AudioCodec::Aac,
            AudioCodec::Flac,
            AudioCodec::Mp3,
            AudioCodec::Pcm,
        ];
        assert_eq!(codecs[0], AudioCodec::Opus);
        assert_ne!(codecs[1], codecs[2]);

        let qualities = [
            AudioQuality::Standard,
            AudioQuality::High,
            AudioQuality::Lossless,
        ];
        assert_eq!(qualities[2], AudioQuality::Lossless);

        let repeats = [RepeatMode::Off, RepeatMode::One, RepeatMode::All];
        assert_ne!(repeats[0], repeats[1]);

        let statuses = [
            PlaybackStatus::Idle,
            PlaybackStatus::Loading,
            PlaybackStatus::Buffering,
            PlaybackStatus::Playing,
            PlaybackStatus::Paused,
            PlaybackStatus::Ended,
            PlaybackStatus::Error,
        ];
        assert_eq!(statuses.len(), 7);

        let lyrics_sources = [
            LyricsSource::Lrclib,
            LyricsSource::Embedded,
            LyricsSource::None,
        ];
        assert_eq!(lyrics_sources[0], LyricsSource::Lrclib);

        let lyrics_kinds = [
            LyricsKind::Enhanced,
            LyricsKind::Synced,
            LyricsKind::Plain,
            LyricsKind::None,
        ];
        assert_eq!(lyrics_kinds[0], LyricsKind::Enhanced);
        assert_ne!(lyrics_kinds[1], lyrics_kinds[2]);

        let payload = LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Lrclib,
            lines: Vec::new(),
        };
        assert_eq!(payload.kind, LyricsKind::Plain);
        assert_eq!(payload.source, LyricsSource::Lrclib);
        assert!(payload.lines.is_empty());
    }

    #[test]
    fn stream_source_and_lyrics_structs() {
        let track_id = sample_track_id("yt-1");
        let stream = StreamSource {
            track_id: track_id.clone(),
            uri: "https://example.com/stream".to_string(),
            codec: AudioCodec::Opus,
            quality: AudioQuality::High,
            bitrate_kbps: 160,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: vec![("User-Agent".to_string(), "Flumusic".to_string())],
            expires_at_epoch_ms: Some(1_700_000_000_000),
            is_local: false,
        };
        assert_eq!(stream.track_id, track_id);
        assert!(!stream.is_local);

        let resolved = ResolvedStreamSource {
            track_id: track_id.clone(),
            url: stream.uri.clone(),
            mime_type: "audio/webm".to_string(),
            headers: stream.headers.clone(),
            codec: stream.codec,
            quality: stream.quality,
            bitrate_kbps: stream.bitrate_kbps,
            sample_rate_hz: stream.sample_rate_hz,
            channels: stream.channels,
            duration_ms: 180_000,
            expires_at_epoch_ms: stream.expires_at_epoch_ms,
            winning_client: Some("ANDROID_VR".to_string()),
            ip_mode: "auto".to_string(),
        };
        assert_eq!(resolved.track_id, track_id);
        assert_eq!(resolved.mime_type, "audio/webm");
        assert_eq!(resolved.duration_ms, 180_000);
        assert_eq!(resolved.winning_client.as_deref(), Some("ANDROID_VR"));
        assert_eq!(resolved.ip_mode, "auto");

        let word = LyricsWord {
            start_ms: 1000,
            end_ms: 1500,
            text: "hello".to_string(),
        };
        let line = LyricsLine {
            start_ms: 1000,
            end_ms: Some(2500),
            text: "hello world".to_string(),
            words: Some(vec![word.clone()]),
        };
        assert_eq!(line.words.as_ref().map(Vec::len), Some(1));
        assert_eq!(word.text, "hello");
    }

    #[test]
    fn playback_state_default_matches_idle_contract() {
        let state = PlaybackState::default();
        assert_eq!(state.status, PlaybackStatus::Idle);
        assert!(state.current_track.is_none());
        assert_eq!(state.position_ms, 0);
        assert_eq!(state.buffered_ms, 0);
        assert_eq!(state.duration_ms, 0);
        assert!(state.queue_index.is_none());
        assert_eq!(state.repeat_mode, RepeatMode::Off);
        assert!(!state.shuffle_enabled);
        assert!(!state.audio_focus_ducked);
        assert_eq!(state.output_latency_ms, 0);
        assert!(state.active_codec.is_none());
        assert!(state.active_quality.is_none());
        assert!(state.last_error.is_none());
    }

    #[test]
    fn playlist_and_search_result() {
        let track = sample_track("t1");
        let playlist = Playlist {
            id: "pl-1".to_string(),
            name: "Favorites".to_string(),
            track_ids: vec![track.id.clone()],
            created_at_epoch_ms: 100,
            updated_at_epoch_ms: 200,
        };
        assert_eq!(playlist.track_ids.len(), 1);

        let search = SearchResult {
            tracks: vec![track],
            artists: vec!["Artist".to_string()],
            albums: vec!["Album".to_string()],
        };
        assert_eq!(search.tracks.len(), 1);
        assert_eq!(search.artists.len(), 1);
        assert_eq!(search.albums.len(), 1);

        let report = PlaylistImportReport {
            playlist,
            source_name: "Spotify".to_string(),
            total_found: 3,
            imported_count: 1,
            skipped_count: 1,
            not_found_count: 1,
            not_found_titles: vec!["Missing Track".to_string()],
        };
        assert_eq!(report.source_name, "Spotify");
        assert_eq!(report.total_found, 3);
        assert_eq!(report.imported_count, 1);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.not_found_count, 1);
        assert_eq!(report.not_found_titles, vec!["Missing Track"]);
    }

    #[test]
    fn artist_album_and_detail_structs() {
        let track = sample_track("top-1");
        let video = sample_track("vid-1");
        let album = ArtistAlbum {
            id: "MPREb_1".to_string(),
            title: "Random Access Memories".to_string(),
            year: Some("2013".to_string()),
            artwork_url: Some("https://example.com/album.jpg".to_string()),
            is_single: false,
        };
        let detail = ArtistDetail {
            name: "Daft Punk".to_string(),
            browse_id: Some("UC_daft".to_string()),
            avatar_url: Some("https://example.com/avatar.jpg".to_string()),
            banner_url: Some("https://example.com/banner.jpg".to_string()),
            top_tracks: vec![track],
            albums: vec![album.clone()],
            videos: vec![video],
        };
        assert_eq!(detail.name, "Daft Punk");
        assert_eq!(detail.browse_id.as_deref(), Some("UC_daft"));
        assert_eq!(detail.albums, vec![album]);
        assert_eq!(detail.top_tracks.len(), 1);
        assert_eq!(detail.videos.len(), 1);
    }

    #[test]
    fn music_search_album_detail_and_counterpart_structs() {
        let track = sample_track("s-1");
        let artist = ArtistSearchItem {
            name: "Daft Punk".to_string(),
            browse_id: Some("UC_dp".to_string()),
            avatar_url: Some("https://example.com/av.jpg".to_string()),
            subscribers: Some("10M subscribers".to_string()),
        };
        let album = AlbumSearchItem {
            browse_id: "MPREb_ram".to_string(),
            title: "RAM".to_string(),
            artist: "Daft Punk".to_string(),
            year: Some("2013".to_string()),
            artwork_url: Some("https://example.com/ram.jpg".to_string()),
            is_single: false,
        };
        let top = TopSearchResult {
            kind: MusicSearchItemKind::Song,
            title: track.title.clone(),
            subtitle: "Song • Daft Punk".to_string(),
            artwork_url: track.artwork_url.clone(),
            track: Some(track.clone()),
            artist: None,
            album: None,
        };
        let search = MusicSearchResult {
            top_result: Some(top),
            songs: vec![track.clone()],
            artists: vec![artist],
            albums: vec![album],
            videos: Vec::new(),
        };
        assert_eq!(MusicSearchFilter::All, MusicSearchFilter::All);
        assert_ne!(MusicSearchFilter::Songs, MusicSearchFilter::Videos);
        assert_eq!(search.songs.len(), 1);
        assert_eq!(search.artists.len(), 1);
        assert_eq!(search.albums.len(), 1);

        let detail = AlbumDetail {
            browse_id: "MPREb_ram".to_string(),
            title: "Random Access Memories".to_string(),
            artist: "Daft Punk".to_string(),
            artist_browse_id: Some("UC_dp".to_string()),
            year: Some("2013".to_string()),
            artwork_url: Some("https://example.com/ram.jpg".to_string()),
            tracks: vec![track.clone()],
        };
        assert_eq!(detail.tracks.len(), 1);

        let counterpart = TrackCounterpart {
            mode: PlaybackMediaMode::Video,
            track: track.clone(),
            video_thumbnail_url: Some("https://i.ytimg.com/vi/s-1/hqdefault.jpg".to_string()),
        };
        assert_eq!(counterpart.mode, PlaybackMediaMode::Video);
        assert_ne!(PlaybackMediaMode::Song, PlaybackMediaMode::Video);

        let category = MusicGenreCategory {
            title: "Latin".to_string(),
            params: "ggMPOg1uX1lMbVZ".to_string(),
            color_argb: Some(0xFFE53935),
        };
        assert_eq!(category.title, "Latin");
        assert_eq!(category.color_argb, Some(0xFFE53935));

        let playlist_item = GenrePlaylistItem {
            browse_id: "VLRDCLAK5uy_abc".to_string(),
            playlist_id: Some("RDCLAK5uy_abc".to_string()),
            title: "Viva Latino".to_string(),
            subtitle: "YouTube Music".to_string(),
            artwork_url: Some("https://example.com/pl.jpg".to_string()),
        };
        let genre_result = GenreBrowseResult {
            title: "Latin".to_string(),
            playlists: vec![playlist_item.clone()],
            albums: Vec::new(),
            songs: vec![track],
            used_fallback_search: false,
        };
        assert_eq!(genre_result.playlists, vec![playlist_item]);
        assert!(!genre_result.used_fallback_search);
    }
}
