use std::fmt;

use super::types::{AudioCodec, ProviderId, TrackId};

/// Transparent, FFI-safe classification of playback and source resolution failures.
///
/// Prevents opaque Rust errors from collapsing into a generic `"track error"` in UI layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackErrorCode {
    LoginRequired,
    PremiumRequired,
    AgeRestricted,
    GeoBlocked,
    BotCheck,
    RateLimited,
    StreamExpired,
    NetworkUnavailable,
    SourceResolutionFailed,
    DecodeFailed,
    AudioOutputUnavailable,
    AudioFocusDenied,
    InvalidQueueIndex,
    StorageFailure,
    LyricsUnavailable,
    InternalInvariantViolation,
}

/// Transparent FFI DTO describing a [`PlaybackError`] with structured cause and retry hints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackErrorDto {
    pub code: PlaybackErrorCode,
    pub message: String,
    pub recoverable: bool,
    pub retry_after_ms: Option<u64>,
    pub codec: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackError {
    NetworkUnavailable {
        detail: String,
        recoverable: bool,
    },
    StreamExpired {
        track_id: TrackId,
        recoverable: bool,
    },
    SourceResolutionFailed {
        provider: ProviderId,
        detail: String,
        recoverable: bool,
    },
    RateLimited {
        provider: ProviderId,
        retry_after_ms: Option<u64>,
        recoverable: bool,
    },
    DecodeFailed {
        codec: Option<AudioCodec>,
        detail: String,
        recoverable: bool,
    },
    AudioOutputUnavailable {
        detail: String,
        recoverable: bool,
    },
    AudioFocusDenied {
        recoverable: bool,
    },
    InvalidQueueIndex {
        requested: usize,
        queue_len: usize,
        recoverable: bool,
    },
    StorageFailure {
        operation: String,
        detail: String,
        recoverable: bool,
    },
    LyricsUnavailable {
        track_id: TrackId,
        reason: String,
        recoverable: bool,
    },
    InternalInvariantViolation {
        detail: String,
        recoverable: bool,
    },
}

impl fmt::Display for PlaybackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NetworkUnavailable { detail, .. } => {
                write!(f, "network unavailable: {detail}")
            }
            Self::StreamExpired { track_id, .. } => {
                write!(
                    f,
                    "stream expired for {:?}:{}",
                    track_id.provider, track_id.external_id
                )
            }
            Self::SourceResolutionFailed {
                provider, detail, ..
            } => {
                write!(f, "source resolution failed for {provider:?}: {detail}")
            }
            Self::RateLimited {
                provider,
                retry_after_ms,
                ..
            } => match retry_after_ms {
                Some(ms) => write!(f, "rate limited by {provider:?} (retry after {ms} ms)"),
                None => write!(f, "rate limited by {provider:?}"),
            },
            Self::DecodeFailed { codec, detail, .. } => match codec {
                Some(c) => write!(f, "decode failed ({c:?}): {detail}"),
                None => write!(f, "decode failed: {detail}"),
            },
            Self::AudioOutputUnavailable { detail, .. } => {
                write!(f, "audio output unavailable: {detail}")
            }
            Self::AudioFocusDenied { .. } => {
                write!(f, "audio focus denied")
            }
            Self::InvalidQueueIndex {
                requested,
                queue_len,
                ..
            } => {
                write!(
                    f,
                    "invalid queue index {requested} for queue length {queue_len}"
                )
            }
            Self::StorageFailure {
                operation, detail, ..
            } => {
                write!(f, "storage failure during {operation}: {detail}")
            }
            Self::LyricsUnavailable {
                track_id, reason, ..
            } => {
                write!(
                    f,
                    "lyrics unavailable for {:?}:{}: {reason}",
                    track_id.provider, track_id.external_id
                )
            }
            Self::InternalInvariantViolation { detail, .. } => {
                write!(f, "internal invariant violation: {detail}")
            }
        }
    }
}

impl std::error::Error for PlaybackError {}

/// Canonical domain error alias matching [`PlaybackError`].
pub type DomainError = PlaybackError;

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    fn sample_track_id() -> TrackId {
        TrackId {
            provider: ProviderId::YouTube,
            external_id: "vid-123".to_string(),
        }
    }

    #[test]
    fn display_and_error_trait_cover_all_variants() {
        let track_id = sample_track_id();
        let errors = [
            PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            },
            PlaybackError::StreamExpired {
                track_id: track_id.clone(),
                recoverable: true,
            },
            PlaybackError::SourceResolutionFailed {
                provider: ProviderId::Qobuz,
                detail: "404".to_string(),
                recoverable: false,
            },
            PlaybackError::RateLimited {
                provider: ProviderId::Tidal,
                retry_after_ms: Some(5000),
                recoverable: true,
            },
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: None,
                recoverable: true,
            },
            PlaybackError::DecodeFailed {
                codec: Some(AudioCodec::Flac),
                detail: "corrupt frame".to_string(),
                recoverable: false,
            },
            PlaybackError::DecodeFailed {
                codec: None,
                detail: "unknown header".to_string(),
                recoverable: false,
            },
            PlaybackError::AudioOutputUnavailable {
                detail: "no sink".to_string(),
                recoverable: true,
            },
            PlaybackError::AudioFocusDenied { recoverable: true },
            PlaybackError::InvalidQueueIndex {
                requested: 5,
                queue_len: 2,
                recoverable: true,
            },
            PlaybackError::StorageFailure {
                operation: "insert_playlist".to_string(),
                detail: "disk full".to_string(),
                recoverable: false,
            },
            PlaybackError::LyricsUnavailable {
                track_id,
                reason: "not found".to_string(),
                recoverable: true,
            },
            PlaybackError::InternalInvariantViolation {
                detail: "bad state".to_string(),
                recoverable: false,
            },
        ];

        for err in &errors {
            let msg = err.to_string();
            assert!(!msg.is_empty());
            assert!(err.source().is_none());
        }

        assert!(errors[9]
            .to_string()
            .contains("invalid queue index 5 for queue length 2"));
        assert!(errors[3].to_string().contains("5000 ms"));
        assert!(errors[4].to_string().contains("rate limited by YouTube"));
    }
}
