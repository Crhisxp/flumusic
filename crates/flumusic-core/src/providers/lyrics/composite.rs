use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::logging;
use crate::storage::MetadataSyncProvider;

use super::lrc::{lyrics_kind_rank, strip_leading_metadata_lines, timestamps_fit_duration};
use super::normalize::canonical_lyrics_cache_key;
use super::LyricsProvider;

/// Orchestrates cached lyrics lookup across sequential or parallel-wave fallback providers.
pub struct CompositeLyricsProvider {
    waves: Vec<Vec<Arc<dyn LyricsProvider>>>,
    cache: Arc<dyn MetadataSyncProvider>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    prefer_word_by_word: bool,
}

impl CompositeLyricsProvider {
    /// Creates a sequential [`CompositeLyricsProvider`] where each provider runs in its own wave.
    pub fn new(
        providers: Vec<Arc<dyn LyricsProvider>>,
        cache: Arc<dyn MetadataSyncProvider>,
    ) -> Self {
        Self::with_clock(providers, cache, Arc::new(system_epoch_ms))
    }

    /// Creates a sequential [`CompositeLyricsProvider`] with a custom clock.
    pub fn with_clock(
        providers: Vec<Arc<dyn LyricsProvider>>,
        cache: Arc<dyn MetadataSyncProvider>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        let waves = providers.into_iter().map(|p| vec![p]).collect();
        Self::with_waves_and_clock(waves, cache, clock)
    }

    /// Creates a [`CompositeLyricsProvider`] executing each wave concurrently via `std::thread::scope`.
    pub fn new_parallel_waves(
        waves: Vec<Vec<Arc<dyn LyricsProvider>>>,
        cache: Arc<dyn MetadataSyncProvider>,
    ) -> Self {
        Self::with_waves_and_clock(waves, cache, Arc::new(system_epoch_ms))
    }

    /// Creates a parallel-wave [`CompositeLyricsProvider`] with a custom clock.
    pub fn with_waves_and_clock(
        waves: Vec<Vec<Arc<dyn LyricsProvider>>>,
        cache: Arc<dyn MetadataSyncProvider>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            waves,
            cache,
            clock,
            prefer_word_by_word: true,
        }
    }

    /// Configures whether the cascade continues probing subsequent waves for `Enhanced`
    /// (word-by-word) lyrics even after an earlier wave returns `Synced` (line-by-line).
    pub fn with_prefer_word_by_word(mut self, prefer: bool) -> Self {
        self.prefer_word_by_word = prefer;
        self
    }
}

impl LyricsProvider for CompositeLyricsProvider {
    fn provider_name(&self) -> &'static str {
        "CompositeLyrics"
    }

    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let started = Instant::now();
        let now_ms = (self.clock)();

        if let Some((cached_lines, cached_source)) =
            self.cache.load_lyrics_cache(&track.id, now_ms)?
        {
            let cleaned = strip_leading_metadata_lines(cached_lines);
            if !cleaned.is_empty() {
                logging::info(&format!(
                    "lyrics resolved provider=SQLiteCache kind={:?} lines={} cache_hit=true elapsed_ms={}",
                    LyricsKind::Synced,
                    cleaned.len(),
                    started.elapsed().as_millis()
                ));
                return Ok((cleaned, cached_source));
            }
        }

        let mut last_reason: Option<String> = None;

        for provider in self.waves.iter().flatten() {
            let probe_started = Instant::now();
            let provider_name = provider.provider_name();
            match provider.fetch_lyrics(track) {
                Ok((lines, source)) if !lines.is_empty() => {
                    let line_count = lines.len();
                    logging::debug(&format!(
                        "lyrics probe provider={} kind={:?} lines={} elapsed_ms={}",
                        provider_name,
                        LyricsKind::Synced,
                        line_count,
                        probe_started.elapsed().as_millis()
                    ));
                    self.cache
                        .save_lyrics_cache(&track.id, source, &lines, now_ms)?;
                    logging::info(&format!(
                        "lyrics resolved provider={} kind={:?} lines={} cache_hit=false elapsed_ms={}",
                        provider_name,
                        LyricsKind::Synced,
                        line_count,
                        started.elapsed().as_millis()
                    ));
                    return Ok((lines, source));
                }
                Ok(_) => {
                    logging::debug(&format!(
                        "lyrics probe provider={} kind={:?} lines=0 elapsed_ms={}",
                        provider_name,
                        LyricsKind::None,
                        probe_started.elapsed().as_millis()
                    ));
                    last_reason = Some("provider returned empty lyrics".to_string());
                }
                Err(err @ PlaybackError::RateLimited { .. }) => {
                    logging::debug(&format!(
                        "lyrics probe provider={} error={} elapsed_ms={}",
                        provider_name,
                        logging::playback_error_variant(&err),
                        probe_started.elapsed().as_millis()
                    ));
                    logging::info(&format!(
                        "lyrics resolved provider=None kind=None lines=0 cache_hit=false error={} elapsed_ms={}",
                        logging::playback_error_variant(&err),
                        started.elapsed().as_millis()
                    ));
                    return Err(err);
                }
                Err(err) => {
                    logging::debug(&format!(
                        "lyrics probe provider={} error={} elapsed_ms={}",
                        provider_name,
                        logging::playback_error_variant(&err),
                        probe_started.elapsed().as_millis()
                    ));
                    last_reason = Some(err.to_string());
                }
            }
        }

        logging::info(&format!(
            "lyrics resolved provider=None kind=None lines=0 cache_hit=false elapsed_ms={}",
            started.elapsed().as_millis()
        ));

        Err(PlaybackError::LyricsUnavailable {
            track_id: track.id.clone(),
            reason: last_reason.unwrap_or_else(|| "no lyrics providers configured".to_string()),
            recoverable: true,
        })
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let started = Instant::now();
        let now_ms = (self.clock)();
        let canonical_key =
            canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);

        if let Some(mut cached) = self
            .cache
            .load_canonical_lyrics_cache(&canonical_key, now_ms)?
        {
            if cached.kind != LyricsKind::None {
                cached.lines = strip_leading_metadata_lines(cached.lines);
                if cached.lines.is_empty() {
                    cached.kind = LyricsKind::None;
                    cached.source = LyricsSource::None;
                }
            }
            logging::info(&format!(
                "lyrics resolved provider=SQLiteCache kind={:?} lines={} cache_hit=true elapsed_ms={}",
                cached.kind,
                cached.lines.len(),
                started.elapsed().as_millis()
            ));
            return Ok(cached);
        }

        let mut best_payload: Option<LyricsPayload> = None;
        let mut winning_provider: Option<&'static str> = None;
        let mut last_transient_error: Option<PlaybackError> = None;

        for wave in &self.waves {
            if wave.is_empty() {
                continue;
            }

            let wave_results = probe_wave(wave, track);
            let mut wave_rate_limited: Option<PlaybackError> = None;

            for (provider_name, result, elapsed_ms) in wave_results {
                match result {
                    Ok(payload) if payload.kind != LyricsKind::None => {
                        if matches!(payload.kind, LyricsKind::Enhanced | LyricsKind::Synced)
                            && !timestamps_fit_duration(&payload.lines, track.duration_ms)
                        {
                            logging::debug(&format!(
                                "lyrics probe provider={} kind={:?} lines={} rejected=duration_mismatch elapsed_ms={}",
                                provider_name,
                                payload.kind,
                                payload.lines.len(),
                                elapsed_ms
                            ));
                            continue;
                        }
                        logging::debug(&format!(
                            "lyrics probe provider={} kind={:?} lines={} elapsed_ms={}",
                            provider_name,
                            payload.kind,
                            payload.lines.len(),
                            elapsed_ms
                        ));
                        let rank = lyrics_kind_rank(payload.kind);
                        let best_rank = best_payload
                            .as_ref()
                            .map_or(0, |existing| lyrics_kind_rank(existing.kind));
                        if rank > best_rank {
                            best_payload = Some(payload);
                            winning_provider = Some(provider_name);
                        }
                    }
                    Ok(payload) => {
                        logging::debug(&format!(
                            "lyrics probe provider={} kind={:?} lines={} elapsed_ms={}",
                            provider_name,
                            payload.kind,
                            payload.lines.len(),
                            elapsed_ms
                        ));
                    }
                    Err(err @ PlaybackError::RateLimited { .. }) => {
                        logging::debug(&format!(
                            "lyrics probe provider={} error={} elapsed_ms={}",
                            provider_name,
                            logging::playback_error_variant(&err),
                            elapsed_ms
                        ));
                        if wave_rate_limited.is_none() {
                            wave_rate_limited = Some(err.clone());
                        }
                        last_transient_error = Some(err);
                    }
                    Err(PlaybackError::LyricsUnavailable { .. }) => {
                        logging::debug(&format!(
                            "lyrics probe provider={} kind={:?} lines=0 elapsed_ms={}",
                            provider_name,
                            LyricsKind::None,
                            elapsed_ms
                        ));
                    }
                    Err(err) => {
                        logging::debug(&format!(
                            "lyrics probe provider={} error={} elapsed_ms={}",
                            provider_name,
                            logging::playback_error_variant(&err),
                            elapsed_ms
                        ));
                        last_transient_error = Some(err);
                    }
                }
            }

            let satisfied = best_payload.as_ref().is_some_and(|payload| {
                if self.prefer_word_by_word {
                    payload.kind == LyricsKind::Enhanced
                } else {
                    matches!(payload.kind, LyricsKind::Enhanced | LyricsKind::Synced)
                }
            });
            if satisfied {
                break;
            }
            if best_payload.is_none() {
                if let Some(rate_err) = wave_rate_limited {
                    logging::info(&format!(
                        "lyrics resolved provider=None kind=None lines=0 cache_hit=false error={} elapsed_ms={}",
                        logging::playback_error_variant(&rate_err),
                        started.elapsed().as_millis()
                    ));
                    return Err(rate_err);
                }
            }
        }

        if let Some(payload) = best_payload {
            self.cache
                .save_canonical_lyrics_cache(&canonical_key, &payload, now_ms)?;
            self.cache
                .save_lyrics_cache(&track.id, payload.source, &payload.lines, now_ms)?;
            logging::info(&format!(
                "lyrics resolved provider={} kind={:?} lines={} cache_hit=false elapsed_ms={}",
                winning_provider.unwrap_or("Unknown"),
                payload.kind,
                payload.lines.len(),
                started.elapsed().as_millis()
            ));
            return Ok(payload);
        }

        if let Some(err) = last_transient_error {
            logging::info(&format!(
                "lyrics resolved provider=None kind=None lines=0 cache_hit=false error={} elapsed_ms={}",
                logging::playback_error_variant(&err),
                started.elapsed().as_millis()
            ));
            return Err(err);
        }

        let empty_payload = LyricsPayload {
            kind: LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        };
        self.cache
            .save_canonical_lyrics_cache(&canonical_key, &empty_payload, now_ms)?;
        logging::info(&format!(
            "lyrics resolved provider=None kind=None lines=0 cache_hit=false elapsed_ms={}",
            started.elapsed().as_millis()
        ));
        Ok(empty_payload)
    }
}

fn probe_wave(
    wave: &[Arc<dyn LyricsProvider>],
    track: &Track,
) -> Vec<(&'static str, Result<LyricsPayload, PlaybackError>, u128)> {
    if wave.len() <= 1 {
        return wave
            .iter()
            .map(|provider| {
                let probe_started = Instant::now();
                let res = provider.fetch_lyrics_payload(track);
                (
                    provider.provider_name(),
                    res,
                    probe_started.elapsed().as_millis(),
                )
            })
            .collect();
    }

    std::thread::scope(|scope| {
        let handles: Vec<_> = wave
            .iter()
            .map(|provider| {
                scope.spawn(move || {
                    let probe_started = Instant::now();
                    let res = provider.fetch_lyrics_payload(track);
                    (
                        provider.provider_name(),
                        res,
                        probe_started.elapsed().as_millis(),
                    )
                })
            })
            .collect();

        handles
            .into_iter()
            .map(|handle| match handle.join() {
                Ok(entry) => entry,
                Err(_) => (
                    "Unknown",
                    Err(PlaybackError::InternalInvariantViolation {
                        detail: "lyrics provider thread panicked".to_string(),
                        recoverable: true,
                    }),
                    0,
                ),
            })
            .collect()
    })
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
    use crate::storage::{SqliteMetadataStore, LYRICS_CACHE_TTL_MS, LYRICS_NEGATIVE_CACHE_TTL_MS};

    use super::*;

    type StubResult = Result<(Vec<LyricsLine>, LyricsSource), PlaybackError>;

    struct StubLyricsProvider {
        name: &'static str,
        calls: AtomicUsize,
        result: Mutex<Option<StubResult>>,
        payload_result: Mutex<Option<Result<LyricsPayload, PlaybackError>>>,
    }

    impl StubLyricsProvider {
        fn new(result: StubResult) -> Self {
            Self {
                name: "Stub",
                calls: AtomicUsize::new(0),
                result: Mutex::new(Some(result)),
                payload_result: Mutex::new(None),
            }
        }

        fn with_payload(result: Result<LyricsPayload, PlaybackError>) -> Self {
            Self {
                name: "Stub",
                calls: AtomicUsize::new(0),
                result: Mutex::new(None),
                payload_result: Mutex::new(Some(result)),
            }
        }

        fn named_payload(name: &'static str, result: Result<LyricsPayload, PlaybackError>) -> Self {
            Self {
                name,
                calls: AtomicUsize::new(0),
                result: Mutex::new(None),
                payload_result: Mutex::new(Some(result)),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl LyricsProvider for StubLyricsProvider {
        fn provider_name(&self) -> &'static str {
            self.name
        }

        fn fetch_lyrics(
            &self,
            _track: &Track,
        ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.result.lock().unwrap().clone().unwrap()
        }

        fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
            if let Some(res) = self.payload_result.lock().unwrap().clone() {
                self.calls.fetch_add(1, Ordering::SeqCst);
                return res;
            }
            let (lines, source) = self.fetch_lyrics(track)?;
            Ok(LyricsPayload {
                kind: if lines.is_empty() {
                    LyricsKind::None
                } else {
                    LyricsKind::Synced
                },
                source,
                lines,
            })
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

    #[test]
    fn fetch_lyrics_payload_caches_positively_and_negatively_by_canonical_key() {
        let now = Arc::new(AtomicU64::new(10_000));
        let now_clone = Arc::clone(&now);
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let provider = Arc::new(StubLyricsProvider::with_payload(Ok(LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 0,
                end_ms: None,
                text: "Plain line".to_string(),
                words: None,
            }],
        })));
        let composite = CompositeLyricsProvider::with_clock(
            vec![provider.clone()],
            cache.clone(),
            Arc::new(move || now_clone.load(Ordering::SeqCst)),
        );

        let track_a = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-a".to_string(),
            },
            title: "Song Title (feat. Guest) (Official Video)".to_string(),
            artist: "Main Artist - Topic".to_string(),
            album: None,
            duration_ms: 180_000,
            artwork_url: None,
            explicit: false,
        };
        let track_b = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-b".to_string(),
            },
            title: "Song Title [HD]".to_string(),
            artist: "Main Artist feat. Guest".to_string(),
            album: None,
            duration_ms: 181_000,
            artwork_url: None,
            explicit: false,
        };

        let p1 = composite.fetch_lyrics_payload(&track_a).unwrap();
        assert_eq!(p1.kind, LyricsKind::Plain);
        assert_eq!(provider.call_count(), 1);

        // Different track_id with same canonical key hits cache with 0 network calls
        let p2 = composite.fetch_lyrics_payload(&track_b).unwrap();
        assert_eq!(p2, p1);
        assert_eq!(provider.call_count(), 1);

        // Negative caching (7 days)
        let neg_provider = Arc::new(StubLyricsProvider::with_payload(Ok(LyricsPayload {
            kind: LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        })));
        let now_neg = Arc::new(AtomicU64::new(50_000));
        let now_neg_clone = Arc::clone(&now_neg);
        let neg_composite = CompositeLyricsProvider::with_clock(
            vec![neg_provider.clone()],
            cache,
            Arc::new(move || now_neg_clone.load(Ordering::SeqCst)),
        );
        let missing = sample_track();
        let n1 = neg_composite.fetch_lyrics_payload(&missing).unwrap();
        assert_eq!(n1.kind, LyricsKind::None);
        assert_eq!(neg_provider.call_count(), 1);

        now_neg.store(50_000 + LYRICS_NEGATIVE_CACHE_TTL_MS - 1, Ordering::SeqCst);
        let n2 = neg_composite.fetch_lyrics_payload(&missing).unwrap();
        assert_eq!(n2.kind, LyricsKind::None);
        assert_eq!(neg_provider.call_count(), 1);

        now_neg.store(50_000 + LYRICS_NEGATIVE_CACHE_TTL_MS, Ordering::SeqCst);
        let _ = neg_composite.fetch_lyrics_payload(&missing).unwrap();
        assert_eq!(neg_provider.call_count(), 2);
    }

    #[test]
    fn fetch_lyrics_payload_does_not_negative_cache_network_or_rate_limit_errors() {
        let track = sample_track();
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());

        let net_err_provider = Arc::new(StubLyricsProvider::with_payload(Err(
            PlaybackError::NetworkUnavailable {
                detail: "timeout".to_string(),
                recoverable: true,
            },
        )));
        let composite = CompositeLyricsProvider::new(vec![net_err_provider.clone()], cache.clone());
        assert!(matches!(
            composite.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert!(matches!(
            composite.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        assert_eq!(net_err_provider.call_count(), 2);

        let rate_err_provider = Arc::new(StubLyricsProvider::with_payload(Err(
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(5_000),
                recoverable: true,
            },
        )));
        let rate_composite =
            CompositeLyricsProvider::new(vec![rate_err_provider.clone()], cache.clone());
        assert!(matches!(
            rate_composite.fetch_lyrics_payload(&track),
            Err(PlaybackError::RateLimited { .. })
        ));
        assert!(matches!(
            rate_composite.fetch_lyrics_payload(&track),
            Err(PlaybackError::RateLimited { .. })
        ));
        assert_eq!(rate_err_provider.call_count(), 2);

        // LyricsUnavailable from a provider falls back to next provider (not treated as transient)
        let unavail_provider = Arc::new(StubLyricsProvider::with_payload(Err(
            PlaybackError::LyricsUnavailable {
                track_id: track.id.clone(),
                reason: "not found".to_string(),
                recoverable: true,
            },
        )));
        let fallback_provider = Arc::new(StubLyricsProvider::new(Ok((
            sample_lines("Fallback synced"),
            LyricsSource::Embedded,
        ))));
        let fallback_composite =
            CompositeLyricsProvider::new(vec![unavail_provider, fallback_provider], cache);
        let fallback_res = fallback_composite.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(fallback_res.kind, LyricsKind::Synced);
        assert_eq!(fallback_res.source, LyricsSource::Embedded);
    }

    #[test]
    fn priority_cascade_short_circuits_enhanced_upgrades_synced_and_keeps_synced_on_failure() {
        use crate::domain::LyricsWord;

        let track = sample_track();
        let enhanced_payload = LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Embedded,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: Some(2_000),
                text: "Word".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 1_000,
                    end_ms: 2_000,
                    text: "Word".to_string(),
                }]),
            }],
        };
        let synced_payload = LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Lrclib,
            lines: sample_lines("Synced"),
        };
        let plain_payload = LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 0,
                end_ms: None,
                text: "Plain".to_string(),
                words: None,
            }],
        };

        // 1. Enhanced cuts off immediately without calling secondary provider
        let cache1 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let p_enh = Arc::new(StubLyricsProvider::with_payload(Ok(
            enhanced_payload.clone()
        )));
        let p_unused = Arc::new(StubLyricsProvider::with_payload(Ok(synced_payload.clone())));
        let comp1 = CompositeLyricsProvider::new(vec![p_enh.clone(), p_unused.clone()], cache1);
        let res1 = comp1.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res1.kind, LyricsKind::Enhanced);
        assert_eq!(p_enh.call_count(), 1);
        assert_eq!(p_unused.call_count(), 0);

        // 2. Synced from primary upgrades to Enhanced from secondary
        let cache2 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let p_sync = Arc::new(StubLyricsProvider::with_payload(Ok(synced_payload.clone())));
        let p_enh2 = Arc::new(StubLyricsProvider::with_payload(Ok(enhanced_payload)));
        let comp2 = CompositeLyricsProvider::new(vec![p_sync.clone(), p_enh2.clone()], cache2);
        let res2 = comp2.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res2.kind, LyricsKind::Enhanced);
        assert_eq!(res2.source, LyricsSource::Embedded);
        assert_eq!(p_sync.call_count(), 1);
        assert_eq!(p_enh2.call_count(), 1);

        // 3. Synced from primary is preserved when secondary fails with NetworkUnavailable
        let cache3 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let p_sync3 = Arc::new(StubLyricsProvider::with_payload(Ok(synced_payload.clone())));
        let p_net_err = Arc::new(StubLyricsProvider::with_payload(Err(
            PlaybackError::NetworkUnavailable {
                detail: "timeout".to_string(),
                recoverable: true,
            },
        )));
        let comp3 = CompositeLyricsProvider::new(vec![p_sync3, p_net_err], cache3);
        let res3 = comp3.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res3.kind, LyricsKind::Synced);
        assert_eq!(res3.source, LyricsSource::Lrclib);

        // 4. Plain from primary upgrades to Synced from secondary, and beats None
        let cache4 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let p_plain = Arc::new(StubLyricsProvider::with_payload(Ok(plain_payload)));
        let p_sync4 = Arc::new(StubLyricsProvider::with_payload(Ok(synced_payload)));
        let comp4 = CompositeLyricsProvider::new(vec![p_plain, p_sync4], cache4);
        let res4 = comp4.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res4.kind, LyricsKind::Synced);

        // 5. Transient error on primary + None on secondary does NOT negative cache
        let cache5 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let p_err5 = Arc::new(StubLyricsProvider::with_payload(Err(
            PlaybackError::NetworkUnavailable {
                detail: "down".to_string(),
                recoverable: true,
            },
        )));
        let p_none5 = Arc::new(StubLyricsProvider::with_payload(Ok(LyricsPayload {
            kind: LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        })));
        let comp5 = CompositeLyricsProvider::new(vec![p_err5, p_none5], cache5.clone());
        assert!(matches!(
            comp5.fetch_lyrics_payload(&track),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
        let key = canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);
        assert!(cache5
            .load_canonical_lyrics_cache(&key, 100)
            .unwrap()
            .is_none());
    }

    #[test]
    fn emits_safe_diagnostic_logs_for_probes_cache_hits_errors_and_no_secrets() {
        use crate::logging::{capture_logs, LogLevel};

        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let p_err = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Err(PlaybackError::NetworkUnavailable {
                detail: "https://secret.example/api?token=TOP_SECRET_TOKEN".to_string(),
                recoverable: true,
            }),
        ));
        let p_hit = Arc::new(StubLyricsProvider::named_payload(
            "NetEase",
            Ok(LyricsPayload {
                kind: LyricsKind::Synced,
                source: LyricsSource::Embedded,
                lines: sample_lines("Line 1"),
            }),
        ));
        let composite = CompositeLyricsProvider::new(vec![p_err, p_hit], cache.clone());
        let mut track = sample_track();
        track.title = "SecretSongTitle123".to_string();
        track.artist = "SecretArtistName456".to_string();

        // 1. Probe error on LRCLIB + winning Synced on NetEase
        let (res, logs) = capture_logs(|| composite.fetch_lyrics_payload(&track));
        assert_eq!(res.unwrap().kind, LyricsKind::Synced);
        assert!(logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Debug
                && msg.contains("lyrics probe provider=LRCLIB")
                && msg.contains("error=NetworkUnavailable")
                && msg.contains("elapsed_ms=")
        }));
        assert!(logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Debug
                && msg.contains("lyrics probe provider=NetEase")
                && msg.contains("kind=Synced")
                && msg.contains("lines=1")
                && msg.contains("elapsed_ms=")
        }));
        assert!(logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Info
                && msg.contains("lyrics resolved provider=NetEase")
                && msg.contains("kind=Synced")
                && msg.contains("lines=1")
                && msg.contains("cache_hit=false")
                && msg.contains("elapsed_ms=")
        }));

        for (_, msg) in &logs {
            assert!(!msg.contains("SecretSongTitle123"));
            assert!(!msg.contains("SecretArtistName456"));
            assert!(!msg.contains("TOP_SECRET_TOKEN"));
            assert!(!msg.contains("https://"));
        }

        // 2. Cache hit emits SQLiteCache info log with cache_hit=true
        let (cached_res, cached_logs) = capture_logs(|| composite.fetch_lyrics_payload(&track));
        assert_eq!(cached_res.unwrap().kind, LyricsKind::Synced);
        assert!(cached_logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Info
                && msg.contains("lyrics resolved provider=SQLiteCache")
                && msg.contains("kind=Synced")
                && msg.contains("lines=1")
                && msg.contains("cache_hit=true")
                && msg.contains("elapsed_ms=")
        }));

        // 3. Not found across all providers emits provider=None kind=None
        let missing_provider = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
        ));
        let empty_comp = CompositeLyricsProvider::new(vec![missing_provider], cache);
        let mut missing_track = sample_track();
        missing_track.title = "MissingTitle999".to_string();
        let (none_res, none_logs) =
            capture_logs(|| empty_comp.fetch_lyrics_payload(&missing_track));
        assert_eq!(none_res.unwrap().kind, LyricsKind::None);
        assert!(none_logs.iter().any(|(lvl, msg)| {
            *lvl == LogLevel::Info
                && msg.contains("lyrics resolved provider=None")
                && msg.contains("kind=None")
                && msg.contains("lines=0")
                && msg.contains("cache_hit=false")
                && msg.contains("elapsed_ms=")
        }));
        for (_, msg) in &none_logs {
            assert!(!msg.contains("MissingTitle999"));
        }

        // 4. Legacy fetch_lyrics also emits safe logs for hit, cache hit, and rate limit
        let legacy_comp = CompositeLyricsProvider::new(
            vec![Arc::new(StubLyricsProvider::new(Ok((
                sample_lines("Legacy"),
                LyricsSource::Lrclib,
            ))))],
            SqliteMetadataStore::open_in_memory().map(Arc::new).unwrap(),
        );
        assert_eq!(legacy_comp.provider_name(), "CompositeLyrics");
        let (legacy_res, legacy_logs) = capture_logs(|| legacy_comp.fetch_lyrics(&track));
        assert!(legacy_res.is_ok());
        assert!(legacy_logs
            .iter()
            .any(|(lvl, msg)| *lvl == LogLevel::Info && msg.contains("cache_hit=false")));
        let (_, legacy_cached_logs) = capture_logs(|| legacy_comp.fetch_lyrics(&track));
        assert!(legacy_cached_logs
            .iter()
            .any(|(lvl, msg)| *lvl == LogLevel::Info && msg.contains("cache_hit=true")));
    }

    #[test]
    fn three_provider_cascade_upgrades_from_third_provider_and_respects_anti_degradation() {
        use crate::domain::LyricsWord;

        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let track = sample_track();
        let canonical_key =
            canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);

        let lrclib_synced = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(LyricsPayload {
                kind: LyricsKind::Synced,
                source: LyricsSource::Lrclib,
                lines: sample_lines("LRCLIB synced"),
            }),
        ));
        let netease_none = Arc::new(StubLyricsProvider::named_payload(
            "NetEase",
            Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
        ));
        let kugou_enhanced = Arc::new(StubLyricsProvider::named_payload(
            "KuGou",
            Ok(LyricsPayload {
                kind: LyricsKind::Enhanced,
                source: LyricsSource::Embedded,
                lines: vec![LyricsLine {
                    start_ms: 1_000,
                    end_ms: Some(2_000),
                    text: "KuGou word".to_string(),
                    words: Some(vec![
                        LyricsWord {
                            start_ms: 1_000,
                            end_ms: 1_500,
                            text: "KuGou ".to_string(),
                        },
                        LyricsWord {
                            start_ms: 1_500,
                            end_ms: 2_000,
                            text: "word".to_string(),
                        },
                    ]),
                }],
            }),
        ));

        let composite = CompositeLyricsProvider::with_clock(
            vec![
                lrclib_synced.clone(),
                netease_none.clone(),
                kugou_enhanced.clone(),
            ],
            cache.clone(),
            Arc::new(|| 1_000),
        );

        let result = composite.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(result.kind, LyricsKind::Enhanced);
        assert_eq!(result.source, LyricsSource::Embedded);
        assert_eq!(lrclib_synced.call_count(), 1);
        assert_eq!(netease_none.call_count(), 1);
        assert_eq!(kugou_enhanced.call_count(), 1);

        // Attempting to overwrite the active Enhanced cache entry with Synced does not degrade it
        let synced_only = LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Lrclib,
            lines: sample_lines("Downgrade attempt"),
        };
        cache
            .save_canonical_lyrics_cache(&canonical_key, &synced_only, 2_000)
            .unwrap();
        let cached = cache
            .load_canonical_lyrics_cache(&canonical_key, 2_500)
            .unwrap()
            .unwrap();
        assert_eq!(cached.kind, LyricsKind::Enhanced);
        assert_eq!(cached.lines[0].text, "KuGou word");
    }

    #[test]
    fn parallel_waves_short_circuit_upgrade_tie_break_and_reject_duration_mismatch() {
        use std::sync::Barrier;

        use crate::domain::LyricsWord;

        struct BarrierProvider {
            name: &'static str,
            barrier: Option<Arc<Barrier>>,
            payload: Result<LyricsPayload, PlaybackError>,
            calls: AtomicUsize,
        }

        impl LyricsProvider for BarrierProvider {
            fn provider_name(&self) -> &'static str {
                self.name
            }

            fn fetch_lyrics(
                &self,
                _track: &Track,
            ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
                unreachable!("fetch_lyrics_payload is implemented directly")
            }

            fn fetch_lyrics_payload(&self, _track: &Track) -> Result<LyricsPayload, PlaybackError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(ref barrier) = self.barrier {
                    barrier.wait();
                }
                self.payload.clone()
            }
        }

        let track = sample_track();
        let make_enhanced = |text: &str| LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Embedded,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: Some(2_000),
                text: text.to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 1_000,
                    end_ms: 2_000,
                    text: text.to_string(),
                }]),
            }],
        };

        // 1. Wave 1 runs concurrently (barrier proves 2 threads overlap) and Enhanced tie breaks by wave order,
        //    while Wave 2 is short-circuited and never called.
        let barrier = Arc::new(Barrier::new(2));
        let p1 = Arc::new(BarrierProvider {
            name: "BetterLyrics",
            barrier: Some(Arc::clone(&barrier)),
            payload: Ok(make_enhanced("From BetterLyrics")),
            calls: AtomicUsize::new(0),
        });
        let p2 = Arc::new(BarrierProvider {
            name: "LrcRed",
            barrier: Some(Arc::clone(&barrier)),
            payload: Ok(make_enhanced("From LrcRed")),
            calls: AtomicUsize::new(0),
        });
        let p_wave2 = Arc::new(BarrierProvider {
            name: "NetEase",
            barrier: None,
            payload: Ok(make_enhanced("Should not run")),
            calls: AtomicUsize::new(0),
        });

        let cache1 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let comp1 = CompositeLyricsProvider::new_parallel_waves(
            vec![vec![p1.clone(), p2.clone()], vec![p_wave2.clone()]],
            cache1,
        );
        let res1 = comp1.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res1.kind, LyricsKind::Enhanced);
        assert_eq!(res1.lines[0].text, "From BetterLyrics");
        assert_eq!(p1.calls.load(Ordering::SeqCst), 1);
        assert_eq!(p2.calls.load(Ordering::SeqCst), 1);
        assert_eq!(p_wave2.calls.load(Ordering::SeqCst), 0);

        // 2. Wave 1 Synced upgrades to Wave 2 Enhanced; invalid duration-mismatched Enhanced in Wave 1 is rejected.
        let bad_enhanced = LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Embedded,
            lines: vec![LyricsLine {
                start_ms: 500_000,
                end_ms: Some(505_000),
                text: "Way too late".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 500_000,
                    end_ms: 505_000,
                    text: "Way too late".to_string(),
                }]),
            }],
        };
        let w1_bad = Arc::new(StubLyricsProvider::named_payload(
            "BetterLyrics",
            Ok(bad_enhanced),
        ));
        let w1_synced = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(LyricsPayload {
                kind: LyricsKind::Synced,
                source: LyricsSource::Lrclib,
                lines: sample_lines("LRCLIB synced"),
            }),
        ));
        let w2_enh = Arc::new(StubLyricsProvider::named_payload(
            "KuGou",
            Ok(make_enhanced("KuGou valid enhanced")),
        ));

        let cache2 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let comp2 = CompositeLyricsProvider::with_waves_and_clock(
            vec![vec![], vec![w1_bad, w1_synced], vec![w2_enh]],
            cache2,
            Arc::new(|| 1_000),
        );
        let res2 = comp2.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res2.kind, LyricsKind::Enhanced);
        assert_eq!(res2.lines[0].text, "KuGou valid enhanced");

        // 3. Cache anti-degradation still protects Enhanced even when overwritten with Synced
        let cache3 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let key = canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);
        cache3
            .save_canonical_lyrics_cache(&key, &res2, 1_000)
            .unwrap();
        cache3
            .save_canonical_lyrics_cache(
                &key,
                &LyricsPayload {
                    kind: LyricsKind::Synced,
                    source: LyricsSource::Lrclib,
                    lines: sample_lines("Downgrade"),
                },
                2_000,
            )
            .unwrap();
        let kept = cache3
            .load_canonical_lyrics_cache(&key, 3_000)
            .unwrap()
            .unwrap();
        assert_eq!(kept.kind, LyricsKind::Enhanced);
        assert_eq!(kept.lines[0].text, "KuGou valid enhanced");
    }

    #[test]
    fn three_wave_cascade_prioritizes_wave1_over_wave2_over_wave3_and_cleans_cached_credits() {
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let track = sample_track();
        let key = canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);

        // 1. Existing cached payloads (both canonical v2 and v1) with leading credits are cleaned on load
        let dirty_cached = LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Embedded,
            lines: vec![
                LyricsLine {
                    start_ms: 500,
                    end_ms: Some(1_000),
                    text: "作词：林夕".to_string(),
                    words: None,
                },
                LyricsLine {
                    start_ms: 1_000,
                    end_ms: Some(2_000),
                    text: "Lyrics by: Someone".to_string(),
                    words: None,
                },
                LyricsLine {
                    start_ms: 12_000,
                    end_ms: Some(15_000),
                    text: "First real line".to_string(),
                    words: None,
                },
            ],
        };
        cache
            .save_canonical_lyrics_cache(&key, &dirty_cached, 1_000)
            .unwrap();
        cache
            .save_lyrics_cache(
                &track.id,
                LyricsSource::Embedded,
                &dirty_cached.lines,
                1_000,
            )
            .unwrap();

        let unused_provider = Arc::new(StubLyricsProvider::named_payload(
            "LyricsPlus",
            Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
        ));
        let cached_comp = CompositeLyricsProvider::with_clock(
            vec![unused_provider.clone()],
            cache.clone(),
            Arc::new(|| 2_000),
        );
        let cleaned_payload = cached_comp.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(cleaned_payload.kind, LyricsKind::Synced);
        assert_eq!(cleaned_payload.lines.len(), 1);
        assert_eq!(cleaned_payload.lines[0].start_ms, 12_000);
        assert_eq!(cleaned_payload.lines[0].text, "First real line");
        assert_eq!(unused_provider.call_count(), 0);

        let (cleaned_v1, _) = cached_comp.fetch_lyrics(&track).unwrap();
        assert_eq!(cleaned_v1.len(), 1);
        assert_eq!(cleaned_v1[0].start_ms, 12_000);
        assert_eq!(cleaned_v1[0].text, "First real line");

        // 2. Wave 1 (LyricsPlus Synced) beats Wave 3 (LRCLIB Synced) even when LRCLIB also has Synced
        let cache_w1 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let w1_bl = Arc::new(StubLyricsProvider::named_payload(
            "BetterLyrics",
            Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
        ));
        let w1_lp = Arc::new(StubLyricsProvider::named_payload(
            "LyricsPlus",
            Ok(LyricsPayload {
                kind: LyricsKind::Synced,
                source: LyricsSource::Embedded,
                lines: sample_lines("LyricsPlus synced"),
            }),
        ));
        let w2_ne = Arc::new(StubLyricsProvider::named_payload(
            "NetEase",
            Ok(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }),
        ));
        let w3_lrclib = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(LyricsPayload {
                kind: LyricsKind::Synced,
                source: LyricsSource::Lrclib,
                lines: sample_lines("LRCLIB synced"),
            }),
        ));
        let comp_waves = CompositeLyricsProvider::new_parallel_waves(
            vec![vec![w1_bl, w1_lp], vec![w2_ne], vec![w3_lrclib]],
            cache_w1,
        );
        let winner = comp_waves.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(winner.kind, LyricsKind::Synced);
        assert_eq!(winner.source, LyricsSource::Embedded);
        assert_eq!(winner.lines[0].text, "LyricsPlus synced");

        // 3. Wave 3 (LRCLIB) runs as last-resort fallback when Waves 1 and 2 return None
        let cache_w3 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let none_provider = |name: &'static str| {
            Arc::new(StubLyricsProvider::named_payload(
                name,
                Ok(LyricsPayload {
                    kind: LyricsKind::None,
                    source: LyricsSource::None,
                    lines: Vec::new(),
                }),
            )) as Arc<dyn LyricsProvider>
        };
        let lrclib_fallback = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(LyricsPayload {
                kind: LyricsKind::Synced,
                source: LyricsSource::Lrclib,
                lines: sample_lines("LRCLIB last resort"),
            }),
        ));
        let comp_w3 = CompositeLyricsProvider::new_parallel_waves(
            vec![
                vec![none_provider("BetterLyrics"), none_provider("LyricsPlus")],
                vec![none_provider("NetEase"), none_provider("KuGou")],
                vec![lrclib_fallback.clone()],
            ],
            cache_w3,
        );
        let res_w3 = comp_w3.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res_w3.kind, LyricsKind::Synced);
        assert_eq!(res_w3.source, LyricsSource::Lrclib);
        assert_eq!(res_w3.lines[0].text, "LRCLIB last resort");
        assert_eq!(lrclib_fallback.call_count(), 1);
    }

    #[test]
    fn prefer_word_by_word_controls_whether_synced_short_circuits_or_upgrades_to_enhanced() {
        use crate::domain::LyricsWord;

        let track = sample_track();
        let synced_payload = LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Lrclib,
            lines: sample_lines("Line synced first"),
        };
        let enhanced_payload = LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Embedded,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: Some(2_000),
                text: "Karaoke upgrade".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 1_000,
                    end_ms: 2_000,
                    text: "Karaoke upgrade".to_string(),
                }]),
            }],
        };

        // 1. prefer_word_by_word = true: does NOT stop on Wave 1 Synced, upgrades to Wave 2 Enhanced
        let w1_true = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(synced_payload.clone()),
        ));
        let w2_true = Arc::new(StubLyricsProvider::named_payload(
            "BetterLyrics",
            Ok(enhanced_payload.clone()),
        ));
        let comp_true = CompositeLyricsProvider::new_parallel_waves(
            vec![vec![w1_true.clone()], vec![w2_true.clone()]],
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap()),
        )
        .with_prefer_word_by_word(true);
        let res_true = comp_true.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res_true.kind, LyricsKind::Enhanced);
        assert_eq!(res_true.lines[0].text, "Karaoke upgrade");
        assert_eq!(w1_true.call_count(), 1);
        assert_eq!(w2_true.call_count(), 1);

        // 2. prefer_word_by_word = false: respects strict order and short-circuits on Wave 1 Synced
        let w1_false = Arc::new(StubLyricsProvider::named_payload(
            "LRCLIB",
            Ok(synced_payload),
        ));
        let w2_false = Arc::new(StubLyricsProvider::named_payload(
            "BetterLyrics",
            Ok(enhanced_payload),
        ));
        let comp_false = CompositeLyricsProvider::new_parallel_waves(
            vec![vec![w1_false.clone()], vec![w2_false.clone()]],
            Arc::new(SqliteMetadataStore::open_in_memory().unwrap()),
        )
        .with_prefer_word_by_word(false);
        let res_false = comp_false.fetch_lyrics_payload(&track).unwrap();
        assert_eq!(res_false.kind, LyricsKind::Synced);
        assert_eq!(res_false.lines[0].text, "Line synced first");
        assert_eq!(w1_false.call_count(), 1);
        assert_eq!(w2_false.call_count(), 0);
    }
}
