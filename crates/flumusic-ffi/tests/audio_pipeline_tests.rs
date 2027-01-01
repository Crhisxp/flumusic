#![cfg(not(target_os = "android"))]

use std::collections::HashMap;
use std::f64::consts::PI;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flumusic_core::audio::{
    AudioDecoder, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE_HZ, STATE_EMIT_MIN_INTERVAL_MS,
};
use flumusic_core::domain::{
    AudioCodec, AudioQuality, PlaybackError, PlaybackState, PlaybackStatus, ProviderId,
    SearchResult, StreamSource, Track, TrackId,
};
use flumusic_core::providers::{set_stream_winning_client, AudioSourceProvider};
use flumusic_ffi::runtime::{
    DecoderFactory, FfiRuntime, RuntimeHandle, StateSink, INITIAL_PREBUFFER_MS,
    INITIAL_PREBUFFER_SAMPLES,
};

fn make_track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: id.to_string(),
        },
        title: format!("Track {id}"),
        artist: "Test Artist".to_string(),
        album: Some("Test Album".to_string()),
        duration_ms,
        artwork_url: None,
        explicit: false,
    }
}

fn make_source(track_id: &TrackId, uri: &str) -> StreamSource {
    StreamSource {
        track_id: track_id.clone(),
        uri: uri.to_string(),
        codec: AudioCodec::Pcm,
        quality: AudioQuality::Lossless,
        bitrate_kbps: 1536,
        sample_rate_hz: DEFAULT_SAMPLE_RATE_HZ,
        channels: DEFAULT_CHANNELS,
        headers: Vec::new(),
        expires_at_epoch_ms: None,
        is_local: false,
    }
}

fn generate_stereo_sine_f32(
    freq_hz: f64,
    start_frame: usize,
    frame_count: usize,
    amplitude: f32,
) -> Vec<f32> {
    let mut out = Vec::with_capacity(frame_count * 2);
    for i in 0..frame_count {
        let phase =
            2.0 * PI * freq_hz * ((start_frame + i) as f64) / f64::from(DEFAULT_SAMPLE_RATE_HZ);
        let sample = (phase.sin() as f32) * amplitude;
        out.push(sample);
        out.push(sample);
    }
    out
}

fn build_pcm16_wav(
    sample_rate_hz: u32,
    channels: u16,
    frame_count: usize,
    freq_hz: f64,
) -> Vec<u8> {
    let total_samples = frame_count * usize::from(channels);
    let data_bytes = (total_samples * 2) as u32;
    let byte_rate = sample_rate_hz * u32::from(channels) * 2;
    let block_align = channels * 2;
    let riff_size = 36 + data_bytes;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate_hz.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..frame_count {
        let phase = 2.0 * PI * freq_hz * (i as f64) / f64::from(sample_rate_hz);
        let sample = (phase.sin() * 16_000.0) as i16;
        for _ in 0..channels {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
    }
    wav
}

#[derive(Clone)]
struct RecordingSink {
    states: Arc<Mutex<Vec<PlaybackState>>>,
}

impl RecordingSink {
    fn new() -> Self {
        Self {
            states: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn snapshot(&self) -> Vec<PlaybackState> {
        self.states.lock().unwrap().clone()
    }
}

impl StateSink for RecordingSink {
    fn emit(&mut self, state: PlaybackState) -> bool {
        self.states.lock().unwrap().push(state);
        true
    }
}

struct MockAudioSource {
    sources: Mutex<HashMap<String, Result<StreamSource, PlaybackError>>>,
    resolve_calls: Arc<AtomicUsize>,
}

impl MockAudioSource {
    fn new(entries: Vec<(String, Result<StreamSource, PlaybackError>)>) -> Self {
        Self {
            sources: Mutex::new(entries.into_iter().collect()),
            resolve_calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl AudioSourceProvider for MockAudioSource {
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
        self.sources
            .lock()
            .unwrap()
            .get(&track_id.external_id)
            .cloned()
            .unwrap_or_else(|| {
                Err(PlaybackError::SourceResolutionFailed {
                    provider: track_id.provider.clone(),
                    detail: format!("unknown track {}", track_id.external_id),
                    recoverable: true,
                })
            })
    }
}

struct ScriptedDecoder {
    pcm: Vec<f32>,
    cursor: usize,
    chunk_samples: usize,
    seek_positions: Arc<Mutex<Vec<u64>>>,
    alive: Arc<AtomicBool>,
}

impl Drop for ScriptedDecoder {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl AudioDecoder for ScriptedDecoder {
    fn next_pcm_chunk(&mut self, out: &mut Vec<f32>) -> Result<bool, PlaybackError> {
        out.clear();
        if self.cursor >= self.pcm.len() {
            return Ok(false);
        }
        let end = (self.cursor + self.chunk_samples).min(self.pcm.len());
        out.extend_from_slice(&self.pcm[self.cursor..end]);
        self.cursor = end;
        Ok(true)
    }

    fn seek_ms(&mut self, position_ms: u64) -> Result<(), PlaybackError> {
        self.seek_positions.lock().unwrap().push(position_ms);
        let frames = (position_ms * u64::from(DEFAULT_SAMPLE_RATE_HZ)) / 1_000;
        let sample_offset = (frames as usize) * usize::from(DEFAULT_CHANNELS);
        self.cursor = sample_offset.min(self.pcm.len());
        Ok(())
    }

    fn sample_rate_hz(&self) -> u32 {
        DEFAULT_SAMPLE_RATE_HZ
    }

    fn channels(&self) -> u16 {
        DEFAULT_CHANNELS
    }
}

struct ScriptedDecoderFactory {
    tracks: HashMap<String, Vec<f32>>,
    chunk_samples: usize,
    seek_positions: Arc<Mutex<Vec<u64>>>,
    open_calls: Arc<AtomicUsize>,
    active_decoders: Arc<Mutex<Vec<Arc<AtomicBool>>>>,
    fail_on_open: Option<PlaybackError>,
}

impl ScriptedDecoderFactory {
    fn new(tracks: Vec<(String, Vec<f32>)>, chunk_samples: usize) -> Self {
        Self {
            tracks: tracks.into_iter().collect(),
            chunk_samples,
            seek_positions: Arc::new(Mutex::new(Vec::new())),
            open_calls: Arc::new(AtomicUsize::new(0)),
            active_decoders: Arc::new(Mutex::new(Vec::new())),
            fail_on_open: None,
        }
    }
}

impl DecoderFactory for ScriptedDecoderFactory {
    fn open(
        &self,
        source: &StreamSource,
        _renewer: Option<Arc<dyn AudioSourceProvider>>,
    ) -> Result<Box<dyn AudioDecoder>, PlaybackError> {
        self.open_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(ref err) = self.fail_on_open {
            return Err(err.clone());
        }
        let pcm = self
            .tracks
            .get(&source.track_id.external_id)
            .cloned()
            .unwrap_or_default();
        let alive = Arc::new(AtomicBool::new(true));
        self.active_decoders
            .lock()
            .unwrap()
            .push(Arc::clone(&alive));
        Ok(Box::new(ScriptedDecoder {
            pcm,
            cursor: 0,
            chunk_samples: self.chunk_samples,
            seek_positions: Arc::clone(&self.seek_positions),
            alive,
        }))
    }
}

fn wait_until<F>(timeout: Duration, mut pred: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    pred()
}

fn new_runtime_with_mocks(
    source_provider: Arc<dyn AudioSourceProvider>,
    decoder_factory: Option<Arc<dyn DecoderFactory>>,
) -> (RuntimeHandle, RecordingSink) {
    let mut rt = FfiRuntime::new();
    let store = Arc::new(flumusic_core::storage::SqliteMetadataStore::open_in_memory().unwrap());
    let lyrics = Arc::new(flumusic_core::providers::CompositeLyricsProvider::new(
        Vec::new(),
        store.clone(),
    ));
    rt.configure_providers(store, source_provider, lyrics);
    if let Some(factory) = decoder_factory {
        rt.set_decoder_factory(factory);
    }
    let sink = RecordingSink::new();
    rt.add_subscriber(Box::new(sink.clone()));
    (RuntimeHandle::new(rt), sink)
}

#[test]
fn play_track_decodes_on_worker_renders_pcm_and_emits_throttled_states() {
    let track = make_track("t1", 200);
    let src = make_source(&track.id, "mock://t1");
    let pcm = generate_stereo_sine_f32(440.0, 0, 9_600, 0.5); // 200 ms @ 48 kHz

    let provider = Arc::new(MockAudioSource::new(vec![("t1".to_string(), Ok(src))]));
    let factory = Arc::new(ScriptedDecoderFactory::new(
        vec![("t1".to_string(), pcm)],
        1_920,
    ));

    let (handle, sink) = new_runtime_with_mocks(provider, Some(factory));
    handle.play_track(track).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| {
                rt.current_state().status == PlaybackStatus::Playing
                    && rt.current_state().buffered_ms >= 190
            })
            .unwrap()
    }));

    // Pump 15 callbacks (150 ms) with explicit timestamps to verify throttling (<= 10 Hz).
    handle
        .with(|rt| {
            for step in 1..=15 {
                rt.pump_output(step * 10).unwrap();
            }
        })
        .unwrap();

    let captured = handle.with(|rt| rt.captured_pcm()).unwrap();
    assert!(!captured.is_empty());
    assert!(captured.iter().any(|s| s.abs() > 0.01));

    let emitted = sink.snapshot();
    let statuses: Vec<PlaybackStatus> = emitted.iter().map(|s| s.status).collect();
    assert!(statuses.contains(&PlaybackStatus::Loading));
    assert!(statuses.contains(&PlaybackStatus::Playing));
    const { assert!(STATE_EMIT_MIN_INTERVAL_MS == 100) };
    assert!(
        emitted.len() <= 5,
        "expected throttled emissions, got {}",
        emitted.len()
    );

    handle.stop_producer().unwrap();
}

#[test]
fn gapless_transition_across_two_tracks_with_single_backend_open_and_zero_underruns() {
    let track_a = make_track("a", 100);
    let track_b = make_track("b", 100);
    let src_a = make_source(&track_a.id, "mock://a");
    let src_b = make_source(&track_b.id, "mock://b");

    let pcm_a = generate_stereo_sine_f32(440.0, 0, 4_800, 0.5);
    let pcm_b = generate_stereo_sine_f32(440.0, 4_800, 4_800, 0.5);

    let provider = Arc::new(MockAudioSource::new(vec![
        ("a".to_string(), Ok(src_a)),
        ("b".to_string(), Ok(src_b)),
    ]));
    let factory = Arc::new(ScriptedDecoderFactory::new(
        vec![("a".to_string(), pcm_a), ("b".to_string(), pcm_b)],
        2_400,
    ));

    let (handle, _sink) = new_runtime_with_mocks(provider, Some(factory));
    handle
        .play_tracks(vec![track_a.clone(), track_b.clone()], 0)
        .unwrap();

    // Wait for Track A to be decoded into the ring buffer.
    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| {
                rt.current_state().status == PlaybackStatus::Playing
                    && rt.current_state().buffered_ms >= 90
            })
            .unwrap()
    }));

    // Pump 7 callbacks (70 ms = 70% of Track A) to trigger gapless preload of Track B.
    handle
        .with(|rt| {
            for step in 1..=7 {
                rt.pump_output(step * 10).unwrap();
            }
        })
        .unwrap();

    // Wait for worker thread to resolve, decode, and stage Track B.
    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| rt.current_state().buffered_ms >= 120)
            .unwrap()
    }));

    // Pump remaining 30 ms of Track A + 100 ms of Track B.
    handle
        .with(|rt| {
            for step in 8..=20 {
                rt.pump_output(step * 10).unwrap();
            }
        })
        .unwrap();

    let (state, open_count, underruns, captured) = handle
        .with(|rt| {
            (
                rt.current_state(),
                rt.backend_open_count(),
                rt.underrun_count(),
                rt.captured_pcm(),
            )
        })
        .unwrap();

    assert_eq!(open_count, 1);
    assert_eq!(underruns, 0);
    assert_eq!(
        state.current_track.as_ref().map(|t| t.id.clone()),
        Some(track_b.id)
    );
    assert_eq!(state.queue_index, Some(1));
    assert_eq!(captured.len(), 19_200);

    // Continuity check across the track boundary (sample 9,600).
    for i in 2..captured.len() {
        let delta = (captured[i] - captured[i - 2]).abs();
        assert!(delta <= 0.05, "discontinuity at sample {i}: delta={delta}");
    }

    handle.stop_producer().unwrap();
}

#[test]
fn seek_flushes_ring_buffer_and_restarts_producer_at_target_position() {
    let track = make_track("seek-t", 500);
    let src = make_source(&track.id, "mock://seek-t");
    let pcm = generate_stereo_sine_f32(330.0, 0, 24_000, 0.4); // 500 ms

    let provider = Arc::new(MockAudioSource::new(vec![("seek-t".to_string(), Ok(src))]));
    let factory = Arc::new(ScriptedDecoderFactory::new(
        vec![("seek-t".to_string(), pcm)],
        4_800,
    ));
    let seek_positions = Arc::clone(&factory.seek_positions);

    let (handle, _sink) = new_runtime_with_mocks(provider, Some(factory));
    handle.play_track(track).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| {
                rt.current_state().status == PlaybackStatus::Playing
                    && rt.current_state().buffered_ms >= 200
            })
            .unwrap()
    }));

    let seek_state = handle.seek(250).unwrap();
    assert_eq!(seek_state.position_ms, 250);

    assert!(wait_until(Duration::from_secs(2), || {
        seek_positions.lock().unwrap().contains(&250)
            && handle
                .with(|rt| {
                    rt.current_state().status == PlaybackStatus::Playing
                        && rt.current_state().buffered_ms >= 100
                })
                .unwrap()
    }));

    let state = handle.with(|rt| rt.current_state()).unwrap();
    assert_eq!(state.position_ms, 250);

    handle.stop_producer().unwrap();
}

#[test]
fn pause_stops_and_joins_producer_worker_and_play_resumes_cleanly() {
    let track = make_track("pause-t", 300);
    let src = make_source(&track.id, "mock://pause-t");
    let pcm = generate_stereo_sine_f32(523.25, 0, 14_400, 0.4); // 300 ms

    let provider = Arc::new(MockAudioSource::new(vec![("pause-t".to_string(), Ok(src))]));
    let factory = Arc::new(ScriptedDecoderFactory::new(
        vec![("pause-t".to_string(), pcm)],
        2_400,
    ));
    let open_calls = Arc::clone(&factory.open_calls);
    let active_decoders = Arc::clone(&factory.active_decoders);

    let (handle, _sink) = new_runtime_with_mocks(provider, Some(factory));
    handle.play_track(track).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| rt.current_state().status == PlaybackStatus::Playing)
            .unwrap()
    }));

    let paused = handle.pause().unwrap();
    assert_eq!(paused.status, PlaybackStatus::Paused);

    // Every decoder created by the stopped worker must have been dropped (no orphaned worker).
    assert!(active_decoders
        .lock()
        .unwrap()
        .iter()
        .all(|alive| !alive.load(Ordering::SeqCst)));

    let opens_before_resume = open_calls.load(Ordering::SeqCst);
    let resumed = handle.play().unwrap();
    assert_eq!(resumed.status, PlaybackStatus::Playing);

    assert!(wait_until(Duration::from_secs(2), || {
        open_calls.load(Ordering::SeqCst) > opens_before_resume
            && handle
                .with(|rt| rt.current_state().buffered_ms > 0)
                .unwrap()
    }));

    handle.stop_producer().unwrap();
}

#[test]
fn http_403_renewal_end_to_end_through_range_reader_and_symphonia_decoder() {
    let wav_bytes = build_pcm16_wav(48_000, 2, 4_800, 440.0); // 100 ms stereo WAV
    let server_bytes = wav_bytes.clone();
    let expired_hits = Arc::new(AtomicUsize::new(0));
    let fresh_hits = Arc::new(AtomicUsize::new(0));
    let expired_hits_srv = Arc::clone(&expired_hits);
    let fresh_hits_srv = Arc::clone(&fresh_hits);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop_server = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_server);
    listener.set_nonblocking(true).unwrap();

    let server_handle = thread::spawn(move || {
        while !stop_srv.load(Ordering::SeqCst) {
            let Ok((mut stream, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            let _ = stream.set_nonblocking(false);
            let mut req_buf = [0u8; 2048];
            let Ok(n) = stream.read(&mut req_buf) else {
                continue;
            };
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let first_line = req.lines().next().unwrap_or("");

            if first_line.contains("/expired.wav") {
                expired_hits_srv.fetch_add(1, Ordering::SeqCst);
                let resp =
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
                continue;
            }

            if first_line.contains("/fresh.wav") {
                fresh_hits_srv.fetch_add(1, Ordering::SeqCst);
                let total = server_bytes.len();
                let range_line = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .unwrap_or("range: bytes=0-");
                let (_, spec) = range_line.split_once('=').unwrap_or(("range", "0-"));
                let (s, e) = spec.trim().split_once('-').unwrap_or(("0", ""));
                let start: usize = s.parse().unwrap_or(0).min(total.saturating_sub(1));
                let end: usize = e
                    .parse::<usize>()
                    .unwrap_or(total.saturating_sub(1))
                    .min(total.saturating_sub(1));
                let slice = &server_bytes[start..=end];
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    slice.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(slice);
            }
        }
    });

    struct RenewingAudioSource {
        expired_url: String,
        fresh_url: String,
        calls: Arc<AtomicUsize>,
    }

    impl AudioSourceProvider for RenewingAudioSource {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }

        fn search(&self, _query: &str) -> Result<SearchResult, PlaybackError> {
            unreachable!()
        }

        fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let uri = if n == 0 {
                self.expired_url.clone()
            } else {
                self.fresh_url.clone()
            };
            Ok(make_source(track_id, &uri))
        }
    }

    let resolve_calls = Arc::new(AtomicUsize::new(0));
    let provider = Arc::new(RenewingAudioSource {
        expired_url: format!("http://{addr}/expired.wav"),
        fresh_url: format!("http://{addr}/fresh.wav"),
        calls: Arc::clone(&resolve_calls),
    });

    // Pass `None` so FfiRuntime uses its default SymphoniaDecoderFactory + RangeHttpStreamReader.
    let (handle, _sink) = new_runtime_with_mocks(provider, None);
    let track = make_track("renew-t", 100);
    handle.play_track(track).unwrap();

    assert!(wait_until(Duration::from_secs(5), || {
        handle
            .with(|rt| {
                rt.current_state().status == PlaybackStatus::Playing
                    && rt.current_state().buffered_ms >= 50
            })
            .unwrap()
    }));

    handle
        .with(|rt| {
            for step in 1..=5 {
                rt.pump_output(step * 10).unwrap();
            }
        })
        .unwrap();

    let captured = handle.with(|rt| rt.captured_pcm()).unwrap();
    assert!(captured.iter().any(|s| s.abs() > 0.01));
    assert!(expired_hits.load(Ordering::SeqCst) >= 1);
    assert!(fresh_hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 2);

    handle.stop_producer().unwrap();
    stop_server.store(true, Ordering::SeqCst);
    let _ = server_handle.join();
}

#[test]
fn worker_reports_recoverable_error_to_subscribers_without_panicking() {
    let track = make_track("err-t", 100);
    let expected_err = PlaybackError::SourceResolutionFailed {
        provider: ProviderId::YouTube,
        detail: "simulated resolution failure".to_string(),
        recoverable: true,
    };
    let provider = Arc::new(MockAudioSource::new(vec![(
        "err-t".to_string(),
        Err(expected_err.clone()),
    )]));

    let (handle, sink) = new_runtime_with_mocks(provider, None);
    handle.play_track(track).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| rt.current_state().status == PlaybackStatus::Error)
            .unwrap()
    }));

    let state = handle.with(|rt| rt.current_state()).unwrap();
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.last_error, Some(expected_err.clone()));

    let emitted = sink.snapshot();
    assert!(emitted
        .iter()
        .any(|s| s.status == PlaybackStatus::Error && s.last_error == Some(expected_err.clone())));

    handle.stop_producer().unwrap();

    // Also verify decode failure path.
    let track2 = make_track("dec-err", 100);
    let src2 = make_source(&track2.id, "mock://dec-err");
    let decode_err = PlaybackError::DecodeFailed {
        codec: Some(AudioCodec::Pcm),
        detail: "corrupt header".to_string(),
        recoverable: true,
    };
    let provider2 = Arc::new(MockAudioSource::new(vec![(
        "dec-err".to_string(),
        Ok(src2),
    )]));
    let mut failing_factory = ScriptedDecoderFactory::new(Vec::new(), 1024);
    failing_factory.fail_on_open = Some(decode_err.clone());

    let (handle2, sink2) = new_runtime_with_mocks(provider2, Some(Arc::new(failing_factory)));
    handle2.play_track(track2).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle2
            .with(|rt| rt.current_state().status == PlaybackStatus::Error)
            .unwrap()
    }));

    let emitted2 = sink2.snapshot();
    assert!(emitted2
        .iter()
        .any(|s| s.status == PlaybackStatus::Error && s.last_error == Some(decode_err.clone())));

    handle2.stop_producer().unwrap();
}

#[test]
fn queue_commands_and_output_latency_updates() {
    let t1 = make_track("q1", 100);
    let t2 = make_track("q2", 100);
    let t3 = make_track("q3", 100);
    let t4 = make_track("q4", 100);

    let provider = Arc::new(MockAudioSource::new(Vec::new()));
    let (handle, sink) = new_runtime_with_mocks(provider, None);

    // Invalid play_tracks indices.
    assert!(matches!(
        handle.play_tracks(Vec::new(), 0),
        Err(PlaybackError::InvalidQueueIndex { .. })
    ));
    assert!(matches!(
        handle.play_tracks(vec![t1.clone()], 1),
        Err(PlaybackError::InvalidQueueIndex { .. })
    ));

    let q = handle.add_to_queue(t1.clone()).unwrap();
    assert_eq!(q.len(), 1);
    assert_eq!(q.current_index, Some(0));

    let q = handle.add_to_queue(t3.clone()).unwrap();
    assert_eq!(q.len(), 2);

    let q = handle.insert_next(t2.clone()).unwrap();
    let ids: Vec<&str> = q.items.iter().map(|t| t.id.external_id.as_str()).collect();
    assert_eq!(ids, vec!["q1", "q2", "q3"]);

    let q = handle.add_to_queue(t4.clone()).unwrap();
    assert_eq!(q.len(), 4);

    let q = handle.reorder_queue(3, 1).unwrap();
    let ids: Vec<&str> = q.items.iter().map(|t| t.id.external_id.as_str()).collect();
    assert_eq!(ids, vec!["q1", "q4", "q2", "q3"]);

    let q = handle.remove_from_queue(1).unwrap();
    let ids: Vec<&str> = q.items.iter().map(|t| t.id.external_id.as_str()).collect();
    assert_eq!(ids, vec!["q1", "q2", "q3"]);

    let updated = handle.update_output_latency_ms(42).unwrap();
    assert_eq!(updated.output_latency_ms, 42);
    assert!(sink.snapshot().iter().any(|s| s.output_latency_ms == 42));
}

#[test]
fn worker_re_resolves_excluding_winning_client_once_when_first_decoder_open_fails() {
    struct FallbackExcludingAudioSource {
        excluded_calls: Arc<Mutex<Vec<Vec<String>>>>,
    }

    impl AudioSourceProvider for FallbackExcludingAudioSource {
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
            let mut src = StreamSource {
                track_id: track_id.clone(),
                uri: "mock://bad-opus".to_string(),
                codec: AudioCodec::Opus,
                quality: AudioQuality::High,
                bitrate_kbps: 160,
                sample_rate_hz: 48_000,
                channels: 2,
                headers: Vec::new(),
                expires_at_epoch_ms: None,
                is_local: false,
            };
            set_stream_winning_client(&mut src, "VISIONOS");
            Ok(src)
        }

        fn resolve_stream_excluding(
            &self,
            track_id: &TrackId,
            excluded_clients: &[&str],
        ) -> Result<StreamSource, PlaybackError> {
            self.excluded_calls
                .lock()
                .unwrap()
                .push(excluded_clients.iter().map(|s| (*s).to_string()).collect());
            let mut src = StreamSource {
                track_id: track_id.clone(),
                uri: "mock://good-aac".to_string(),
                codec: AudioCodec::Aac,
                quality: AudioQuality::High,
                bitrate_kbps: 128,
                sample_rate_hz: 44_100,
                channels: 2,
                headers: Vec::new(),
                expires_at_epoch_ms: None,
                is_local: false,
            };
            set_stream_winning_client(&mut src, "ANDROID_VR");
            Ok(src)
        }
    }

    struct CodecFilteredDecoderFactory {
        pcm: Vec<f32>,
        open_uris: Arc<Mutex<Vec<String>>>,
    }

    impl DecoderFactory for CodecFilteredDecoderFactory {
        fn open(
            &self,
            source: &StreamSource,
            _renewer: Option<Arc<dyn AudioSourceProvider>>,
        ) -> Result<Box<dyn AudioDecoder>, PlaybackError> {
            self.open_uris.lock().unwrap().push(source.uri.clone());
            if source.codec == AudioCodec::Opus {
                return Err(PlaybackError::DecodeFailed {
                    codec: Some(AudioCodec::Opus),
                    detail: "unsupported opus".to_string(),
                    recoverable: false,
                });
            }
            Ok(Box::new(ScriptedDecoder {
                pcm: self.pcm.clone(),
                cursor: 0,
                chunk_samples: 1_920,
                seek_positions: Arc::new(Mutex::new(Vec::new())),
                alive: Arc::new(AtomicBool::new(true)),
            }))
        }
    }

    let excluded_calls = Arc::new(Mutex::new(Vec::new()));
    let open_uris = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(FallbackExcludingAudioSource {
        excluded_calls: Arc::clone(&excluded_calls),
    });
    let factory = Arc::new(CodecFilteredDecoderFactory {
        pcm: generate_stereo_sine_f32(440.0, 0, 4_800, 0.5),
        open_uris: Arc::clone(&open_uris),
    });

    let (handle, _sink) = new_runtime_with_mocks(provider, Some(factory));
    let track = make_track("video-fallback", 100);
    handle.play_track(track).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| {
                rt.current_state().status == PlaybackStatus::Playing
                    && rt.current_state().buffered_ms >= 90
            })
            .unwrap()
    }));

    let state = handle.with(|rt| rt.current_state()).unwrap();
    assert_eq!(state.active_codec, Some(AudioCodec::Aac));
    assert_eq!(
        *excluded_calls.lock().unwrap(),
        vec![vec!["VISIONOS".to_string()]]
    );
    assert_eq!(
        *open_uris.lock().unwrap(),
        vec!["mock://bad-opus".to_string(), "mock://good-aac".to_string()]
    );

    handle.stop_producer().unwrap();
}

#[test]
fn producer_worker_holds_loading_during_prebuffer_emits_playing_with_buffer_and_aborts_on_cancel() {
    use std::sync::mpsc;

    assert_eq!(INITIAL_PREBUFFER_MS, 300);
    assert_eq!(INITIAL_PREBUFFER_SAMPLES, 28_800);

    struct GatedDecoder {
        chunk: Vec<f32>,
        chunks_emitted: usize,
        total_chunks: usize,
        gate_rx: Option<mpsc::Receiver<()>>,
        entered_prebuffer_tx: Option<mpsc::Sender<()>>,
    }

    impl AudioDecoder for GatedDecoder {
        fn next_pcm_chunk(&mut self, out: &mut Vec<f32>) -> Result<bool, PlaybackError> {
            out.clear();
            if self.chunks_emitted >= self.total_chunks {
                return Ok(false);
            }
            if self.chunks_emitted == 1 {
                if let Some(tx) = self.entered_prebuffer_tx.take() {
                    let _ = tx.send(());
                }
                if let Some(rx) = self.gate_rx.take() {
                    let _ = rx.recv();
                }
            }
            self.chunks_emitted += 1;
            out.extend_from_slice(&self.chunk);
            Ok(true)
        }

        fn seek_ms(&mut self, _position_ms: u64) -> Result<(), PlaybackError> {
            Ok(())
        }

        fn sample_rate_hz(&self) -> u32 {
            DEFAULT_SAMPLE_RATE_HZ
        }

        fn channels(&self) -> u16 {
            DEFAULT_CHANNELS
        }
    }

    struct GatedDecoderFactory {
        gate_rx: Mutex<Option<mpsc::Receiver<()>>>,
        entered_tx: Mutex<Option<mpsc::Sender<()>>>,
        chunk: Vec<f32>,
        total_chunks: usize,
    }

    impl DecoderFactory for GatedDecoderFactory {
        fn open(
            &self,
            _source: &StreamSource,
            _renewer: Option<Arc<dyn AudioSourceProvider>>,
        ) -> Result<Box<dyn AudioDecoder>, PlaybackError> {
            Ok(Box::new(GatedDecoder {
                chunk: self.chunk.clone(),
                chunks_emitted: 0,
                total_chunks: self.total_chunks,
                gate_rx: self.gate_rx.lock().unwrap().take(),
                entered_prebuffer_tx: self.entered_tx.lock().unwrap().take(),
            }))
        }
    }

    // 1) Verify Loading with position_ms == 0 is held while pre-decoding, then Playing has buffered_ms >= 300.
    let track = make_track("prebuf-t", 1_000);
    let src = make_source(&track.id, "mock://prebuf-t");
    let provider = Arc::new(MockAudioSource::new(vec![(
        "prebuf-t".to_string(),
        Ok(src),
    )]));

    let (entered_tx, entered_rx) = mpsc::channel();
    let (gate_tx, gate_rx) = mpsc::channel();
    // 4 chunks of 9,600 samples = 38,400 samples (400 ms > 300 ms INITIAL_PREBUFFER_SAMPLES).
    let factory = Arc::new(GatedDecoderFactory {
        gate_rx: Mutex::new(Some(gate_rx)),
        entered_tx: Mutex::new(Some(entered_tx)),
        chunk: generate_stereo_sine_f32(440.0, 0, 4_800, 0.3),
        total_chunks: 4,
    });

    let (handle, sink) = new_runtime_with_mocks(provider, Some(factory));
    handle.play_track(track).unwrap();

    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("worker entered prebuffer loop");

    // While gated mid-prebuffer, status must still be Loading/Buffering and position_ms == 0.
    let mid_state = handle.with(|rt| rt.current_state()).unwrap();
    assert!(matches!(
        mid_state.status,
        PlaybackStatus::Loading | PlaybackStatus::Buffering
    ));
    assert_eq!(mid_state.position_ms, 0);
    assert_eq!(mid_state.buffered_ms, 0);

    // Release gate so prebuffer finishes.
    gate_tx.send(()).unwrap();

    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .with(|rt| {
                rt.current_state().status == PlaybackStatus::Playing
                    && rt.current_state().buffered_ms >= INITIAL_PREBUFFER_MS
            })
            .unwrap()
    }));

    let emitted = sink.snapshot();
    assert!(emitted
        .iter()
        .all(|s| s.status != PlaybackStatus::Playing || s.buffered_ms >= INITIAL_PREBUFFER_MS));
    handle.stop_producer().unwrap();

    // 2) Cancellation during pre-buffer aborts cleanly without ever starting old track playback.
    let old_track = make_track("cancel-old", 1_000);
    let old_src = make_source(&old_track.id, "mock://cancel-old");
    let provider_cancel = Arc::new(MockAudioSource::new(vec![(
        "cancel-old".to_string(),
        Ok(old_src),
    )]));

    let (entered_tx2, entered_rx2) = mpsc::channel();
    let (gate_tx2, gate_rx2) = mpsc::channel();
    let factory_cancel = Arc::new(GatedDecoderFactory {
        gate_rx: Mutex::new(Some(gate_rx2)),
        entered_tx: Mutex::new(Some(entered_tx2)),
        chunk: generate_stereo_sine_f32(440.0, 0, 4_800, 0.3),
        total_chunks: 4,
    });

    let (handle2, sink2) = new_runtime_with_mocks(provider_cancel, Some(factory_cancel));
    handle2.play_track(old_track).unwrap();
    entered_rx2
        .recv_timeout(Duration::from_secs(2))
        .expect("worker2 entered prebuffer loop");

    // Cancel the worker epoch before releasing the gate so it is guaranteed to observe
    // cancellation and abort without transitioning to Playing.
    let old_worker = handle2.with(FfiRuntime::cancel_worker).unwrap();
    gate_tx2.send(()).unwrap();
    if let Some(worker) = old_worker {
        let _ = worker.join();
    }

    let state2 = handle2.with(|rt| rt.current_state()).unwrap();
    assert_eq!(state2.status, PlaybackStatus::Loading);
    assert_eq!(state2.buffered_ms, 0);
    assert!(sink2
        .snapshot()
        .iter()
        .all(|s| s.status != PlaybackStatus::Playing));
}
