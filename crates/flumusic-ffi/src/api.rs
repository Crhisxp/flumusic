use flumusic_core::domain::{
    AudioQueue, LyricsLine, LyricsSource, PlaybackError, PlaybackState, Playlist, RepeatMode,
    SearchResult, StreamSource, Track,
};

use crate::frb_generated::StreamSink;
use crate::runtime::{with_runtime_result, FrbStateSink};

/// Starts or resumes playback of the current queue track.
pub fn play() -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.play(now_ms)
    })
}

/// Pauses playback.
pub fn pause() -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.pause(now_ms)
    })
}

/// Advances playback to the next track in the queue.
pub fn next() -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.next(now_ms)
    })
}

/// Moves playback to the previous track in the queue.
pub fn previous() -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.previous(now_ms)
    })
}

/// Seeks playback to `position_ms` (clamped to current track duration).
pub fn seek(position_ms: u64) -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.seek(position_ms, now_ms)
    })
}

/// Updates the active [`RepeatMode`].
pub fn set_repeat_mode(mode: RepeatMode) -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.set_repeat_mode(mode, now_ms)
    })
}

/// Enables or disables shuffle playback.
pub fn set_shuffle(enabled: bool) -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        let seed = now_ms.wrapping_add(u64::try_from(rt.current_queue().len()).unwrap_or(0));
        rt.set_shuffle(enabled, seed, now_ms)
    })
}

/// Returns the current [`PlaybackState`] snapshot.
pub fn current_playback_state() -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| Ok(rt.current_state()))
}

/// Returns the current [`AudioQueue`] snapshot.
pub fn current_queue() -> Result<AudioQueue, PlaybackError> {
    with_runtime_result(|rt| Ok(rt.current_queue()))
}

/// Validates and loads a new [`AudioQueue`] into the playback engine.
pub fn load_queue(queue: AudioQueue) -> Result<PlaybackState, PlaybackError> {
    with_runtime_result(|rt| {
        let now_ms = rt.now_ms();
        rt.load_queue(queue, now_ms)
    })
}

/// Subscribes to throttled (`<= 10 Hz`) [`PlaybackState`] updates plus immediate status transitions.
pub fn subscribe_playback_state(sink: StreamSink<PlaybackState>) -> Result<(), PlaybackError> {
    with_runtime_result(|rt| {
        rt.add_subscriber(Box::new(FrbStateSink::new(sink)));
        Ok(())
    })
}

/// Validates and returns a canonical [`Track`] across the FFI boundary.
pub fn validate_track(track: Track) -> Result<Track, PlaybackError> {
    if track.id.external_id.trim().is_empty() {
        return Err(PlaybackError::InternalInvariantViolation {
            detail: "track external_id must not be empty".to_string(),
            recoverable: true,
        });
    }
    Ok(track)
}

/// Validates and returns a canonical [`StreamSource`] across the FFI boundary.
pub fn validate_stream_source(source: StreamSource) -> Result<StreamSource, PlaybackError> {
    if source.uri.trim().is_empty() {
        return Err(PlaybackError::InternalInvariantViolation {
            detail: "stream source uri must not be empty".to_string(),
            recoverable: true,
        });
    }
    if source.sample_rate_hz == 0 || source.channels == 0 {
        return Err(PlaybackError::InternalInvariantViolation {
            detail: format!(
                "invalid stream format: sample_rate_hz={}, channels={}",
                source.sample_rate_hz, source.channels
            ),
            recoverable: true,
        });
    }
    Ok(source)
}

/// Validates and returns a canonical [`LyricsLine`] and its [`LyricsSource`] across the FFI boundary.
pub fn validate_lyrics_line(
    line: LyricsLine,
    _source: LyricsSource,
) -> Result<LyricsLine, PlaybackError> {
    if let Some(end_ms) = line.end_ms {
        if end_ms < line.start_ms {
            return Err(PlaybackError::InternalInvariantViolation {
                detail: format!(
                    "lyrics line end_ms ({end_ms}) precedes start_ms ({})",
                    line.start_ms
                ),
                recoverable: true,
            });
        }
    }
    if let Some(ref words) = line.words {
        for word in words {
            if word.end_ms < word.start_ms {
                return Err(PlaybackError::InternalInvariantViolation {
                    detail: format!(
                        "lyrics word end_ms ({}) precedes start_ms ({})",
                        word.end_ms, word.start_ms
                    ),
                    recoverable: true,
                });
            }
        }
    }
    Ok(line)
}

/// Validates and returns a canonical [`Playlist`] across the FFI boundary.
pub fn validate_playlist(playlist: Playlist) -> Result<Playlist, PlaybackError> {
    if playlist.id.trim().is_empty() {
        return Err(PlaybackError::InternalInvariantViolation {
            detail: "playlist id must not be empty".to_string(),
            recoverable: true,
        });
    }
    Ok(playlist)
}

/// Validates and returns a canonical [`SearchResult`] across the FFI boundary.
pub fn validate_search_result(result: SearchResult) -> Result<SearchResult, PlaybackError> {
    Ok(result)
}
