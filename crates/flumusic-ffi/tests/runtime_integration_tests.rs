use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flumusic_core::domain::{
    AudioCodec, AudioQuality, LyricsKind, LyricsLine, LyricsPayload, LyricsSource, LyricsWord,
    MusicSearchFilter, MusicSearchItemKind, PlaybackError, PlaybackMediaMode, PlaybackStatus,
    ProviderId, SearchResult, StreamSource, Track, TrackId,
};
use flumusic_core::providers::{
    set_stream_ip_mode, set_stream_winning_client, AudioSourceProvider, CompositeLyricsProvider,
    HttpClient, HttpRequest, HttpResponse, IpMode, LyricsProvider, RustlsHttpClient,
};
use flumusic_core::storage::{MetadataSyncProvider, SqliteMetadataStore, LYRICS_CACHE_TTL_MS};
use flumusic_ffi::api::{
    browse_music_genre, current_playback_state, fetch_album_detail, fetch_artist_detail,
    fetch_autoplay_suggestions, fetch_lyrics, get_lyrics_offset_ms, import_playlist_from_url,
    is_autoplay_enabled, list_music_genres, list_playlists, record_autoplay_skip,
    record_track_listen_progress, resolve_stream_source, resolve_track_artwork,
    resolve_track_counterpart, search_music, select_queue_tracks, set_autoplay_enabled,
    set_lyrics_offset_ms,
};
use flumusic_ffi::runtime::{
    with_runtime_result, FfiRuntime, MAX_CONCURRENT_LYRICS, MAX_CONCURRENT_SEARCHES,
};

struct TempDbPath {
    path: PathBuf,
}

impl TempDbPath {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("flumusic_ffi_{label}_{pid}_{nanos}_{seq}.db"));
        Self { path }
    }

    fn as_str(&self) -> &str {
        self.path.to_str().unwrap_or("")
    }
}

impl Drop for TempDbPath {
    fn drop(&mut self) {
        let base = self.path.to_string_lossy();
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(format!("{base}-wal"));
        let _ = fs::remove_file(format!("{base}-shm"));
    }
}

fn sample_track(external_id: &str, title: &str) -> Track {
    Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: external_id.to_string(),
        },
        title: title.to_string(),
        artist: "Test Artist".to_string(),
        album: Some("Test Album".to_string()),
        duration_ms: 180_000,
        artwork_url: None,
        explicit: false,
    }
}

struct StubAudioSource {
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    delay: Duration,
}

impl StubAudioSource {
    fn new(delay: Duration) -> Self {
        Self {
            in_flight: AtomicUsize::new(0),
            max_in_flight: AtomicUsize::new(0),
            delay,
        }
    }

    fn max_observed(&self) -> usize {
        self.max_in_flight.load(Ordering::SeqCst)
    }
}

impl AudioSourceProvider for StubAudioSource {
    fn provider_id(&self) -> ProviderId {
        ProviderId::YouTube
    }

    fn search(&self, query: &str) -> Result<SearchResult, PlaybackError> {
        let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(current, Ordering::SeqCst);
        if !self.delay.is_zero() {
            thread::sleep(self.delay);
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        Ok(SearchResult {
            tracks: vec![sample_track(query, query)],
            artists: Vec::new(),
            albums: Vec::new(),
        })
    }

    fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
        Err(PlaybackError::StreamExpired {
            track_id: track_id.clone(),
            recoverable: true,
        })
    }
}

struct CountingLyricsProvider {
    calls: AtomicUsize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    delay: Duration,
}

impl CountingLyricsProvider {
    fn new(delay: Duration) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            in_flight: AtomicUsize::new(0),
            max_in_flight: AtomicUsize::new(0),
            delay,
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn max_observed(&self) -> usize {
        self.max_in_flight.load(Ordering::SeqCst)
    }
}

impl LyricsProvider for CountingLyricsProvider {
    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(current, Ordering::SeqCst);
        if !self.delay.is_zero() {
            thread::sleep(self.delay);
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        Ok((
            vec![LyricsLine {
                start_ms: 0,
                end_ms: Some(2_000),
                text: format!("Lyrics for {}", track.title),
                words: None,
            }],
            LyricsSource::Lrclib,
        ))
    }
}

#[test]
fn init_runtime_rejects_empty_and_whitespace_paths() {
    let mut rt = FfiRuntime::new();
    for bad in ["", "   ", "\t\n"] {
        let err = rt.init_runtime(bad).unwrap_err();
        assert!(
            matches!(err, PlaybackError::StorageFailure { .. }),
            "expected StorageFailure for {bad:?}, got {err:?}"
        );
    }
}

#[test]
fn full_lifecycle_persists_across_runtime_reopen() {
    let db = TempDbPath::new("lifecycle");
    let t1 = sample_track("vid-1", "First");
    let t2 = sample_track("vid-2", "Second");
    let t3 = sample_track("vid-3", "Third");

    let created_id = {
        let mut rt = FfiRuntime::new();
        rt.init_runtime(db.as_str()).unwrap();

        // Favorites
        assert!(!rt.is_favorite(&t1.id).unwrap());
        rt.add_favorite(&t1, 1_000).unwrap();
        rt.add_favorite(&t2, 2_000).unwrap();
        assert!(rt.is_favorite(&t1.id).unwrap());
        let favs = rt.list_favorites().unwrap();
        assert_eq!(favs.len(), 2);
        assert_eq!(favs[0].id, t2.id);
        assert!(rt.remove_favorite(&t2.id).unwrap());
        assert!(!rt.remove_favorite(&t2.id).unwrap());
        assert!(!rt.is_favorite(&t2.id).unwrap());

        // Playlists CRUD + reorder
        let pl = rt.create_playlist("Initial", 1_000).unwrap();
        let renamed = rt.rename_playlist(&pl.id, "Renamed", 1_100).unwrap();
        assert_eq!(renamed.name, "Renamed");

        rt.add_track_to_playlist(&pl.id, &t1, 1_200).unwrap();
        rt.add_track_to_playlist(&pl.id, &t2, 1_300).unwrap();
        let with_three = rt.add_track_to_playlist(&pl.id, &t3, 1_400).unwrap();
        assert_eq!(with_three.track_ids.len(), 3);

        let reordered = rt
            .reorder_playlist_tracks(
                &pl.id,
                &[t3.id.clone(), t1.id.clone(), t2.id.clone()],
                1_500,
            )
            .unwrap();
        let order: Vec<&str> = reordered
            .track_ids
            .iter()
            .map(|id| id.external_id.as_str())
            .collect();
        assert_eq!(order, vec!["vid-3", "vid-1", "vid-2"]);

        let after_remove = rt
            .remove_track_from_playlist(&pl.id, &t1.id, 1_600)
            .unwrap();
        let order_after: Vec<&str> = after_remove
            .track_ids
            .iter()
            .map(|id| id.external_id.as_str())
            .collect();
        assert_eq!(order_after, vec!["vid-3", "vid-2"]);

        let lists = rt.list_playlists().unwrap();
        assert_eq!(lists.len(), 1);

        // History
        rt.record_play(&t1, 10_000).unwrap();
        rt.record_play(&t2, 20_000).unwrap();
        rt.record_play(&t3, 30_000).unwrap();
        let recent = rt.list_recent_history(2).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].id, t3.id);
        assert_eq!(recent[1].id, t2.id);

        pl.id
    };

    // Reopen fresh runtime against the same SQLite file and verify persistence
    let mut reopened = FfiRuntime::new();
    reopened.init_runtime(db.as_str()).unwrap();

    assert!(reopened.is_favorite(&t1.id).unwrap());
    let favs = reopened.list_favorites().unwrap();
    assert_eq!(favs.len(), 1);
    assert_eq!(favs[0].id, t1.id);

    let playlists = reopened.list_playlists().unwrap();
    assert_eq!(playlists.len(), 1);
    assert_eq!(playlists[0].id, created_id);
    assert_eq!(playlists[0].name, "Renamed");
    assert_eq!(playlists[0].track_ids.len(), 2);
    assert_eq!(playlists[0].track_ids[0], t3.id);
    assert_eq!(playlists[0].track_ids[1], t2.id);

    let history = reopened.list_recent_history(10).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].id, t3.id);

    // Delete playlist and confirm removal persists
    assert!(reopened.delete_playlist(&created_id).unwrap());
    assert!(!reopened.delete_playlist(&created_id).unwrap());
    assert!(reopened.list_playlists().unwrap().is_empty());
}

#[test]
fn in_memory_fallback_works_without_init_runtime() {
    let mut rt = FfiRuntime::new();
    let track = sample_track("mem-1", "Memory Track");

    rt.add_favorite(&track, 500).unwrap();
    assert!(rt.is_favorite(&track.id).unwrap());
    assert_eq!(rt.list_favorites().unwrap().len(), 1);

    let pl = rt.create_playlist("Temp", 500).unwrap();
    rt.add_track_to_playlist(&pl.id, &track, 600).unwrap();
    assert_eq!(rt.list_playlists().unwrap().len(), 1);

    rt.record_play(&track, 700).unwrap();
    assert_eq!(rt.list_recent_history(5).unwrap().len(), 1);
}

#[test]
fn lyrics_cache_hits_within_ttl_and_evicts_expired_entries() {
    let db = TempDbPath::new("lyrics_cache");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let now_clock = Arc::new(Mutex::new(1_000_000_u64));
    let clock_clone = now_clock.clone();
    let inner_provider = Arc::new(CountingLyricsProvider::new(Duration::ZERO));
    let composite: Arc<dyn LyricsProvider> = Arc::new(CompositeLyricsProvider::with_clock(
        vec![inner_provider.clone()],
        store.clone(),
        Arc::new(move || *clock_clone.lock().unwrap()),
    ));
    let audio: Arc<dyn AudioSourceProvider> = Arc::new(StubAudioSource::new(Duration::ZERO));

    let mut rt = FfiRuntime::new();
    rt.configure_providers(store, audio, composite);

    let old_track = sample_track("lyr-old", "Old Track");
    let fresh_track = sample_track("lyr-fresh", "Fresh Track");

    // Cache old track at t = 1_000_000
    let (lines1, src1) = rt.get_lyrics(&old_track).unwrap();
    assert_eq!(src1, LyricsSource::Lrclib);
    assert_eq!(lines1[0].text, "Lyrics for Old Track");
    assert_eq!(inner_provider.call_count(), 1);

    // Within 30-day TTL: cache hit -> 0 extra provider calls
    *now_clock.lock().unwrap() = 1_000_000 + LYRICS_CACHE_TTL_MS - 1_000;
    let (lines2, _) = rt.get_lyrics(&old_track).unwrap();
    assert_eq!(lines2[0].text, "Lyrics for Old Track");
    assert_eq!(inner_provider.call_count(), 1);

    // Cache fresh track near the end of old track's TTL
    let (fresh_lines, _) = rt.get_lyrics(&fresh_track).unwrap();
    assert_eq!(fresh_lines[0].text, "Lyrics for Fresh Track");
    assert_eq!(inner_provider.call_count(), 2);

    // Advance past old track's TTL, still within fresh track's TTL
    let cleanup_now = 1_000_000 + LYRICS_CACHE_TTL_MS + 10_000;
    *now_clock.lock().unwrap() = cleanup_now;
    let evicted = rt.clear_expired_lyrics_cache(cleanup_now).unwrap();
    assert_eq!(evicted, 1);

    // Fresh track is still cached (0 extra calls)
    let _ = rt.get_lyrics(&fresh_track).unwrap();
    assert_eq!(inner_provider.call_count(), 2);

    // Old track was evicted, so fetching re-invokes provider
    let _ = rt.get_lyrics(&old_track).unwrap();
    assert_eq!(inner_provider.call_count(), 3);
}

#[test]
fn rustls_http_client_redacts_sensitive_query_params_on_error() {
    // Bind an ephemeral local port and drop immediately so connections fail fast with no internet.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let secret_sig = "SUPER_SECRET_SIG_987654";
    let secret_token = "TOP_SECRET_PO_TOKEN_ABCXYZ";
    let url = format!(
        "http://127.0.0.1:{port}/videoplayback?id=test123&sig={secret_sig}&po_token={secret_token}&mime=audio"
    );

    let client = RustlsHttpClient::new();
    let request = HttpRequest::get(url).with_timeouts(500, 500);
    let err = client.send(&request).unwrap_err();

    match err {
        PlaybackError::NetworkUnavailable { detail, .. } => {
            assert!(
                !detail.contains(secret_sig),
                "secret sig leaked in error detail: {detail}"
            );
            assert!(
                !detail.contains(secret_token),
                "secret token leaked in error detail: {detail}"
            );
            assert!(
                detail.contains("[REDACTED]"),
                "expected [REDACTED] placeholder in error detail: {detail}"
            );
        }
        other => panic!("expected NetworkUnavailable, got {other:?}"),
    }
}

#[test]
fn concurrency_limits_cap_in_flight_searches_and_lyrics() {
    let db = TempDbPath::new("concurrency");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let audio = Arc::new(StubAudioSource::new(Duration::from_millis(40)));
    let lyrics = Arc::new(CountingLyricsProvider::new(Duration::from_millis(40)));

    let mut rt = FfiRuntime::new();
    rt.configure_providers(store, audio.clone(), lyrics.clone());

    let (search_provider, search_limiter) = rt.search_handle().unwrap();
    let search_handles: Vec<_> = (0..6)
        .map(|i| {
            let provider = search_provider.clone();
            let limiter = search_limiter.clone();
            thread::spawn(move || {
                let _permit = limiter.acquire();
                provider.search(&format!("q-{i}")).unwrap()
            })
        })
        .collect();
    for handle in search_handles {
        let _ = handle.join().unwrap();
    }
    assert!(
        audio.max_observed() <= MAX_CONCURRENT_SEARCHES,
        "observed {} concurrent searches, limit is {MAX_CONCURRENT_SEARCHES}",
        audio.max_observed()
    );
    assert!(audio.max_observed() >= 1);

    let (lyrics_provider, lyrics_limiter) = rt.lyrics_handle().unwrap();
    let lyrics_handles: Vec<_> = (0..6)
        .map(|i| {
            let provider = lyrics_provider.clone();
            let limiter = lyrics_limiter.clone();
            thread::spawn(move || {
                let _permit = limiter.acquire();
                let track = sample_track(&format!("t-{i}"), &format!("Track {i}"));
                provider.fetch_lyrics(&track).unwrap()
            })
        })
        .collect();
    for handle in lyrics_handles {
        let _ = handle.join().unwrap();
    }
    assert!(
        lyrics.max_observed() <= MAX_CONCURRENT_LYRICS,
        "observed {} concurrent lyrics fetches, limit is {MAX_CONCURRENT_LYRICS}",
        lyrics.max_observed()
    );
    assert!(lyrics.max_observed() >= 1);
}

struct RadioStubAudioSource {
    requested_seeds: Mutex<Vec<String>>,
    candidates_by_seed: std::collections::HashMap<String, Vec<Track>>,
}

impl RadioStubAudioSource {
    fn new(candidates_by_seed: std::collections::HashMap<String, Vec<Track>>) -> Self {
        Self {
            requested_seeds: Mutex::new(Vec::new()),
            candidates_by_seed,
        }
    }

    fn requested_seeds(&self) -> Vec<String> {
        self.requested_seeds.lock().unwrap().clone()
    }
}

impl AudioSourceProvider for RadioStubAudioSource {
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
        Err(PlaybackError::StreamExpired {
            track_id: track_id.clone(),
            recoverable: true,
        })
    }

    fn fetch_radio_tracks(&self, seed_video_id: &str) -> Result<Vec<Track>, PlaybackError> {
        self.requested_seeds
            .lock()
            .unwrap()
            .push(seed_video_id.to_string());
        Ok(self
            .candidates_by_seed
            .get(seed_video_id)
            .cloned()
            .unwrap_or_default())
    }
}

fn radio_track(id: &str, title: &str, artist: &str, duration_ms: u64) -> Track {
    Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: id.to_string(),
        },
        title: title.to_string(),
        artist: artist.to_string(),
        album: Some("Album".to_string()),
        duration_ms,
        artwork_url: None,
        explicit: false,
    }
}

#[test]
fn runtime_radio_session_resets_anchors_and_penalizes_early_next_skip() {
    let mut rt = FfiRuntime::new();
    assert!(!rt.is_autoplay_enabled());
    assert!(rt.set_autoplay_enabled(true));
    assert!(rt.is_autoplay_enabled());

    let seed = radio_track("seed-1", "Seed Song", "Seed Artist", 200_000);
    let sug_early = radio_track(
        "sug-1",
        "Autoplay Track 1",
        "Skipped Artist - Topic",
        180_000,
    );
    let sug_late = radio_track("sug-2", "Autoplay Track 2", "Kept Artist", 180_000);

    rt.play_track(seed.clone(), 0).unwrap();
    assert_eq!(
        rt.radio_session()
            .seed_track()
            .map(|t| t.id.external_id.as_str()),
        Some("seed-1")
    );

    // Register autoplay suggestions and add them to queue
    rt.commit_autoplay_suggestions(&[sug_early.clone(), sug_late.clone()]);
    rt.add_to_queue(sug_early.clone(), 10).unwrap();
    rt.add_to_queue(sug_late.clone(), 20).unwrap();

    // Advance from seed (not an autoplay suggestion) at pos 0 -> no artist penalty
    rt.next(30).unwrap();
    assert!(rt.radio_session().penalized_artists().is_empty());

    // Now on sug_early at position 0 (< 20s): calling next() penalizes "skipped artist"
    rt.next(40).unwrap();
    assert!(rt
        .radio_session()
        .penalized_artists()
        .contains("skipped artist"));

    // Listen >= 60% of sug_late anchors it in session
    assert!(!rt.record_track_listen_progress(&sug_late, 100_000));
    assert!(rt.record_track_listen_progress(&sug_late, 108_000));
    let (_, anchors, _, _) = rt.radio_anchor_context(&seed).unwrap();
    assert_eq!(anchors, vec!["sug-2", "seed-1"]);

    // play_tracks resets seed to start_index track and clears penalties/anchors
    let t_other = radio_track("other-1", "Other", "Other Artist", 200_000);
    let t_start = radio_track("start-2", "Start Two", "Start Artist", 200_000);
    rt.play_tracks(vec![t_other, t_start], 1, 50).unwrap();
    assert_eq!(
        rt.radio_session()
            .seed_track()
            .map(|t| t.id.external_id.as_str()),
        Some("start-2")
    );
    assert!(rt.radio_session().anchored_tracks().is_empty());
    assert!(rt.radio_session().penalized_artists().is_empty());
}

static GLOBAL_API_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn ffi_api_autoplay_suggestions_and_skip_progress_flow() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let seed = radio_track("api-seed", "Seed Track", "Seed Artist", 200_000);
    let anchor = radio_track("api-anchor", "Anchored Song", "Anchor Artist", 200_000);

    let mut map = std::collections::HashMap::new();
    map.insert(
        "api-anchor".to_string(),
        vec![
            radio_track("api-seed", "Seed Track", "Seed Artist", 200_000),
            radio_track("bad-dur", "Too Short", "X", 30_000),
            radio_track("bad-mix", "MegaMix 2025", "Y", 180_000),
            radio_track("sug-a", "Fresh One (Official Video)", "Artist One", 190_000),
            radio_track(
                "sug-a-dup",
                "Fresh One - Lyrics",
                "Artist One - Topic",
                190_000,
            ),
        ],
    );
    map.insert(
        "api-seed".to_string(),
        vec![
            radio_track("sug-b", "Fresh Two", "Artist Two", 210_000),
            radio_track("sug-c", "Fresh Three", "Artist Two", 215_000),
        ],
    );

    let audio = Arc::new(RadioStubAudioSource::new(map));
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio.clone(), lyrics);
        rt.play_track(seed.clone(), 0)?;
        Ok(())
    })
    .unwrap();

    assert!(!is_autoplay_enabled().unwrap());
    assert!(set_autoplay_enabled(true).unwrap());
    assert!(is_autoplay_enabled().unwrap());

    assert!(!record_track_listen_progress(anchor.clone(), 119_000).unwrap());
    assert!(record_track_listen_progress(anchor, 120_000).unwrap());

    assert!(fetch_autoplay_suggestions(seed.clone(), 0)
        .unwrap()
        .is_empty());

    let suggestions = fetch_autoplay_suggestions(seed.clone(), 2).unwrap();
    let sug_ids: Vec<&str> = suggestions
        .iter()
        .map(|t| t.id.external_id.as_str())
        .collect();
    assert_eq!(sug_ids, vec!["sug-a", "sug-b"]);
    assert_eq!(
        audio.requested_seeds(),
        vec!["api-anchor".to_string(), "api-seed".to_string()]
    );

    // Skipping sug-b before 20s penalizes Artist Two, so sug-c won't be suggested next
    assert!(!record_autoplay_skip(suggestions[0].clone(), 20_000).unwrap());
    assert!(record_autoplay_skip(suggestions[1].clone(), 5_000).unwrap());

    let next_suggestions = fetch_autoplay_suggestions(seed, 5).unwrap();
    assert!(next_suggestions.is_empty());
    assert!(!set_autoplay_enabled(false).unwrap());
    assert!(!is_autoplay_enabled().unwrap());
}

struct PayloadMapLyricsProvider {
    payloads: std::collections::HashMap<String, LyricsPayload>,
}

impl LyricsProvider for PayloadMapLyricsProvider {
    fn fetch_lyrics(
        &self,
        track: &Track,
    ) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
        let payload = self.fetch_lyrics_payload(track)?;
        Ok((payload.lines, payload.source))
    }

    fn fetch_lyrics_payload(&self, track: &Track) -> Result<LyricsPayload, PlaybackError> {
        Ok(self
            .payloads
            .get(&track.id.external_id)
            .cloned()
            .unwrap_or(LyricsPayload {
                kind: LyricsKind::None,
                source: LyricsSource::None,
                lines: Vec::new(),
            }))
    }
}

#[test]
fn ffi_api_fetch_lyrics_and_offset_clamping_persist_across_reopen() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let db = TempDbPath::new("lyrics_payload_and_offset");
    let mut payloads = std::collections::HashMap::new();
    payloads.insert(
        "enh-1".to_string(),
        LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: Some(2_000),
                text: "Hello world".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 1_000,
                    end_ms: 1_500,
                    text: "Hello".to_string(),
                }]),
            }],
        },
    );
    payloads.insert(
        "sync-1".to_string(),
        LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 2_000,
                end_ms: None,
                text: "Synced line".to_string(),
                words: None,
            }],
        },
    );
    payloads.insert(
        "plain-1".to_string(),
        LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 0,
                end_ms: None,
                text: "Plain line".to_string(),
                words: None,
            }],
        },
    );

    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let audio: Arc<dyn AudioSourceProvider> = Arc::new(StubAudioSource::new(Duration::ZERO));
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CompositeLyricsProvider::new(
        vec![Arc::new(PayloadMapLyricsProvider { payloads })],
        store.clone(),
    ));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio, lyrics);
        Ok(())
    })
    .unwrap();

    let enh = fetch_lyrics(
        "enh-1".to_string(),
        "Enhanced Song".to_string(),
        "Artist".to_string(),
        180,
        None,
    )
    .unwrap();
    assert_eq!(enh.kind, LyricsKind::Enhanced);
    assert_eq!(enh.source, LyricsSource::Lrclib);
    assert!(enh.lines[0].words.is_some());

    let sync = fetch_lyrics(
        "sync-1".to_string(),
        "Synced Song".to_string(),
        "Artist".to_string(),
        180,
        None,
    )
    .unwrap();
    assert_eq!(sync.kind, LyricsKind::Synced);

    let plain = fetch_lyrics(
        "plain-1".to_string(),
        "Plain Song".to_string(),
        "Artist".to_string(),
        180,
        None,
    )
    .unwrap();
    assert_eq!(plain.kind, LyricsKind::Plain);

    let none = fetch_lyrics(
        "none-1".to_string(),
        "Missing Song".to_string(),
        "Artist".to_string(),
        180,
        None,
    )
    .unwrap();
    assert_eq!(none.kind, LyricsKind::None);
    assert_eq!(none.source, LyricsSource::None);
    assert!(none.lines.is_empty());

    // Offset clamping and persistence via global FFI API
    assert_eq!(get_lyrics_offset_ms().unwrap(), 0);
    assert_eq!(set_lyrics_offset_ms(-2_000).unwrap(), -1_500);
    assert_eq!(get_lyrics_offset_ms().unwrap(), -1_500);
    assert_eq!(set_lyrics_offset_ms(2_500).unwrap(), 1_500);
    assert_eq!(get_lyrics_offset_ms().unwrap(), 1_500);
    assert_eq!(set_lyrics_offset_ms(350).unwrap(), 350);
    assert_eq!(get_lyrics_offset_ms().unwrap(), 350);

    // Reopen fresh runtime on same DB and confirm offset persists
    let mut reopened = FfiRuntime::new();
    reopened.init_runtime(db.as_str()).unwrap();
    assert_eq!(reopened.get_lyrics_offset_ms().unwrap(), 350);
    assert_eq!(reopened.set_lyrics_offset_ms(-3_000).unwrap(), -1_500);
    assert_eq!(reopened.get_lyrics_offset_ms().unwrap(), -1_500);
}

struct ScriptedMockHttpClient {
    responses: Mutex<std::collections::VecDeque<Result<HttpResponse, PlaybackError>>>,
}

impl ScriptedMockHttpClient {
    fn new(responses: Vec<Result<HttpResponse, PlaybackError>>) -> Self {
        Self {
            responses: Mutex::new(std::collections::VecDeque::from(responses)),
        }
    }
}

impl HttpClient for ScriptedMockHttpClient {
    fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected GET in test")
    }

    fn post(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected POST in test")
    }
}

#[test]
fn ffi_api_resolve_track_artwork_and_import_playlist_from_url() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("artwork_and_import");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let audio: Arc<dyn AudioSourceProvider> = Arc::new(StubAudioSource::new(Duration::ZERO));
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    let mock_http = Arc::new(ScriptedMockHttpClient::new(vec![
        // 1. iTunes artwork lookup response
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{"results":[{"trackName":"Instant Crush","artistName":"Daft Punk","artworkUrl100":"https://is1-ssl.mzstatic.com/image/thumb/a/100x100bb.jpg","trackTimeMillis":337000}]}"#.to_string(),
        }),
        // 2. YouTube playlist browse response
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{"header":{"playlistHeaderRenderer":{"title":{"simpleText":"Imported FFI Mix"}}},"contents":{"playlistVideoRenderer":{"videoId":"yt-99","title":{"simpleText":"Track 99"},"shortBylineText":{"simpleText":"Artist 99"},"lengthSeconds":"200"}}}"#.to_string(),
        }),
    ]));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio, lyrics);
        rt.set_http_client(mock_http);
        Ok(())
    })
    .unwrap();

    // 1. resolve_track_artwork upgrades 16:9 thumbnail via iTunes and caches result
    let yt_thumb_track = Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: "yt-ic-1".to_string(),
        },
        title: "Instant Crush (Official Video)".to_string(),
        artist: "Daft Punk - Topic".to_string(),
        album: None,
        duration_ms: 337_000,
        artwork_url: Some("https://i.ytimg.com/vi/yt-ic-1/hqdefault.jpg".to_string()),
        explicit: false,
    };
    let resolved = resolve_track_artwork(yt_thumb_track.clone()).unwrap();
    assert_eq!(
        resolved,
        Some("https://is1-ssl.mzstatic.com/image/thumb/a/600x600bb.jpg".to_string())
    );
    // Second call hits SQLite artwork_cache with zero HTTP calls
    let cached = resolve_track_artwork(yt_thumb_track).unwrap();
    assert_eq!(cached, resolved);

    // 2. import_playlist_from_url imports YouTube playlist and persists it
    let report =
        import_playlist_from_url("https://www.youtube.com/playlist?list=PL_FFI_1".to_string())
            .unwrap();
    assert_eq!(report.source_name, "YouTube");
    assert_eq!(report.playlist.name, "Imported FFI Mix");
    assert_eq!(report.imported_count, 1);
    assert_eq!(report.playlist.track_ids.len(), 1);
    assert_eq!(report.playlist.track_ids[0].external_id, "yt-99");

    let persisted = list_playlists().unwrap();
    assert!(persisted.iter().any(|p| p.id == report.playlist.id));
}

#[test]
fn ffi_api_fetch_artist_detail_parses_browse_and_falls_back_to_search() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("artist_detail");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let audio: Arc<dyn AudioSourceProvider> = Arc::new(StubAudioSource::new(Duration::ZERO));
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    let mock_http = Arc::new(ScriptedMockHttpClient::new(vec![
        // 1. /search for artist browseId
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{"contents":{"musicShelfRenderer":{"contents":[{"musicResponsiveListItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"UC_ffi_artist"}}}}]}}}"#.to_string(),
        }),
        // 2. /browse artist detail
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{
                "header": {
                    "musicVisualHeaderRenderer": {
                        "title": {"runs": [{"text": "FFI Artist"}]},
                        "foregroundThumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/av=w120-h120-l90-rj"}]}}},
                        "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/bn=w1200-h500-l90-rj"}]}}}
                    }
                },
                "contents": {
                    "sectionListRenderer": {
                        "contents": [
                            {
                                "musicShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": {"videoId": "top-ffi-1"},
                                            "flexColumns": [
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Hit Song"}}},
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "FFI Artist • 3:30"}}}
                                            ]
                                        }
                                    }]
                                }
                            },
                            {
                                "musicCarouselShelfRenderer": {
                                    "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"simpleText": "Singles"}}},
                                    "contents": [{
                                        "musicTwoRowItemRenderer": {
                                            "title": {"simpleText": "Hit Single"},
                                            "subtitle": {"simpleText": "Single • 2024"},
                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_ffi"}}
                                        }
                                    }]
                                }
                            }
                        ]
                    }
                }
            }"#.to_string(),
        }),
        // 3. Fallback scenario: search finds no UC browseId -> falls back to audio_source.search
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: "{}".to_string(),
        }),
    ]));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio, lyrics);
        rt.set_http_client(mock_http);
        Ok(())
    })
    .unwrap();

    let detail = fetch_artist_detail("FFI Artist".to_string(), None).unwrap();
    assert_eq!(detail.name, "FFI Artist");
    assert_eq!(detail.browse_id.as_deref(), Some("UC_ffi_artist"));
    assert_eq!(
        detail.avatar_url.as_deref(),
        Some("https://lh3.googleusercontent.com/av=w600-h600-l90-rj")
    );
    assert_eq!(detail.top_tracks.len(), 1);
    assert_eq!(detail.top_tracks[0].id.external_id, "top-ffi-1");
    assert_eq!(detail.albums.len(), 1);
    assert!(detail.albums[0].is_single);
    assert_eq!(detail.albums[0].year.as_deref(), Some("2024"));

    let fallback = fetch_artist_detail("Fallback Artist".to_string(), None).unwrap();
    assert_eq!(fallback.name, "Fallback Artist");
    assert_eq!(fallback.browse_id, None);
    assert_eq!(fallback.top_tracks.len(), 1);
    assert_eq!(fallback.top_tracks[0].id.external_id, "Fallback Artist");
}

#[test]
fn ffi_api_search_music_album_detail_cache_and_track_counterpart() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("m7e_ffi");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let audio: Arc<dyn AudioSourceProvider> = Arc::new(StubAudioSource::new(Duration::ZERO));
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    let search_all_body = r#"{
                "contents": {
                    "musicCardShelfRenderer": {
                        "title": {"simpleText": "Daft Punk"},
                        "subtitle": {"simpleText": "Artist • 18M monthly listeners"},
                        "onTap": {"browseEndpoint": {"browseId": "UC_ffi_dp"}},
                        "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/dp=w120-h120-l90-rj"}]}}}
                    },
                    "musicShelfRenderer": {
                        "title": {"simpleText": "Songs"},
                        "contents": [{
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "song-ffi-1"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • RAM • 5:37"}}}
                                ],
                                "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/ic=w120-h120-l90-rj"}]}}}
                            }
                        }]
                    }
                }
            }"#;

    let mock_http = Arc::new(ScriptedMockHttpClient::new(vec![
        // 1a & 1b. search_music(All) fires All + Songs in parallel
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: search_all_body.to_string(),
        }),
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: search_all_body.to_string(),
        }),
        // 2. fetch_album_detail (1st call -> network; 2nd call -> cache hit)
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{
                "header": {
                    "musicResponsiveHeaderRenderer": {
                        "title": {"simpleText": "Random Access Memories"},
                        "straplineTextOne": {"runs": [{"text": "Daft Punk", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_ffi_dp"}}}]},
                        "subtitle": {"simpleText": "Album • 2013"},
                        "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/ram=w120-h120-l90-rj"}]}}}
                    }
                },
                "contents": {
                    "musicShelfRenderer": {
                        "contents": [{
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "song-ffi-1"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush"}}}
                                ],
                                "fixedColumns": [
                                    {"musicResponsiveListItemFixedColumnRenderer": {"text": {"simpleText": "5:37"}}}
                                ]
                            }
                        }]
                    }
                }
            }"#.to_string(),
        }),
        // 3. resolve_track_counterpart(Video)
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{
                "contents": {
                    "musicShelfRenderer": {
                        "title": {"simpleText": "Videos"},
                        "contents": [{
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "video-ffi-1"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush (Official Video)"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • 5:39"}}}
                                ],
                                "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://i.ytimg.com/vi/video-ffi-1/hqdefault.jpg"}]}}}
                            }
                        }]
                    }
                }
            }"#.to_string(),
        }),
        // 4. resolve_track_counterpart(Song) -> network error returns Ok(None) cleanly
        Err(PlaybackError::NetworkUnavailable {
            detail: "offline".to_string(),
            recoverable: true,
        }),
        // 5. Fallback for Song counterpart when WEB_REMIX failed -> StubAudioSource has wrong title -> Ok(None)
    ]));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio, lyrics);
        rt.set_http_client(mock_http);
        Ok(())
    })
    .unwrap();

    // 1. search_music
    let search_res = search_music("daft punk".to_string(), MusicSearchFilter::All).unwrap();
    let top = search_res.top_result.unwrap();
    assert_eq!(top.kind, MusicSearchItemKind::Artist);
    assert_eq!(
        top.artwork_url.as_deref(),
        Some("https://lh3.googleusercontent.com/dp=w600-h600-l90-rj")
    );
    assert_eq!(search_res.songs.len(), 1);
    assert_eq!(search_res.songs[0].id.external_id, "song-ffi-1");

    // 2. fetch_album_detail + in-memory cache hit on second call
    let album1 = fetch_album_detail("MPREb_ffi_ram".to_string()).unwrap();
    assert_eq!(album1.title, "Random Access Memories");
    assert_eq!(album1.artist_browse_id.as_deref(), Some("UC_ffi_dp"));
    assert_eq!(album1.year.as_deref(), Some("2013"));
    assert_eq!(album1.tracks.len(), 1);
    assert_eq!(album1.tracks[0].artwork_url, album1.artwork_url);

    let album2 = fetch_album_detail("MPREb_ffi_ram".to_string()).unwrap();
    assert_eq!(album2, album1);

    // 3. resolve_track_counterpart (Song -> Video)
    let song = Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: "song-ffi-1".to_string(),
        },
        title: "Instant Crush".to_string(),
        artist: "Daft Punk".to_string(),
        album: Some("Random Access Memories".to_string()),
        duration_ms: 337_000,
        artwork_url: album1.artwork_url,
        explicit: false,
    };
    let counterpart = resolve_track_counterpart(song.clone(), PlaybackMediaMode::Video)
        .unwrap()
        .unwrap();
    assert_eq!(counterpart.mode, PlaybackMediaMode::Video);
    assert_eq!(counterpart.track.id.external_id, "video-ffi-1");
    assert_eq!(
        counterpart.video_thumbnail_url.as_deref(),
        Some("https://i.ytimg.com/vi/video-ffi-1/hqdefault.jpg")
    );

    // 4. resolve_track_counterpart on offline/mismatch returns Ok(None)
    assert!(resolve_track_counterpart(song, PlaybackMediaMode::Song)
        .unwrap()
        .is_none());
}

#[test]
fn runtime_default_parallel_wave_cascade_falls_back_to_kugou_enhanced() {
    struct RoutingLyricsHttpClient;

    impl HttpClient for RoutingLyricsHttpClient {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            let url = request.url.as_str();
            if url.contains("lyrics-api.boidu.dev")
                || url.contains("lrc.red")
                || url.contains("lyricsplus.prjktla.my.id")
                || url.contains("lyricsplus.binimum.org")
            {
                return Ok(HttpResponse {
                    status: 404,
                    headers: Vec::new(),
                    body: String::new(),
                });
            }
            if url.contains("lrclib.net") {
                panic!(
                    "Wave 3 LRCLIB should not be called when Wave 2 KuGou returns Enhanced: {url}"
                );
            }
            if url.contains("music.163.com/api/search/get") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: r#"{"result":{"songs":[]}}"#.to_string(),
                });
            }
            if url.contains("lyrics.kugou.com/search") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: r#"{"candidates":[{"id":"kg-1","accesskey":"ak-1","song":"Cascade Song","singer":"Cascade Artist","duration":180000,"score":95}]}"#.to_string(),
                });
            }
            if url.contains("lyrics.kugou.com/download") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body:
                        r#"{"content":"WzEwMDAsMjAwMF08MCw0MDAsMD5IZWxsbyA8NDAwLDUwMCwwPndvcmxk"}"#
                            .to_string(),
                });
            }
            panic!("unexpected URL in parallel wave cascade test: {url}");
        }
    }

    let mock_http = Arc::new(RoutingLyricsHttpClient);

    let mut rt = FfiRuntime::new();
    rt.set_http_client(mock_http);
    let (provider, _) = rt.lyrics_handle().unwrap();
    let track = Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: "cascade-yt-1".to_string(),
        },
        title: "Cascade Song (Remix)".to_string(),
        artist: "Cascade Artist - Topic".to_string(),
        album: None,
        duration_ms: 180_000,
        artwork_url: None,
        explicit: false,
    };

    let payload = provider.fetch_lyrics_payload(&track).unwrap();
    assert_eq!(payload.kind, LyricsKind::Enhanced);
    assert_eq!(payload.source, LyricsSource::Embedded);
    assert_eq!(payload.lines.len(), 1);
    assert_eq!(payload.lines[0].text, "Hello world");
    let words = payload.lines[0].words.as_ref().unwrap();
    assert_eq!(words[0].text, "Hello ");
    assert_eq!(words[1].text, "world");
}

#[test]
fn runtime_default_three_wave_cascade_prefers_lyrics_plus_wave1_and_uses_lrclib_wave3_last_resort()
{
    struct ThreeWaveHttpClient {
        mode: &'static str,
    }

    impl HttpClient for ThreeWaveHttpClient {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            let url = request.url.as_str();
            if url.contains("lyrics-api.boidu.dev") || url.contains("lrc.red") {
                return Ok(HttpResponse {
                    status: 404,
                    headers: Vec::new(),
                    body: String::new(),
                });
            }
            if url.contains("lyricsplus.") {
                if self.mode == "wave1_lyrics_plus" {
                    return Ok(HttpResponse {
                        status: 200,
                        headers: Vec::new(),
                        body:
                            r#"{"lyrics":[{"time":5000,"duration":2000,"text":"LyricsPlus line"}]}"#
                                .to_string(),
                    });
                }
                return Ok(HttpResponse {
                    status: 404,
                    headers: Vec::new(),
                    body: String::new(),
                });
            }
            if url.contains("music.163.com") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: r#"{"result":{"songs":[]}}"#.to_string(),
                });
            }
            if url.contains("lyrics.kugou.com") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: r#"{"candidates":[]}"#.to_string(),
                });
            }
            if url.contains("lrclib.net/api/get") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: r#"{"trackName":"Wave Test","syncedLyrics":"[00:05.00]LRCLIB line","duration":180.0}"#.to_string(),
                });
            }
            panic!("unexpected URL in 3-wave test: {url}");
        }
    }

    let track = Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: "dQw4w9WgXcQ".to_string(),
        },
        title: "Wave Test".to_string(),
        artist: "Wave Artist".to_string(),
        album: None,
        duration_ms: 180_000,
        artwork_url: None,
        explicit: false,
    };

    // 1. Wave 1 (LyricsPlus Synced) beats Wave 3 (LRCLIB Synced)
    let mut rt1 = FfiRuntime::new();
    rt1.set_http_client(Arc::new(ThreeWaveHttpClient {
        mode: "wave1_lyrics_plus",
    }));
    let (p1, _) = rt1.lyrics_handle().unwrap();
    let res1 = p1.fetch_lyrics_payload(&track).unwrap();
    assert_eq!(res1.kind, LyricsKind::Synced);
    assert_eq!(res1.source, LyricsSource::Embedded);
    assert_eq!(res1.lines[0].text, "LyricsPlus line");

    // 2. When Waves 1 & 2 miss, Wave 3 (LRCLIB) resolves as last resort
    let mut rt2 = FfiRuntime::new();
    rt2.set_http_client(Arc::new(ThreeWaveHttpClient {
        mode: "wave3_lrclib",
    }));
    let (p2, _) = rt2.lyrics_handle().unwrap();
    let res2 = p2.fetch_lyrics_payload(&track).unwrap();
    assert_eq!(res2.kind, LyricsKind::Synced);
    assert_eq!(res2.source, LyricsSource::Lrclib);
    assert_eq!(res2.lines[0].text, "LRCLIB line");
}

struct MockStreamResolverProvider {
    resolve_calls: AtomicUsize,
    excluded_calls: Mutex<Vec<Vec<String>>>,
}

impl MockStreamResolverProvider {
    fn new() -> Self {
        Self {
            resolve_calls: AtomicUsize::new(0),
            excluded_calls: Mutex::new(Vec::new()),
        }
    }
}

impl AudioSourceProvider for MockStreamResolverProvider {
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
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        let mut source = StreamSource {
            track_id: track_id.clone(),
            uri: format!(
                "https://cdn.example/{}/android_vr.m4a",
                track_id.external_id
            ),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 192,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: vec![
                ("User-Agent".to_string(), "AndroidVR-UA".to_string()),
                ("X-Flumusic-Custom".to_string(), "internal".to_string()),
            ],
            expires_at_epoch_ms: Some(1_900_000_000_000),
            is_local: false,
        };
        set_stream_ip_mode(&mut source, IpMode::Auto);
        set_stream_winning_client(&mut source, "ANDROID_VR");
        Ok(source)
    }

    fn resolve_stream_excluding(
        &self,
        track_id: &TrackId,
        excluded_clients: &[&str],
    ) -> Result<StreamSource, PlaybackError> {
        self.excluded_calls.lock().unwrap().push(
            excluded_clients
                .iter()
                .map(|client| (*client).to_string())
                .collect(),
        );
        let mut source = StreamSource {
            track_id: track_id.clone(),
            uri: format!("https://cdn.example/{}/visionos.webm", track_id.external_id),
            codec: AudioCodec::Opus,
            quality: AudioQuality::High,
            bitrate_kbps: 160,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: vec![
                ("User-Agent".to_string(), "VisionOS-UA".to_string()),
                (
                    "Origin".to_string(),
                    "https://music.youtube.com".to_string(),
                ),
                (
                    "Referer".to_string(),
                    "https://music.youtube.com/".to_string(),
                ),
            ],
            expires_at_epoch_ms: Some(1_900_000_000_500),
            is_local: false,
        };
        set_stream_ip_mode(&mut source, IpMode::ForceIpv4);
        set_stream_winning_client(&mut source, "VISIONOS");
        Ok(source)
    }
}

#[test]
fn ffi_api_select_queue_tracks_and_resolve_stream_source_do_not_open_audio_backend() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("exo_resolve_and_queue");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let resolver = Arc::new(MockStreamResolverProvider::new());
    let audio: Arc<dyn AudioSourceProvider> = resolver.clone();
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio, lyrics);
        Ok(())
    })
    .unwrap();

    let opens_before = with_runtime_result(|rt| Ok(rt.backend_open_count())).unwrap();
    assert_eq!(opens_before, 0);

    let mut t1 = sample_track("exo-1", "First Exo Track");
    t1.duration_ms = 145_000;
    let mut t2 = sample_track("exo-2", "Second Exo Track");
    t2.duration_ms = 242_000;

    // Invalid queue selection fails cleanly without opening audio backend
    let invalid_err = select_queue_tracks(vec![t1.clone()], 3).unwrap_err();
    assert!(matches!(
        invalid_err,
        PlaybackError::InvalidQueueIndex {
            requested: 3,
            queue_len: 1,
            ..
        }
    ));
    assert_eq!(
        with_runtime_result(|rt| Ok(rt.backend_open_count())).unwrap(),
        0
    );

    // Select queue tracks updates queue, state (Loading), and radio seed without opening backend
    let queue = select_queue_tracks(vec![t1.clone(), t2.clone()], 1).unwrap();
    assert_eq!(queue.items.len(), 2);
    assert_eq!(queue.current_index, Some(1));
    assert_eq!(queue.current_track().map(|track| &track.id), Some(&t2.id));

    let state = current_playback_state().unwrap();
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.current_track.as_ref().map(|t| &t.id), Some(&t2.id));
    assert_eq!(state.duration_ms, 242_000);
    assert_eq!(
        with_runtime_result(|rt| Ok(rt.radio_session().seed_track().map(|t| t.id.clone())))
            .unwrap(),
        Some(t2.id.clone())
    );
    assert_eq!(
        with_runtime_result(|rt| Ok(rt.backend_open_count())).unwrap(),
        0
    );

    // 1. Primary stream resolution (empty exclude_clients -> resolve_stream)
    let resolved =
        resolve_stream_source(t2.id.clone(), PlaybackMediaMode::Song, Vec::new()).unwrap();
    assert_eq!(resolver.resolve_calls.load(Ordering::SeqCst), 1);
    assert_eq!(resolved.track_id, t2.id);
    assert_eq!(resolved.url, "https://cdn.example/exo-2/android_vr.m4a");
    assert_eq!(resolved.mime_type, "audio/mp4");
    assert_eq!(resolved.codec, AudioCodec::Aac);
    assert_eq!(resolved.duration_ms, 242_000);
    assert_eq!(resolved.winning_client.as_deref(), Some("ANDROID_VR"));
    assert_eq!(
        resolved.headers,
        vec![("User-Agent".to_string(), "AndroidVR-UA".to_string())]
    );
    assert_eq!(
        with_runtime_result(|rt| Ok(rt.backend_open_count())).unwrap(),
        0
    );

    // 2. Retry after HTTP 403 excluding winning client -> resolve_stream_excluding
    let retried = resolve_stream_source(
        t2.id.clone(),
        PlaybackMediaMode::Video,
        vec!["ANDROID_VR".to_string()],
    )
    .unwrap();
    assert_eq!(
        *resolver.excluded_calls.lock().unwrap(),
        vec![vec!["ANDROID_VR".to_string()]]
    );
    assert_eq!(retried.url, "https://cdn.example/exo-2/visionos.webm");
    assert_eq!(retried.mime_type, "audio/webm");
    assert_eq!(retried.codec, AudioCodec::Opus);
    assert_eq!(retried.duration_ms, 242_000);
    assert_eq!(retried.winning_client.as_deref(), Some("VISIONOS"));
    assert_eq!(
        retried.headers,
        vec![
            ("User-Agent".to_string(), "VisionOS-UA".to_string()),
            (
                "Origin".to_string(),
                "https://music.youtube.com".to_string()
            ),
            (
                "Referer".to_string(),
                "https://music.youtube.com/".to_string()
            ),
        ]
    );
    assert_eq!(
        with_runtime_result(|rt| Ok(rt.backend_open_count())).unwrap(),
        0
    );

    // 3. Track not in current queue resolves with duration_ms == 0 and still 0 backend opens
    let unqueued_id = TrackId {
        provider: ProviderId::YouTube,
        external_id: "exo-unqueued".to_string(),
    };
    let unqueued =
        resolve_stream_source(unqueued_id.clone(), PlaybackMediaMode::Song, Vec::new()).unwrap();
    assert_eq!(unqueued.track_id, unqueued_id);
    assert_eq!(unqueued.duration_ms, 0);
    assert_eq!(
        with_runtime_result(|rt| Ok(rt.backend_open_count())).unwrap(),
        0
    );
}

#[test]
fn ffi_api_list_and_browse_music_genres_caches_and_falls_back() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("m8b_genres_ffi");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let audio: Arc<dyn AudioSourceProvider> = Arc::new(StubAudioSource::new(Duration::ZERO));
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    let mock_http = Arc::new(ScriptedMockHttpClient::new(vec![
        // 1. list_music_genres -> FEmusic_moods_and_genres
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{
                "contents": {
                    "singleColumnBrowseResultsRenderer": {
                        "tabs": [{
                            "tabRenderer": {
                                "content": {
                                    "sectionListRenderer": {
                                        "contents": [{
                                            "gridRenderer": {
                                                "items": [{
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Latin"}]},
                                                        "solid": {"leftStripeColor": 4294927999},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX1lMbVZ"}}
                                                    }
                                                }]
                                            }
                                        }]
                                    }
                                }
                            }
                        }]
                    }
                }
            }"#.to_string(),
        }),
        // 2. browse_music_genre("Latina / Reggaetón", None) -> FEmusic_moods_and_genres_category
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{
                "header": {"musicHeaderRenderer": {"title": {"runs": [{"text": "Latin"}]}}},
                "contents": {
                    "singleColumnBrowseResultsRenderer": {
                        "tabs": [{
                            "tabRenderer": {
                                "content": {
                                    "sectionListRenderer": {
                                        "contents": [{
                                            "musicCarouselShelfRenderer": {
                                                "contents": [{
                                                    "musicTwoRowItemRenderer": {
                                                        "title": {"runs": [{"text": "Viva Latino"}]},
                                                        "subtitle": {"runs": [{"text": "YouTube Music"}]},
                                                        "navigationEndpoint": {"browseEndpoint": {"browseId": "VLRDCLAK5uy_viva"}}
                                                    }
                                                }]
                                            }
                                        }]
                                    }
                                }
                            }
                        }]
                    }
                }
            }"#.to_string(),
        }),
        // 3. browse_music_genre("Obscure Niche", None) -> unmapped, falls back to /search (empty -> StubAudioSource)
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: r#"{"contents":{}}"#.to_string(),
        }),
    ]));

    with_runtime_result(|rt| {
        rt.configure_providers(store, audio, lyrics);
        rt.set_http_client(mock_http);
        Ok(())
    })
    .unwrap();

    // 1. list_music_genres fetches and caches
    let genres = list_music_genres().unwrap();
    assert_eq!(genres.len(), 1);
    assert_eq!(genres[0].title, "Latin");
    assert_eq!(genres[0].params, "ggMPOg1uX1lMbVZ");
    assert_eq!(genres[0].color_argb, Some(4294927999));

    // Second call hits 30m cache (0 extra requests)
    assert_eq!(list_music_genres().unwrap(), genres);

    // 2. browse_music_genre resolves alias + caches category response
    let latin = browse_music_genre("Latina / Reggaetón".to_string(), None).unwrap();
    assert_eq!(latin.title, "Latin");
    assert!(!latin.used_fallback_search);
    assert_eq!(latin.playlists.len(), 1);
    assert_eq!(latin.playlists[0].browse_id, "VLRDCLAK5uy_viva");
    assert_eq!(
        browse_music_genre(
            "Latina / Reggaetón".to_string(),
            Some("ggMPOg1uX1lMbVZ".to_string())
        )
        .unwrap(),
        latin
    );

    // 3. Unmapped genre falls back cleanly to "{genre} hits playlist" search
    let fallback = browse_music_genre("Obscure Niche".to_string(), None).unwrap();
    assert!(fallback.used_fallback_search);
    assert_eq!(fallback.title, "Obscure Niche");
    assert_eq!(fallback.songs.len(), 1);
    assert_eq!(
        fallback.songs[0].id.external_id,
        "Obscure Niche hits playlist"
    );
}

#[test]
fn ffi_api_resolve_stream_source_hits_cache_and_accepts_visionos_opus_fast_path() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("patch1_cache_opus_ffi");
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));

    let future_expire_secs = (flumusic_ffi::runtime::wall_clock_epoch_ms() / 1_000) + 3_600;
    let opus_url = format!("https://cdn.example/visionos-251?itag=251&expire={future_expire_secs}");
    let hls_master =
        format!("https://manifest.googlevideo.com/api/manifest/hls_variant/expire/{future_expire_secs}/index.m3u8");
    let hls_234 =
        format!("https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/{future_expire_secs}/itag/234/index.m3u8");

    let mock_http: Arc<dyn HttpClient> = Arc::new(ScriptedMockHttpClient::new(vec![
        // 1. Primary VISIONOS fast-path returns Opus itag 251 directly (no /visitor_id pre-fetch)
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: format!(
                r#"{{"playabilityStatus":{{"status":"OK"}},"streamingData":{{"hlsManifestUrl":"{hls_master}","adaptiveFormats":[{{"itag":251,"url":"{opus_url}","mimeType":"audio/webm; codecs=\"opus\"","bitrate":160000,"audioSampleRate":"48000","audioChannels":2}}]}}}}"#
            ),
        }),
        // 2. When VISIONOS progressive is excluded, VISIONOS HLS fetches /player + master m3u8
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: format!(
                r#"{{"playabilityStatus":{{"status":"OK"}},"streamingData":{{"hlsManifestUrl":"{hls_master}"}}}}"#
            ),
        }),
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: format!(
                "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"234\",DEFAULT=YES,URI=\"{hls_234}\"\n"
            ),
        }),
    ]));

    let provider: Arc<dyn AudioSourceProvider> = Arc::new(
        flumusic_core::providers::YouTubeAudioSourceProvider::new(Arc::clone(&mock_http))
            .with_base_url("https://yt.test"),
    );

    with_runtime_result(|rt| {
        rt.configure_providers(store, provider, lyrics);
        Ok(())
    })
    .unwrap();

    let track_id = TrackId {
        provider: ProviderId::YouTube,
        external_id: "fast-opus-1".to_string(),
    };

    // Call 1: hits VISIONOS once, accepts Opus immediately
    let first =
        resolve_stream_source(track_id.clone(), PlaybackMediaMode::Song, Vec::new()).unwrap();
    assert_eq!(first.codec, AudioCodec::Opus);
    assert_eq!(first.mime_type, "audio/webm");
    assert_eq!(first.url, opus_url);
    assert_eq!(first.winning_client.as_deref(), Some("VISIONOS"));

    // Call 2: hits in-memory StreamSource cache (0 extra network calls; ScriptedHttpClient has only HLS responses left)
    let second =
        resolve_stream_source(track_id.clone(), PlaybackMediaMode::Song, Vec::new()).unwrap();
    assert_eq!(second, first);

    // Call 3: excluding VISIONOS invalidates cache and switches to VISIONOS_HLS group "234"
    let hls = resolve_stream_source(
        track_id,
        PlaybackMediaMode::Song,
        vec!["VISIONOS".to_string()],
    )
    .unwrap();
    assert_eq!(hls.winning_client.as_deref(), Some("VISIONOS_HLS"));
    assert_eq!(hls.mime_type, "application/x-mpegURL");
    assert_eq!(hls.url, hls_234);
}

#[test]
fn patch5_autoplay_persists_across_runtime_restart() {
    let db = TempDbPath::new("patch5_autoplay_persist");
    let mut rt1 = FfiRuntime::new();
    rt1.init_runtime(db.as_str()).unwrap();
    assert!(!rt1.is_autoplay_enabled());
    assert!(rt1.set_autoplay_enabled(true));
    assert!(rt1.is_autoplay_enabled());
    drop(rt1);

    let mut rt2 = FfiRuntime::new();
    rt2.init_runtime(db.as_str()).unwrap();
    assert!(
        rt2.is_autoplay_enabled(),
        "autoplay_enabled MUST persist in SQLite across runtime restarts"
    );
}

#[test]
fn patch5_queue_snapshot_storage_stats_diagnostics_and_offline_smart_downloads_work_end_to_end() {
    let _guard = GLOBAL_API_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let db = TempDbPath::new("patch5_full_e2e");
    flumusic_ffi::api::init_runtime(db.as_str().to_string()).unwrap();

    // 1. Preferences round-trip + clamping + lyrics provider order
    let mut prefs = flumusic_ffi::api::get_app_preferences().unwrap();
    prefs.audio_quality_wifi = AudioQuality::Lossless;
    prefs.audio_quality_cellular = AudioQuality::Standard;
    prefs.autoplay_enabled = true;
    prefs.audio_cache_limit_mb = 1024;
    prefs.smart_download_enabled = true;
    prefs.smart_download_wifi_only = true;
    prefs.smart_download_limit_mb = 128;
    prefs.lyrics_provider_order = vec!["unison".to_string(), "lrclib".to_string()];
    let saved = flumusic_ffi::api::set_app_preferences(prefs).unwrap();
    assert_eq!(saved.audio_cache_limit_mb, 1024);
    assert_eq!(saved.lyrics_provider_order, vec!["unison", "lrclib"]);
    assert!(flumusic_ffi::api::is_autoplay_enabled().unwrap());

    // 2. Persistent queue snapshot with separated scalar position_ms update
    let t1 = sample_track("dl-1", "Offline Song One");
    let t2 = sample_track("dl-2", "Frequent Song Two");
    let _ = select_queue_tracks(vec![t1.clone(), t2.clone()], 0).unwrap();
    flumusic_ffi::api::save_queue_snapshot(12_345).unwrap();
    flumusic_ffi::api::update_queue_position_ms(67_890).unwrap();
    let restored = flumusic_ffi::api::restore_queue_snapshot()
        .unwrap()
        .expect("queue snapshot must restore");
    assert_eq!(restored.queue.items.len(), 2);
    assert_eq!(restored.queue.current_index, Some(0));
    assert_eq!(restored.position_ms, 67_890);

    // 3. Redacted diagnostics never leak cookies/tokens
    flumusic_core::logging::warn(
        "Cookie: SID=SUPER_SECRET_SID; SAPISID=TOP_SECRET_SAP https://cdn.test/v?sig=SIG123&pot=POT456",
    );
    let diag = flumusic_ffi::api::export_redacted_diagnostics();
    assert!(diag.contains("Flumusic Redacted Diagnostics"));
    assert!(!diag.contains("SUPER_SECRET_SID"));
    assert!(!diag.contains("TOP_SECRET_SAP"));
    assert!(!diag.contains("SIG123"));
    assert!(!diag.contains("POT456"));

    // 4. Offline download MVP (manual 1-tap -> local file -> offline-first resolve_stream_source!)
    let store: Arc<dyn MetadataSyncProvider> =
        Arc::new(SqliteMetadataStore::open_file(db.as_str()).unwrap());
    let lyrics: Arc<dyn LyricsProvider> = Arc::new(CountingLyricsProvider::new(Duration::ZERO));
    let audio_bytes = b"OggS_FAKE_OPUS_OFFLINE_PAYLOAD_1234567890".to_vec();
    let mock_http: Arc<dyn HttpClient> = Arc::new(ScriptedMockHttpClient::new(vec![
        // Single 200 OK payload for download_track_offline
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "audio/webm".to_string())],
            body: String::from_utf8(audio_bytes.clone()).unwrap(),
        }),
    ]));
    let provider: Arc<dyn AudioSourceProvider> = Arc::new(MockStreamResolverProvider::new());
    with_runtime_result(|rt| {
        rt.configure_providers(Arc::clone(&store), provider, lyrics);
        rt.set_http_client(mock_http);
        Ok(())
    })
    .unwrap();

    let downloaded = flumusic_ffi::api::download_track_offline(t1.clone(), false).unwrap();
    assert_eq!(
        downloaded.status,
        flumusic_core::domain::DownloadStatus::Downloaded
    );
    assert_eq!(downloaded.progress_percent, 100);
    assert_eq!(downloaded.size_bytes, audio_bytes.len() as u64);
    let local_path = downloaded.file_path.as_deref().unwrap();
    assert!(std::path::Path::new(local_path).is_file());

    // Offline-first precedence: resolve_stream_source returns OFFLINE_LOCAL without network!
    let offline_stream =
        resolve_stream_source(t1.id.clone(), PlaybackMediaMode::Song, Vec::new()).unwrap();
    assert_eq!(
        offline_stream.winning_client.as_deref(),
        Some("OFFLINE_LOCAL")
    );
    assert_eq!(offline_stream.url, local_path);

    let stats = flumusic_ffi::api::get_storage_stats().unwrap();
    assert_eq!(stats.downloaded_tracks, 1);
    assert_eq!(stats.downloads_bytes, audio_bytes.len() as u64);

    // 5. Smart auto-download frequency planner picks t2 after >= 2 plays (skips already-downloaded t1)
    for ts in [1_000_u64, 2_000_u64, 3_000_u64] {
        flumusic_ffi::api::record_play(t2.clone(), ts).unwrap();
    }
    let plan = flumusic_ffi::api::plan_smart_downloads().unwrap();
    assert_eq!(plan.candidates_to_download.len(), 1);
    assert_eq!(plan.candidates_to_download[0].id, t2.id);

    // Cleanup downloaded file
    assert!(flumusic_ffi::api::delete_downloaded_track(t1.id.clone()).unwrap());
    assert!(!std::path::Path::new(local_path).exists());
    assert_eq!(
        flumusic_ffi::api::get_storage_stats()
            .unwrap()
            .downloaded_tracks,
        0
    );
}
