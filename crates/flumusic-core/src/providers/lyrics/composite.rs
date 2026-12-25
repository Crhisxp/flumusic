use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::{LyricsLine, LyricsSource, PlaybackError, Track};
use crate::storage::MetadataSyncProvider;

use super::LyricsProvider;

/// Orchestrates cached lyrics lookup with an ordered fallback chain of providers.
pub struct CompositeLyricsProvider {
    providers: Vec<Arc<dyn LyricsProvider>>,
    cache: Arc<dyn MetadataSyncProvider>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl CompositeLyricsProvider {
    pub fn new(
        providers: Vec<Arc<dyn LyricsProvider>>,
        cache: Arc<dyn MetadataSyncProvider>,
    ) -> Self {
        Self::with_clock(providers, cache, Arc::new(system_epoch_ms))
    }

    pub fn with_clock(
        providers: Vec<Arc<dyn LyricsProvider>>,
        cache: Arc<dyn MetadataSyncProvider>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            providers,
            cache,
            clock,
        }
    }
}

impl LyricsProvider for CompositeLyricsProvider {
    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let now_ms = (self.clock)();

        if let Some(cached) = self.cache.load_lyrics_cache(&track.id, now_ms)? {
            return Ok(cached);
        }

        let mut last_reason: Option<String> = None;

        for provider in &self.providers {
            match provider.fetch_lyrics(track) {
                Ok((lines, source)) if !lines.is_empty() => {
                    self.cache
                        .save_lyrics_cache(&track.id, source, &lines, now_ms)?;
                    return Ok((lines, source));
                }
                Ok(_) => {
                    last_reason = Some("provider returned empty lyrics".to_string());
                }
                Err(err @ PlaybackError::RateLimited { .. }) => {
                    return Err(err);
                }
                Err(err) => {
                    last_reason = Some(err.to_string());
                }
            }
        }

        Err(PlaybackError::LyricsUnavailable {
            track_id: track.id.clone(),
            reason: last_reason.unwrap_or_else(|| "no lyrics providers configured".to_string()),
            recoverable: true,
        })
    }
}

fn system_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Mutex;

    use crate::domain::{ProviderId, TrackId};
    use crate::storage::{SqliteMetadataStore, LYRICS_CACHE_TTL_MS};

    use super::*;

    type StubResult = Result<(Vec<LyricsLine>, LyricsSource), PlaybackError>;

    struct StubLyricsProvider {
        calls: AtomicUsize,
        result: Mutex<Option<StubResult>>,
    }

    impl StubLyricsProvider {
        fn new(result: StubResult) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                result: Mutex::new(Some(result)),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl LyricsProvider for StubLyricsProvider {
        fn fetch_lyrics(
            &self,
            _track: &Track,
        ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.result.lock().unwrap().clone().unwrap()
        }
    }

    fn sample_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "track-1".to_string(),
            },
            title: "Test Track".to_string(),
            artist: "Test Artist".to_string(),
            album: None,
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        }
    }

    fn sample_lines(text: &str) -> Vec<LyricsLine> {
        vec![LyricsLine {
            start_ms: 1_000,
            end_ms: None,
            text: text.to_string(),
            words: None,
        }]
    }

    #[test]
    fn cache_hit_avoids_provider_calls_and_expiry_refetches() {
        let now = Arc::new(AtomicU64::new(1_000));
        let now_clone = Arc::clone(&now);
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let primary = Arc::new(StubLyricsProvider::new(Ok((
            sample_lines("Cached line"),
            LyricsSource::Lrclib,
        ))));

        let composite = CompositeLyricsProvider::with_clock(
            vec![primary.clone()],
            cache,
            Arc::new(move || now_clone.load(Ordering::SeqCst)),
        );
        let track = sample_track();

        let (lines, source) = composite.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Lrclib);
        assert_eq!(lines[0].text, "Cached line");
        assert_eq!(primary.call_count(), 1);

        // Within 30-day TTL: served from cache with 0 additional provider calls.
        now.store(1_000 + LYRICS_CACHE_TTL_MS - 1, Ordering::SeqCst);
        let (lines2, source2) = composite.fetch_lyrics(&track).unwrap();
        assert_eq!(source2, LyricsSource::Lrclib);
        assert_eq!(lines2[0].text, "Cached line");
        assert_eq!(primary.call_count(), 1);

        // After TTL expires: refetches from provider.
        now.store(1_000 + LYRICS_CACHE_TTL_MS, Ordering::SeqCst);
        let _ = composite.fetch_lyrics(&track).unwrap();
        assert_eq!(primary.call_count(), 2);
    }

    #[test]
    fn falls_back_from_failing_or_empty_primary_to_secondary() {
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let track = sample_track();

        let primary_err = Arc::new(StubLyricsProvider::new(Err(
            PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "not found".to_string(),
                recoverable: true,
            },
        )));
        let secondary = Arc::new(StubLyricsProvider::new(Ok((
            sample_lines("From secondary"),
            LyricsSource::Embedded,
        ))));

        let composite =
            CompositeLyricsProvider::new(vec![primary_err.clone(), secondary.clone()], cache);
        let (lines, source) = composite.fetch_lyrics(&track).unwrap();
        assert_eq!(source, LyricsSource::Embedded);
        assert_eq!(lines[0].text, "From secondary");
        assert_eq!(primary_err.call_count(), 1);
        assert_eq!(secondary.call_count(), 1);

        let cache2 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let empty_primary = Arc::new(StubLyricsProvider::new(Ok((
            Vec::new(),
            LyricsSource::Lrclib,
        ))));
        let secondary2 = Arc::new(StubLyricsProvider::new(Ok((
            sample_lines("After empty"),
            LyricsSource::Lrclib,
        ))));
        let composite2 = CompositeLyricsProvider::new(vec![empty_primary, secondary2], cache2);
        let (lines, _) = composite2.fetch_lyrics(&track).unwrap();
        assert_eq!(lines[0].text, "After empty");
    }

    #[test]
    fn rate_limited_short_circuits_chain_immediately() {
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let primary = Arc::new(StubLyricsProvider::new(Err(PlaybackError::RateLimited {
            provider: ProviderId::YouTube,
            retry_after_ms: Some(30_000),
            recoverable: true,
        })));
        let secondary = Arc::new(StubLyricsProvider::new(Ok((
            sample_lines("Should not be called"),
            LyricsSource::Embedded,
        ))));

        let composite =
            CompositeLyricsProvider::new(vec![primary.clone(), secondary.clone()], cache);
        let err = composite.fetch_lyrics(&sample_track()).unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(30_000),
                recoverable: true,
            }
        );
        assert_eq!(primary.call_count(), 1);
        assert_eq!(secondary.call_count(), 0);
    }

    #[test]
    fn empty_chain_or_all_providers_failing_returns_lyrics_unavailable() {
        let track = sample_track();
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());

        let empty_composite = CompositeLyricsProvider::new(Vec::new(), cache.clone());
        let err = empty_composite.fetch_lyrics(&track).unwrap_err();
        assert!(matches!(
            err,
            PlaybackError::LyricsUnavailable {
                recoverable: true,
                ..
            }
        ));

        let failing = Arc::new(StubLyricsProvider::new(Err(
            PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "boom".to_string(),
                recoverable: true,
            },
        )));
        let failing_composite = CompositeLyricsProvider::new(vec![failing], cache);
        let err = failing_composite.fetch_lyrics(&track).unwrap_err();
        assert!(matches!(
            err,
            PlaybackError::LyricsUnavailable {
                reason,
                recoverable: true,
                ..
            } if reason.contains("boom")
        ));
    }
}
