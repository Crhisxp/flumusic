pub mod error;
pub mod queue;
pub mod types;

pub use error::{DomainError, PlaybackError, PlaybackErrorCode, PlaybackErrorDto};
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
    "youtube_transcript",
];

fn is_valid_lyrics_provider_key(key: &str) -> bool {
    matches!(
        key,
        "unison"
            | "better_lyrics"
            | "lrc_red"
            | "lyrics_plus"
            | "netease"
            | "kugou"
            | "lrclib"
            | "youtube_transcript"
    )
}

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
            disabled_lyrics_providers: Vec::new(),
            prefer_word_by_word: true,
            audio_cache_limit_mb: 512,
            offline_only_mode: false,
            smart_download_enabled: false,
            smart_download_wifi_only: true,
            smart_download_limit_mb: 512,
        }
    }
}

impl AppPreferences {
    /// Returns a normalized copy with safe numeric bounds, valid non-empty lyrics
    /// provider order, deduplicated disabled provider list (preserving at least 1
    /// active source), and `prefer_word_by_word`.
    pub fn sanitized(&self) -> Self {
        let mut order: Vec<String> = Vec::new();
        for raw in &self.lyrics_provider_order {
            let norm = raw.trim().to_ascii_lowercase();
            if is_valid_lyrics_provider_key(&norm) && !order.contains(&norm) {
                order.push(norm);
            }
        }
        if order.is_empty() {
            order = DEFAULT_LYRICS_PROVIDER_ORDER
                .iter()
                .map(|s| (*s).to_string())
                .collect();
        }
        let mut disabled: Vec<String> = Vec::new();
        for raw in &self.disabled_lyrics_providers {
            let norm = raw.trim().to_ascii_lowercase();
            if is_valid_lyrics_provider_key(&norm) && !disabled.contains(&norm) {
                disabled.push(norm);
            }
        }
        // Guarantee at least one provider in `order` remains enabled.
        let has_any_enabled = order.iter().any(|k| !disabled.contains(k));
        if !has_any_enabled {
            if let Some(first) = order.first() {
                disabled.retain(|k| k != first);
            }
        }
        Self {
            audio_quality_wifi: self.audio_quality_wifi,
            audio_quality_cellular: self.audio_quality_cellular,
            autoplay_enabled: self.autoplay_enabled,
            lyrics_provider_order: order,
            disabled_lyrics_providers: disabled,
            prefer_word_by_word: self.prefer_word_by_word,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_preferences_default_and_sanitized_normalize_order_and_clamp_limits() {
        let defaults = AppPreferences::default();
        assert_eq!(defaults.audio_quality_wifi, AudioQuality::High);
        assert_eq!(defaults.audio_quality_cellular, AudioQuality::Standard);
        assert!(!defaults.autoplay_enabled);
        assert_eq!(
            defaults.lyrics_provider_order,
            DEFAULT_LYRICS_PROVIDER_ORDER
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(defaults.disabled_lyrics_providers.is_empty());
        assert!(defaults.prefer_word_by_word);
        assert_eq!(defaults.audio_cache_limit_mb, 512);
        assert!(!defaults.offline_only_mode);
        assert!(!defaults.smart_download_enabled);
        assert!(defaults.smart_download_wifi_only);
        assert_eq!(defaults.smart_download_limit_mb, 512);

        let messy = AppPreferences {
            audio_quality_wifi: AudioQuality::Lossless,
            audio_quality_cellular: AudioQuality::High,
            autoplay_enabled: true,
            lyrics_provider_order: vec![
                "  UNISON ".to_string(),
                "unison".to_string(),
                "invalid".to_string(),
                "Better_Lyrics".to_string(),
                "lrc_red".to_string(),
                "lyrics_plus".to_string(),
                "NETEASE".to_string(),
                "kugou".to_string(),
                "lrclib".to_string(),
                "YouTube_Transcript".to_string(),
            ],
            disabled_lyrics_providers: vec![
                " KUGOU ".to_string(),
                "kugou".to_string(),
                "unknown".to_string(),
            ],
            prefer_word_by_word: false,
            audio_cache_limit_mb: 16,
            offline_only_mode: true,
            smart_download_enabled: true,
            smart_download_wifi_only: false,
            smart_download_limit_mb: 32,
        };
        let sanitized = messy.sanitized();
        assert_eq!(
            sanitized.lyrics_provider_order,
            vec![
                "unison",
                "better_lyrics",
                "lrc_red",
                "lyrics_plus",
                "netease",
                "kugou",
                "lrclib",
                "youtube_transcript",
            ]
        );
        assert_eq!(sanitized.disabled_lyrics_providers, vec!["kugou"]);
        assert!(!sanitized.prefer_word_by_word);
        assert_eq!(sanitized.audio_cache_limit_mb, 64);
        assert_eq!(sanitized.smart_download_limit_mb, 128);

        // Disabling every provider in order automatically re-enables the first one.
        let all_disabled = AppPreferences {
            lyrics_provider_order: vec!["lrclib".to_string(), "unison".to_string()],
            disabled_lyrics_providers: vec!["lrclib".to_string(), "unison".to_string()],
            ..defaults.clone()
        }
        .sanitized();
        assert_eq!(all_disabled.disabled_lyrics_providers, vec!["unison"]);

        let empty_and_high = AppPreferences {
            lyrics_provider_order: vec!["bogus".to_string(), "  ".to_string()],
            audio_cache_limit_mb: 9_999,
            smart_download_limit_mb: 99_999,
            ..defaults.clone()
        };
        let sanitized_fallback = empty_and_high.sanitized();
        assert_eq!(
            sanitized_fallback.lyrics_provider_order,
            defaults.lyrics_provider_order
        );
        assert_eq!(sanitized_fallback.audio_cache_limit_mb, 4_096);
        assert_eq!(sanitized_fallback.smart_download_limit_mb, 8_192);
    }

    #[test]
    fn playback_error_code_tags_and_cascade_specificity() {
        let cases = [
            (PlaybackErrorCode::LoginRequired, "login", 3),
            (PlaybackErrorCode::PremiumRequired, "premium", 6),
            (PlaybackErrorCode::AgeRestricted, "age", 5),
            (PlaybackErrorCode::GeoBlocked, "geo", 5),
            (PlaybackErrorCode::BotCheck, "bot", 4),
            (PlaybackErrorCode::RateLimited, "rate_limited", 3),
            (PlaybackErrorCode::StreamExpired, "stream_expired", 2),
            (PlaybackErrorCode::NetworkUnavailable, "network", 1),
            (PlaybackErrorCode::SourceResolutionFailed, "source", 0),
            (PlaybackErrorCode::DecodeFailed, "decode", 0),
            (PlaybackErrorCode::AudioOutputUnavailable, "audio_output", 0),
            (PlaybackErrorCode::AudioFocusDenied, "audio_focus", 0),
            (PlaybackErrorCode::InvalidQueueIndex, "queue_index", 0),
            (PlaybackErrorCode::StorageFailure, "storage", 0),
            (PlaybackErrorCode::LyricsUnavailable, "lyrics", 0),
            (PlaybackErrorCode::InternalInvariantViolation, "internal", 0),
        ];

        for (code, expected_tag, expected_specificity) in cases {
            assert_eq!(code.tag(), expected_tag);
            assert_eq!(code.cascade_specificity(), expected_specificity);
        }
    }

    #[test]
    fn classify_playability_error_covers_all_gates_and_fallbacks() {
        assert_eq!(
            classify_playability_error(
                Some("LOGIN_REQUIRED"),
                Some("Sign in to confirm you\u{2019}re not a bot"),
            ),
            Some(PlaybackErrorCode::BotCheck)
        );
        assert_eq!(
            classify_playability_error(None, Some("Verify you are human via captcha")),
            Some(PlaybackErrorCode::BotCheck)
        );
        assert_eq!(
            classify_playability_error(Some("AGE_CHECK_REQUIRED"), None),
            Some(PlaybackErrorCode::AgeRestricted)
        );
        assert_eq!(
            classify_playability_error(None, Some("This video is age-restricted")),
            Some(PlaybackErrorCode::AgeRestricted)
        );
        assert_eq!(
            classify_playability_error(None, Some("Available to Music Premium members")),
            Some(PlaybackErrorCode::PremiumRequired)
        );
        assert_eq!(
            classify_playability_error(None, Some("Join this channel for members-only content")),
            Some(PlaybackErrorCode::PremiumRequired)
        );
        assert_eq!(
            classify_playability_error(
                None,
                Some("The uploader has not made this video available in your country"),
            ),
            Some(PlaybackErrorCode::GeoBlocked)
        );
        assert_eq!(
            classify_playability_error(None, Some("Track is geo-blocked")),
            Some(PlaybackErrorCode::GeoBlocked)
        );
        assert_eq!(
            classify_playability_error(Some("LOGIN_REQUIRED"), None),
            Some(PlaybackErrorCode::LoginRequired)
        );
        assert_eq!(
            classify_playability_error(None, Some("This is a private video")),
            Some(PlaybackErrorCode::LoginRequired)
        );
        assert_eq!(classify_playability_error(Some("OK"), None), None);
        assert_eq!(
            classify_playability_error(None, Some("unknown error")),
            None
        );
    }

    #[test]
    fn playback_error_code_and_to_dto_cover_all_variants_and_detail_tags() {
        let track_id = TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-domain".to_string(),
        };

        let tagged_cases = [
            ("[code:bot] challenge", PlaybackErrorCode::BotCheck),
            ("[code:age] gate", PlaybackErrorCode::AgeRestricted),
            ("[code:premium] tier", PlaybackErrorCode::PremiumRequired),
            ("[code:geo] region", PlaybackErrorCode::GeoBlocked),
            ("[code:login] auth", PlaybackErrorCode::LoginRequired),
            ("blocked it in your country", PlaybackErrorCode::GeoBlocked),
            (
                "innertube exhausted",
                PlaybackErrorCode::SourceResolutionFailed,
            ),
        ];
        for (detail, expected_code) in tagged_cases {
            let err = PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: detail.to_string(),
                recoverable: true,
            };
            assert_eq!(err.error_code(), expected_code);
            let dto = err.to_dto();
            assert_eq!(dto.code, expected_code);
            assert_eq!(dto.message, detail);
            assert!(dto.recoverable);
            assert_eq!(dto.retry_after_ms, None);
            assert_eq!(dto.codec, None);
        }

        let net_dto = PlaybackError::NetworkUnavailable {
            detail: "offline".to_string(),
            recoverable: true,
        }
        .to_dto();
        assert_eq!(net_dto.code, PlaybackErrorCode::NetworkUnavailable);
        assert_eq!(net_dto.message, "offline");

        let expired_dto = PlaybackError::StreamExpired {
            track_id: track_id.clone(),
            recoverable: true,
        }
        .to_dto();
        assert_eq!(expired_dto.code, PlaybackErrorCode::StreamExpired);
        assert_eq!(expired_dto.message, "Audio stream expired");

        let rate_dto = PlaybackError::RateLimited {
            provider: ProviderId::YouTube,
            retry_after_ms: Some(15_000),
            recoverable: true,
        }
        .to_dto();
        assert_eq!(rate_dto.code, PlaybackErrorCode::RateLimited);
        assert_eq!(rate_dto.retry_after_ms, Some(15_000));
        assert!(rate_dto.message.contains("15000 ms"));

        let decode_with_codec = PlaybackError::DecodeFailed {
            codec: Some(AudioCodec::Opus),
            detail: "bad packet".to_string(),
            recoverable: false,
        }
        .to_dto();
        assert_eq!(decode_with_codec.code, PlaybackErrorCode::DecodeFailed);
        assert_eq!(decode_with_codec.codec.as_deref(), Some("OPUS"));
        assert!(!decode_with_codec.recoverable);

        let decode_no_codec = PlaybackError::DecodeFailed {
            codec: None,
            detail: "probe failed".to_string(),
            recoverable: false,
        }
        .to_dto();
        assert_eq!(decode_no_codec.codec, None);

        let output_dto = PlaybackError::AudioOutputUnavailable {
            detail: "no device".to_string(),
            recoverable: true,
        }
        .to_dto();
        assert_eq!(output_dto.code, PlaybackErrorCode::AudioOutputUnavailable);
        assert_eq!(output_dto.message, "no device");

        let focus_dto = PlaybackError::AudioFocusDenied { recoverable: true }.to_dto();
        assert_eq!(focus_dto.code, PlaybackErrorCode::AudioFocusDenied);
        assert_eq!(focus_dto.message, "Audio focus denied");

        let queue_dto = PlaybackError::InvalidQueueIndex {
            requested: 4,
            queue_len: 2,
            recoverable: true,
        }
        .to_dto();
        assert_eq!(queue_dto.code, PlaybackErrorCode::InvalidQueueIndex);
        assert!(queue_dto.message.contains("4"));

        let storage_dto = PlaybackError::StorageFailure {
            operation: "save".to_string(),
            detail: "io error".to_string(),
            recoverable: false,
        }
        .to_dto();
        assert_eq!(storage_dto.code, PlaybackErrorCode::StorageFailure);
        assert_eq!(storage_dto.message, "io error");

        let lyrics_dto = PlaybackError::LyricsUnavailable {
            track_id,
            reason: "none found".to_string(),
            recoverable: true,
        }
        .to_dto();
        assert_eq!(lyrics_dto.code, PlaybackErrorCode::LyricsUnavailable);
        assert_eq!(lyrics_dto.message, "none found");

        let invariant_dto = PlaybackError::InternalInvariantViolation {
            detail: "broken".to_string(),
            recoverable: false,
        }
        .to_dto();
        assert_eq!(
            invariant_dto.code,
            PlaybackErrorCode::InternalInvariantViolation
        );
        assert_eq!(invariant_dto.message, "broken");
    }
}
