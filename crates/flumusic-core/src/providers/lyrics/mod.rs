pub mod better_lyrics;
pub mod composite;
pub mod kugou;
pub mod lrc;
pub mod lrc_red;
pub mod lrclib;
pub mod lyrics_plus;
pub mod netease;
pub mod normalize;
pub mod romanizer_local;
pub mod translate;
pub mod unison;
pub mod youtube_transcript;

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};

/// Default HTTP connect/read timeout (4 seconds) for individual lyrics providers.
pub const DEFAULT_LYRICS_PROVIDER_TIMEOUT_MS: u64 = 4_000;

pub use better_lyrics::{BetterLyricsProvider, BETTER_LYRICS_BASE_URL};
pub use composite::CompositeLyricsProvider;
pub use kugou::{KuGouLyricsProvider, KUGOU_BASE_URL, KUGOU_DURATION_TOLERANCE_MS};
pub use lrc::{
    lyrics_kind_rank, parse_krc_lyrics, parse_lrc, parse_lyrics_payload, parse_plain_lyrics,
    parse_ttml_lyrics, parse_yrc_lyrics, strip_leading_metadata_lines, timestamps_fit_duration,
};
pub use lrc_red::{
    LrcRedProvider, LRC_RED_BASE_URL, LRC_RED_DURATION_TOLERANCE_MS, LRC_RED_STRICT_DURATION_MS,
};
pub use lrclib::{LrclibProvider, LRCLIB_BASE_URL, LRCLIB_USER_AGENT};
pub use lyrics_plus::{LyricsPlusProvider, LYRICS_PLUS_MIRRORS};
pub use netease::{NetEaseLyricsProvider, NETEASE_BASE_URL, NETEASE_DURATION_TOLERANCE_MS};
pub use normalize::{
    canonical_lyrics_cache_key, is_duration_within_tolerance, is_version_compatible,
    normalize_artist, normalize_artist_for_enhanced_search, normalize_artist_for_lyrics,
    normalize_title, normalize_title_for_enhanced_search, normalize_title_for_lyrics,
    normalize_title_for_lyrics_with_artist, DURATION_TOLERANCE_MS,
};
pub use romanizer_local::{
    contains_kanji_or_hanzi, romanize_line_local, romanize_lines_local, LocalRomanizationOutcome,
};
pub use translate::{
    detect_script_source_lang, has_non_latin_letters, hash_lyrics_lines, is_skippable_lyric_line,
    LyricsTranslator, ProviderCooldowns, TranslateProvider, DEFAULT_CHUNK_MAX_ENCODED_BYTES,
    DEFAULT_CHUNK_MAX_LINES, DEFAULT_CJK_ROMANIZE_MAX_ENCODED_BYTES,
    DEFAULT_CJK_ROMANIZE_MAX_LINES, DEFAULT_PROVIDER_COOLDOWN_MS, DEFAULT_TRANSLATE_TIMEOUT_MS,
    GOOGLE_TRANSLATE_CLIENTS5_URL, GOOGLE_TRANSLATE_GTX_URL, PUA_LINE_DELIMITER,
    UNISON_TRANSLATE_URL,
};
pub use unison::{UnisonLyricsProvider, UNISON_BASE_URL};
pub use youtube_transcript::{parse_json3_transcript, YouTubeTranscriptProvider};

/// Contract for fetching synchronized or plain lyrics for a canonical `Track`.
pub trait LyricsProvider: Send + Sync {
    /// Human-readable provider identifier used in safe diagnostic logs.
    fn provider_name(&self) -> &'static str {
        "Unknown"
    }

    fn fetch_lyrics(&self, track: &Track)
        -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError>;

    /// Fetches a 3-tier [`LyricsPayload`] (`Enhanced` / `Synced` / `Plain` / `None`).
    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        match self.fetch_lyrics(track) {
            Ok((lines, source)) => {
                let kind = if lines.is_empty() {
                    LyricsKind::None
                } else if lines
                    .iter()
                    .any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
                {
                    LyricsKind::Enhanced
                } else {
                    LyricsKind::Synced
                };
                Ok(LyricsPayload {
                    kind,
                    source,
                    lines,
                })
            }
            Err(PlaybackError::LyricsUnavailable { .. }) => Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::{LyricsWord, ProviderId, TrackId};

    use super::*;

    struct LegacyOnlyProvider {
        result: Result<(Vec<LyricsLine>, LyricsSource), PlaybackError>,
    }

    impl LyricsProvider for LegacyOnlyProvider {
        fn fetch_lyrics(
            &self,
            _track: &Track,
        ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
            self.result.clone()
        }
    }

    fn track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "t-1".to_string(),
            },
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn default_fetch_lyrics_payload_maps_enhanced_synced_empty_unavailable_and_rate_limit() {
        let track = track();

        let enhanced_provider = LegacyOnlyProvider {
            result: Ok((
                vec![LyricsLine {
                    start_ms: 0,
                    end_ms: Some(1_000),
                    text: "Hi".to_string(),
                    words: Some(vec![LyricsWord {
                        start_ms: 0,
                        end_ms: 1_000,
                        text: "Hi".to_string(),
                    }]),
                }],
                LyricsSource::Lrclib,
            )),
        };
        assert_eq!(enhanced_provider.provider_name(), "Unknown");
        assert_eq!(
            enhanced_provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::Enhanced
        );

        let synced_provider = LegacyOnlyProvider {
            result: Ok((
                vec![LyricsLine {
                    start_ms: 0,
                    end_ms: None,
                    text: "Hi".to_string(),
                    words: None,
                }],
                LyricsSource::Embedded,
            )),
        };
        assert_eq!(
            synced_provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::Synced
        );

        let empty_provider = LegacyOnlyProvider {
            result: Ok((Vec::new(), LyricsSource::Lrclib)),
        };
        assert_eq!(
            empty_provider.fetch_lyrics_payload(&track).unwrap().kind,
            LyricsKind::None
        );

        let unavailable_provider = LegacyOnlyProvider {
            result: Err(PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "missing".to_string(),
                recoverable: true,
            }),
        };
        let none_payload = unavailable_provider.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(none_payload.kind, LyricsKind::None);
        assert_eq!(none_payload.source, LyricsSource::None);

        let rate_limited = LegacyOnlyProvider {
            result: Err(PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(10_000),
                recoverable: true,
            }),
        };
        assert!(matches!(
            rate_limited.fetch_lyrics_payload(&track),
            Err(PlaybackError::RateLimited { .. })
        ));
    }
}
