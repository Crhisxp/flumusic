pub mod error;
pub mod queue;
pub mod types;

pub use error::{PlaybackError, PlaybackErrorCode, PlaybackErrorDto};
pub use queue::AudioQueue;
pub use types::{
    AlbumDetail, AlbumSearchItem, AppPreferences, ArtistAlbum, ArtistDetail, ArtistSearchItem,
    AudioCodec, AudioQuality, CacheClearScope, DownloadStatus, DownloadedTrackInfo,
    GenreBrowseResult, GenrePlaylistItem, HomeFeed, HomePlaylistItem, LyricsKind, LyricsLine,
    LyricsPayload, LyricsSource, LyricsWord, MusicGenreCategory, MusicSearchFilter,
    MusicSearchItemKind, MusicSearchResult, PlaybackMediaMode, PlaybackState, PlaybackStatus,
    Playlist, PlaylistImportReport, ProviderId, QueueSnapshot, RepeatMode, ResolvedStreamSource,
    SearchResult, SmartDownloadPlan, StorageStats, StreamSource, TopSearchResult, Track,
    TrackCounterpart, TrackId, YouTubeAuthStatus,
};

/// Canonical default provider order for karaoke / synced lyrics lookup.
pub const DEFAULT_LYRICS_PROVIDER_ORDER: &[&str] = &[
    "unison",
    "better_lyrics",
    "lrc_red",
    "lyrics_plus",
    "netease",
    "kugou",
    "lrclib",
];

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            audio_quality_wifi: AudioQuality::High,
            audio_quality_cellular: AudioQuality::Standard,
            autoplay_enabled: false,
            lyrics_provider_order: DEFAULT_LYRICS_PROVIDER_ORDER
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            audio_cache_limit_mb: 512,
            offline_only_mode: false,
            smart_download_enabled: false,
            smart_download_wifi_only: true,
            smart_download_limit_mb: 512,
        }
    }
}

impl AppPreferences {
    /// Returns a normalized copy with safe numeric bounds and non-empty lyrics provider order.
    pub fn sanitized(&self) -> Self {
        let mut order: Vec<String> = Vec::new();
        for raw in &self.lyrics_provider_order {
            let norm = raw.trim().to_ascii_lowercase();
            if matches!(
                norm.as_str(),
                "unison"
                    | "better_lyrics"
                    | "lrc_red"
                    | "lyrics_plus"
                    | "netease"
                    | "kugou"
                    | "lrclib"
            ) && !order.contains(&norm)
            {
                order.push(norm);
            }
        }
        if order.is_empty() {
            order = DEFAULT_LYRICS_PROVIDER_ORDER
                .iter()
                .map(|s| (*s).to_string())
                .collect();
        }
        Self {
            audio_quality_wifi: self.audio_quality_wifi,
            audio_quality_cellular: self.audio_quality_cellular,
            autoplay_enabled: self.autoplay_enabled,
            lyrics_provider_order: order,
            audio_cache_limit_mb: self.audio_cache_limit_mb.clamp(64, 4_096),
            offline_only_mode: self.offline_only_mode,
            smart_download_enabled: self.smart_download_enabled,
            smart_download_wifi_only: self.smart_download_wifi_only,
            smart_download_limit_mb: self.smart_download_limit_mb.clamp(128, 8_192),
        }
    }
}

impl PlaybackErrorCode {
    /// Short deterministic tag embedded in redacted diagnostic strings.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::LoginRequired => "login",
            Self::PremiumRequired => "premium",
            Self::AgeRestricted => "age",
            Self::GeoBlocked => "geo",
            Self::BotCheck => "bot",
            Self::RateLimited => "rate_limited",
            Self::StreamExpired => "stream_expired",
            Self::NetworkUnavailable => "network",
            Self::SourceResolutionFailed => "source",
            Self::DecodeFailed => "decode",
            Self::AudioOutputUnavailable => "audio_output",
            Self::AudioFocusDenied => "audio_focus",
            Self::InvalidQueueIndex => "queue_index",
            Self::StorageFailure => "storage",
            Self::LyricsUnavailable => "lyrics",
            Self::InternalInvariantViolation => "internal",
        }
    }

    /// Priority used when preserving the most actionable error across a fallback cascade.
    pub const fn cascade_specificity(self) -> u8 {
        match self {
            Self::PremiumRequired => 6,
            Self::AgeRestricted => 5,
            Self::GeoBlocked => 5,
            Self::BotCheck => 4,
            Self::LoginRequired => 3,
            Self::RateLimited => 3,
            Self::StreamExpired => 2,
            Self::NetworkUnavailable => 1,
            _ => 0,
        }
    }
}

/// Classifies an InnerTube `playabilityStatus` (`status`, `reason`) into a concrete
/// [`PlaybackErrorCode`] when a specific account, region, premium, age, or anti-bot gate applies.
pub fn classify_playability_error(
    status: Option<&str>,
    reason: Option<&str>,
) -> Option<PlaybackErrorCode> {
    let norm_status = status.map(str::trim).unwrap_or("").to_ascii_uppercase();
    let norm_reason = reason
        .map(|r| r.replace('\u{2019}', "'").to_ascii_lowercase())
        .unwrap_or_default();

    if norm_reason.contains("not a bot")
        || norm_reason.contains("page needs to be reloaded")
        || norm_reason.contains("unusual traffic")
        || norm_reason.contains("captcha")
        || norm_reason.contains("verify you are human")
    {
        return Some(PlaybackErrorCode::BotCheck);
    }

    if norm_reason.contains("confirm your age")
        || norm_reason.contains("age-restricted")
        || norm_reason.contains("age restricted")
        || norm_reason.contains("inappropriate for some users")
        || norm_status == "AGE_CHECK_REQUIRED"
    {
        return Some(PlaybackErrorCode::AgeRestricted);
    }

    if norm_reason.contains("music premium")
        || norm_reason.contains("youtube premium")
        || norm_reason.contains("members-only")
        || norm_reason.contains("members only")
        || norm_reason.contains("join this channel")
        || norm_reason.contains("requires payment")
        || norm_reason.contains("paid content")
    {
        return Some(PlaybackErrorCode::PremiumRequired);
    }

    if norm_reason.contains("not available in your country")
        || norm_reason.contains("blocked it in your country")
        || norm_reason.contains("made this video available in your country")
        || norm_reason.contains("not available in your region")
        || norm_reason.contains("geo-blocked")
        || norm_reason.contains("geoblocked")
    {
        return Some(PlaybackErrorCode::GeoBlocked);
    }

    if norm_status == "LOGIN_REQUIRED"
        || norm_reason.contains("sign in to")
        || norm_reason.contains("login required")
        || norm_reason.contains("private video")
    {
        return Some(PlaybackErrorCode::LoginRequired);
    }

    None
}

fn classify_detail_code(detail: &str) -> PlaybackErrorCode {
    let lower = detail.replace('\u{2019}', "'").to_ascii_lowercase();
    if lower.contains("[code:bot]") {
        return PlaybackErrorCode::BotCheck;
    }
    if lower.contains("[code:age]") {
        return PlaybackErrorCode::AgeRestricted;
    }
    if lower.contains("[code:premium]") {
        return PlaybackErrorCode::PremiumRequired;
    }
    if lower.contains("[code:geo]") {
        return PlaybackErrorCode::GeoBlocked;
    }
    if lower.contains("[code:login]") {
        return PlaybackErrorCode::LoginRequired;
    }
    classify_playability_error(None, Some(&lower))
        .unwrap_or(PlaybackErrorCode::SourceResolutionFailed)
}

impl PlaybackError {
    /// Returns the classified [`PlaybackErrorCode`] for this error.
    pub fn error_code(&self) -> PlaybackErrorCode {
        match self {
            Self::NetworkUnavailable { .. } => PlaybackErrorCode::NetworkUnavailable,
            Self::StreamExpired { .. } => PlaybackErrorCode::StreamExpired,
            Self::SourceResolutionFailed { detail, .. } => classify_detail_code(detail),
            Self::RateLimited { .. } => PlaybackErrorCode::RateLimited,
            Self::DecodeFailed { .. } => PlaybackErrorCode::DecodeFailed,
            Self::AudioOutputUnavailable { .. } => PlaybackErrorCode::AudioOutputUnavailable,
            Self::AudioFocusDenied { .. } => PlaybackErrorCode::AudioFocusDenied,
            Self::InvalidQueueIndex { .. } => PlaybackErrorCode::InvalidQueueIndex,
            Self::StorageFailure { .. } => PlaybackErrorCode::StorageFailure,
            Self::LyricsUnavailable { .. } => PlaybackErrorCode::LyricsUnavailable,
            Self::InternalInvariantViolation { .. } => {
                PlaybackErrorCode::InternalInvariantViolation
            }
        }
    }

    /// Converts this error into a transparent, redacted-safe [`PlaybackErrorDto`] for FFI/UI.
    pub fn to_dto(&self) -> PlaybackErrorDto {
        let code = self.error_code();
        match self {
            Self::NetworkUnavailable {
                detail,
                recoverable,
            } => PlaybackErrorDto {
                code,
                message: detail.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::StreamExpired { recoverable, .. } => PlaybackErrorDto {
                code,
                message: "Audio stream expired".to_string(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::SourceResolutionFailed {
                detail,
                recoverable,
                ..
            } => PlaybackErrorDto {
                code,
                message: detail.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::RateLimited {
                retry_after_ms,
                recoverable,
                ..
            } => PlaybackErrorDto {
                code,
                message: self.to_string(),
                recoverable: *recoverable,
                retry_after_ms: *retry_after_ms,
                codec: None,
            },
            Self::DecodeFailed {
                codec,
                detail,
                recoverable,
            } => PlaybackErrorDto {
                code,
                message: detail.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: codec.map(|c| format!("{c:?}").to_ascii_uppercase()),
            },
            Self::AudioOutputUnavailable {
                detail,
                recoverable,
            } => PlaybackErrorDto {
                code,
                message: detail.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::AudioFocusDenied { recoverable } => PlaybackErrorDto {
                code,
                message: "Audio focus denied".to_string(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::InvalidQueueIndex { recoverable, .. } => PlaybackErrorDto {
                code,
                message: self.to_string(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::StorageFailure {
                detail,
                recoverable,
                ..
            } => PlaybackErrorDto {
                code,
                message: detail.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::LyricsUnavailable {
                reason,
                recoverable,
                ..
            } => PlaybackErrorDto {
                code,
                message: reason.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
            Self::InternalInvariantViolation {
                detail,
                recoverable,
            } => PlaybackErrorDto {
                code,
                message: detail.clone(),
                recoverable: *recoverable,
                retry_after_ms: None,
                codec: None,
            },
        }
    }
}
