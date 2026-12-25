use std::sync::{Arc, Mutex};

use flumusic_core::audio::STATE_EMIT_MIN_INTERVAL_MS;
use flumusic_ffi::api::{
    validate_lyrics_line, validate_playlist, validate_search_result, validate_stream_source,
    validate_track,
};
use flumusic_ffi::c_abi::{
    dispatch_command_on_runtime, flumusic_dispatch_background_command, BackgroundCommand,
    Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand,
    FFI_ERR_INVALID_COMMAND, FFI_ERR_PLAYBACK, FFI_OK,
};
use flumusic_ffi::runtime::{FfiRuntime, StateSink};
use flumusic_ffi::{
    AudioCodec, AudioQuality, AudioQueue, LyricsLine, LyricsSource, LyricsWord, PlaybackError,
    PlaybackState, PlaybackStatus, Playlist, ProviderId, RepeatMode, SearchResult, StreamSource,
    Track, TrackId,
};

struct RecordingSink {
    events: Arc<Mutex<Vec<PlaybackState>>>,
}

impl RecordingSink {
    fn new() -> (Self, Arc<Mutex<Vec<PlaybackState>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                events: Arc::clone(&events),
            },
            events,
        )
    }
}

impl StateSink for RecordingSink {
    fn emit(&mut self, state: PlaybackState) -> bool {
        let Ok(mut guard) = self.events.lock() else {
            return false;
        };
        guard.push(state);
        true
    }
}

struct DisconnectingSink;

impl StateSink for DisconnectingSink {
    fn emit(&mut self, _state: PlaybackState) -> bool {
        false
    }
}

fn make_track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: id.to_string(),
        },
        title: format!("Title {id}"),
        artist: "Artist".to_string(),
        album: Some("Album".to_string()),
        duration_ms,
        artwork_url: Some("https://example.com/art.jpg".to_string()),
        explicit: false,
    }
}

#[test]
fn canonical_domain_contract_round_trip_ac_cont_02() {
    // 1. Track + ProviderId + TrackId
    let track = make_track("yt-1", 210_000);
    let validated_track = validate_track(track.clone()).unwrap();
    assert_eq!(validated_track, track);
    assert!(validate_track(Track {
        id: TrackId {
            provider: ProviderId::Qobuz,
            external_id: "   ".to_string(),
        },
        ..track.clone()
    })
    .is_err());

    // 2. StreamSource + AudioCodec + AudioQuality
    let stream = StreamSource {
        track_id: TrackId {
            provider: ProviderId::Tidal,
            external_id: "td-1".to_string(),
        },
        uri: "https://example.com/stream.flac".to_string(),
        codec: AudioCodec::Flac,
        quality: AudioQuality::Lossless,
        bitrate_kbps: 1411,
        sample_rate_hz: 44_100,
        channels: 2,
        headers: vec![("Authorization".to_string(), "Bearer tok".to_string())],
        expires_at_epoch_ms: Some(1_800_000_000_000),
        is_local: false,
    };
    assert_eq!(validate_stream_source(stream.clone()).unwrap(), stream);
    assert!(validate_stream_source(StreamSource {
        uri: String::new(),
        ..stream.clone()
    })
    .is_err());
    assert!(validate_stream_source(StreamSource {
        sample_rate_hz: 0,
        ..stream.clone()
    })
    .is_err());

    // 3. LyricsLine + LyricsWord + LyricsSource
    let line = LyricsLine {
        start_ms: 1_000,
        end_ms: Some(3_000),
        text: "hello world".to_string(),
        words: Some(vec![
            LyricsWord {
                start_ms: 1_000,
                end_ms: 1_800,
                text: "hello".to_string(),
            },
            LyricsWord {
                start_ms: 1_900,
                end_ms: 3_000,
                text: "world".to_string(),
            },
        ]),
    };
    assert_eq!(
        validate_lyrics_line(line.clone(), LyricsSource::Lrclib).unwrap(),
        line
    );
    assert_eq!(
        validate_lyrics_line(line.clone(), LyricsSource::Embedded).unwrap(),
        line
    );
    assert_eq!(
        validate_lyrics_line(
            LyricsLine {
                words: None,
                end_ms: None,
                ..line.clone()
            },
            LyricsSource::None
        )
        .unwrap()
        .words,
        None
    );
    assert!(validate_lyrics_line(
        LyricsLine {
            start_ms: 5_000,
            end_ms: Some(4_000),
            ..line.clone()
        },
        LyricsSource::Lrclib
    )
    .is_err());
    assert!(validate_lyrics_line(
        LyricsLine {
            words: Some(vec![LyricsWord {
                start_ms: 2_000,
                end_ms: 1_500,
                text: "bad".to_string(),
            }]),
            ..line
        },
        LyricsSource::Lrclib
    )
    .is_err());

    // 4. AudioQueue + RepeatMode
    let mut rt = FfiRuntime::new();
    let track2 = make_track("yt-2", 180_000);
    let queue = AudioQueue::from_tracks(vec![track.clone(), track2.clone()]);
    assert!(queue.validate_invariants().is_ok());
    let loaded_state = rt.load_queue(queue.clone(), 0).unwrap();
    assert_eq!(loaded_state.status, PlaybackStatus::Loading);
    assert_eq!(rt.current_queue(), queue);

    let repeated = rt.set_repeat_mode(RepeatMode::All, 10).unwrap();
    assert_eq!(repeated.repeat_mode, RepeatMode::All);
    let shuffled = rt.set_shuffle(true, 42, 20).unwrap();
    assert!(shuffled.shuffle_enabled);
    assert!(rt.current_queue().validate_invariants().is_ok());

    // 5. PlaybackState + all PlaybackStatus variants
    let statuses = [
        PlaybackStatus::Idle,
        PlaybackStatus::Loading,
        PlaybackStatus::Buffering,
        PlaybackStatus::Playing,
        PlaybackStatus::Paused,
        PlaybackStatus::Ended,
        PlaybackStatus::Error,
    ];
    for status in statuses {
        let state = PlaybackState {
            status,
            current_track: Some(track.clone()),
            position_ms: 12_345,
            buffered_ms: 20_000,
            duration_ms: 210_000,
            queue_index: Some(0),
            repeat_mode: RepeatMode::One,
            shuffle_enabled: true,
            audio_focus_ducked: false,
            output_latency_ms: 35,
            active_codec: Some(AudioCodec::Opus),
            active_quality: Some(AudioQuality::High),
            last_error: None,
        };
        assert_eq!(state.status, status);
    }

    // 6. All 11 PlaybackError variants
    let local_id = TrackId {
        provider: ProviderId::LocalFile,
        external_id: "local-1".to_string(),
    };
    let all_errors = [
        PlaybackError::NetworkUnavailable {
            detail: "offline".to_string(),
            recoverable: true,
        },
        PlaybackError::StreamExpired {
            track_id: local_id.clone(),
            recoverable: true,
        },
        PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: "not found".to_string(),
            recoverable: false,
        },
        PlaybackError::RateLimited {
            provider: ProviderId::Qobuz,
            retry_after_ms: Some(1_000),
            recoverable: true,
        },
        PlaybackError::DecodeFailed {
            codec: Some(AudioCodec::Mp3),
            detail: "corrupt".to_string(),
            recoverable: false,
        },
        PlaybackError::AudioOutputUnavailable {
            detail: "no sink".to_string(),
            recoverable: true,
        },
        PlaybackError::AudioFocusDenied { recoverable: true },
        PlaybackError::InvalidQueueIndex {
            requested: 9,
            queue_len: 2,
            recoverable: true,
        },
        PlaybackError::StorageFailure {
            operation: "write".to_string(),
            detail: "full".to_string(),
            recoverable: false,
        },
        PlaybackError::LyricsUnavailable {
            track_id: local_id,
            reason: "missing".to_string(),
            recoverable: true,
        },
        PlaybackError::InternalInvariantViolation {
            detail: "invariant".to_string(),
            recoverable: false,
        },
    ];
    assert_eq!(all_errors.len(), 11);
    for err in &all_errors {
        assert!(!err.to_string().is_empty());
    }

    // 7. Playlist
    let playlist = Playlist {
        id: "pl-1".to_string(),
        name: "Mix".to_string(),
        track_ids: vec![track.id.clone(), track2.id.clone()],
        created_at_epoch_ms: 100,
        updated_at_epoch_ms: 200,
    };
    assert_eq!(validate_playlist(playlist.clone()).unwrap(), playlist);
    assert!(validate_playlist(Playlist {
        id: " ".to_string(),
        ..playlist
    })
    .is_err());

    // 8. SearchResult
    let search = SearchResult {
        tracks: vec![track, track2],
        artists: vec!["Artist".to_string()],
        albums: vec!["Album".to_string()],
    };
    assert_eq!(validate_search_result(search.clone()).unwrap(), search);
}

#[test]
fn playback_state_throttling_and_immediate_status_transitions_ac_cont_03() {
    let mut rt = FfiRuntime::new();
    let (sink, events) = RecordingSink::new();
    rt.add_subscriber(Box::new(sink));
    rt.add_subscriber(Box::new(DisconnectingSink));
    assert_eq!(rt.subscriber_count(), 2);

    let queue = AudioQueue::from_tracks(vec![make_track("t1", 60_000)]);
    rt.load_queue(queue, 0).unwrap();
    // DisconnectingSink is pruned after first emit.
    assert_eq!(rt.subscriber_count(), 1);

    rt.play(0).unwrap();
    events.lock().unwrap().clear();

    // 100 rapid seek updates over 1,000 ms (10 ms apart): max 10 Hz (>= 100 ms interval).
    for step in 1..=100_u64 {
        let now_ms = step * 10;
        let _ = rt.seek(step * 100, now_ms).unwrap();
    }

    let continuous_events = events.lock().unwrap().clone();
    assert_eq!(
        continuous_events.len(),
        (1_000 / STATE_EMIT_MIN_INTERVAL_MS) as usize
    );
    assert!(continuous_events
        .iter()
        .all(|s| s.status == PlaybackStatus::Playing));
    assert_eq!(
        continuous_events.last().map(|s| s.position_ms),
        Some(10_000)
    );

    // Status transition at 1_010 ms (only 10 ms after the 1_000 ms emit) MUST emit immediately.
    rt.pause(1_010).unwrap();
    let after_pause = events.lock().unwrap().clone();
    assert_eq!(after_pause.len(), 11);
    assert_eq!(
        after_pause.last().map(|s| s.status),
        Some(PlaybackStatus::Paused)
    );

    // Resuming at 1_020 ms (10 ms later) MUST also emit immediately.
    rt.play(1_020).unwrap();
    let after_resume = events.lock().unwrap().clone();
    assert_eq!(after_resume.len(), 12);
    assert_eq!(
        after_resume.last().map(|s| s.status),
        Some(PlaybackStatus::Playing)
    );
}

#[test]
fn background_commands_and_c_abi_boundary() {
    let mut rt = FfiRuntime::new();
    let queue = AudioQueue::from_tracks(vec![make_track("a", 30_000), make_track("b", 30_000)]);
    rt.load_queue(queue, 0).unwrap();

    // Verify all 8 BackgroundCommand variants map cleanly and transition state.
    let commands = [
        (0, BackgroundCommand::Play),
        (1, BackgroundCommand::Pause),
        (2, BackgroundCommand::Next),
        (3, BackgroundCommand::Previous),
        (4, BackgroundCommand::BecomingNoisy),
        (5, BackgroundCommand::FocusLost),
        (6, BackgroundCommand::FocusDuck),
        (7, BackgroundCommand::FocusGain),
    ];
    for (raw, expected) in commands {
        assert_eq!(BackgroundCommand::try_from(raw), Ok(expected));
    }
    assert!(BackgroundCommand::try_from(999).is_err());
    assert!(BackgroundCommand::try_from(u32::MAX).is_err());

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::Play, 10).unwrap();
    assert_eq!(rt.current_state().status, PlaybackStatus::Playing);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::FocusDuck, 20).unwrap();
    assert!(rt.current_state().audio_focus_ducked);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::FocusGain, 30).unwrap();
    assert!(!rt.current_state().audio_focus_ducked);
    assert_eq!(rt.current_state().status, PlaybackStatus::Playing);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::Next, 40).unwrap();
    assert_eq!(rt.current_state().queue_index, Some(1));
    assert_eq!(rt.current_state().status, PlaybackStatus::Playing);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::Previous, 50).unwrap();
    assert_eq!(rt.current_state().queue_index, Some(0));
    assert_eq!(rt.current_state().status, PlaybackStatus::Playing);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::Pause, 60).unwrap();
    assert_eq!(rt.current_state().status, PlaybackStatus::Paused);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::Play, 70).unwrap();
    assert_eq!(rt.current_state().status, PlaybackStatus::Playing);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::BecomingNoisy, 80).unwrap();
    assert_eq!(rt.current_state().status, PlaybackStatus::Paused);

    dispatch_command_on_runtime(&mut rt, BackgroundCommand::Play, 90).unwrap();
    dispatch_command_on_runtime(&mut rt, BackgroundCommand::FocusLost, 100).unwrap();
    assert_eq!(rt.current_state().status, PlaybackStatus::Paused);

    // FocusGain after permanent FocusLost must NOT auto-resume.
    dispatch_command_on_runtime(&mut rt, BackgroundCommand::FocusGain, 110).unwrap();
    assert_eq!(rt.current_state().status, PlaybackStatus::Paused);

    // Verify extern "C" entry point handles invalid codes and empty-queue Play without panicking.
    assert_eq!(
        flumusic_dispatch_background_command(999),
        FFI_ERR_INVALID_COMMAND
    );
    assert_eq!(
        flumusic_dispatch_background_command(u32::MAX),
        FFI_ERR_INVALID_COMMAND
    );
    assert_eq!(
        flumusic_dispatch_background_command(BackgroundCommand::Play as u32),
        FFI_ERR_PLAYBACK
    );
    for cmd in [
        BackgroundCommand::Pause,
        BackgroundCommand::Next,
        BackgroundCommand::Previous,
        BackgroundCommand::BecomingNoisy,
        BackgroundCommand::FocusLost,
        BackgroundCommand::FocusDuck,
        BackgroundCommand::FocusGain,
    ] {
        assert_eq!(flumusic_dispatch_background_command(cmd as u32), FFI_OK);
    }
}

#[test]
fn jni_entry_point_delegates_and_rejects_invalid_commands() {
    let null_ptr = std::ptr::null_mut();

    assert_eq!(
        Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand(
            null_ptr, null_ptr, -1,
        ),
        FFI_ERR_INVALID_COMMAND
    );
    assert_eq!(
        Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand(
            null_ptr,
            null_ptr,
            i32::MIN,
        ),
        FFI_ERR_INVALID_COMMAND
    );
    assert_eq!(
        Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand(
            null_ptr, null_ptr, 999,
        ),
        FFI_ERR_INVALID_COMMAND
    );
    assert_eq!(
        Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand(
            null_ptr,
            null_ptr,
            BackgroundCommand::Pause as i32,
        ),
        FFI_OK
    );
    assert_eq!(
        Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand(
            null_ptr,
            null_ptr,
            BackgroundCommand::BecomingNoisy as i32,
        ),
        FFI_OK
    );
}
