use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, PlaybackError, Track};
use crate::storage::MetadataSyncProvider;

use super::lrc::lyrics_kind_rank;
use super::normalize::canonical_lyrics_cache_key;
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

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        let now_ms = (self.clock)();
        let canonical_key =
            canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);

        if let Some(cached) = self
            .cache
            .load_canonical_lyrics_cache(&canonical_key, now_ms)?
        {
            return Ok(cached);
        }

        let mut best_payload: Option<LyricsPayload> = None;
        let mut last_transient_error: Option<PlaybackError> = None;

        for provider in &self.providers {
            match provider.fetch_lyrics_payload(track) {
                Ok(payload) if payload.kind != LyricsKind::None => {
                    let rank = lyrics_kind_rank(payload.kind);
                    let best_rank = best_payload
                        .as_ref()
                        .map_or(0, |existing| lyrics_kind_rank(existing.kind));
                    if rank > best_rank {
                        best_payload = Some(payload);
                    }
                    if rank == lyrics_kind_rank(LyricsKind::Enhanced) {
                        break;
                    }
                }
                Ok(_) => {}
                Err(err @ PlaybackError::RateLimited { .. }) => {
                    if best_payload.is_none() {
                        return Err(err);
                    }
                    last_transient_error = Some(err);
                }
                Err(PlaybackError::LyricsUnavailable { .. }) => {}
                Err(err) => {
                    last_transient_error = Some(err);
                }
            }
        }

        if let Some(payload) = best_payload {
            self.cache
                .save_canonical_lyrics_cache(&canonical_key, &payload, now_ms)?;
            self.cache
                .save_lyrics_cache(&track.id, payload.source, &payload.lines, now_ms)?;
            return Ok(payload);
        }

        if let Some(err) = last_transient_error {
            return Err(err);
        }

        let empty_payload = LyricsPayload {
            kind: LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        };
        self.cache
            .save_canonical_lyrics_cache(&canonical_key, &empty_payload, now_ms)?;
        Ok(empty_payload)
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
    use crate::storage::{SqliteMetadataStore, LYRICS_CACHE_TTL_MS, LYRICS_NEGATIVE_CACHE_TTL_MS};

    use super::*;

    type StubResult = Result<(Vec<LyricsLine>, LyricsSource), PlaybackError>;

    struct StubLyricsProvider {
        calls: AtomicUsize,
        result: Mutex<Option<StubResult>>,
        payload_result: Mutex<Option<Result<LyricsPayload, PlaybackError>>>,
    }

    impl StubLyricsProvider {
        fn new(result: StubResult) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                result: Mutex::new(Some(result)),
                payload_result: Mutex::new(None),
            }
        }

        fn with_payload(result: Result<LyricsPayload, PlaybackError>) -> Self {
            Self {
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
}
