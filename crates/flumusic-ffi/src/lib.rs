#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

pub use flumusic_core::domain::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_domain_contract_types() {
        let track = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-1".to_string(),
            },
            title: "Song Title".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: 210_000,
            artwork_url: None,
            explicit: false,
        };

        let mut queue = AudioQueue::from_tracks(vec![track.clone()]);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.current_track(), Some(&track));
        assert!(queue.validate_invariants().is_ok());

        let state = PlaybackState {
            status: PlaybackStatus::Playing,
            current_track: Some(track),
            active_codec: Some(AudioCodec::Opus),
            active_quality: Some(AudioQuality::High),
            repeat_mode: RepeatMode::Off,
            ..PlaybackState::default()
        };
        assert_eq!(state.status, PlaybackStatus::Playing);

        let err = PlaybackError::AudioFocusDenied { recoverable: true };
        assert!(!err.to_string().is_empty());

        let _lyrics_source = LyricsSource::Lrclib;
        let _line = LyricsLine {
            start_ms: 0,
            end_ms: None,
            text: "line".to_string(),
            words: Some(vec![LyricsWord {
                start_ms: 0,
                end_ms: 100,
                text: "line".to_string(),
            }]),
        };
        let _stream = StreamSource {
            track_id: TrackId {
                provider: ProviderId::LocalFile,
                external_id: "file-1".to_string(),
            },
            uri: "file:///tmp/test.flac".to_string(),
            codec: AudioCodec::Flac,
            quality: AudioQuality::Lossless,
            bitrate_kbps: 1411,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: None,
            is_local: true,
        };
        let _playlist = Playlist {
            id: "pl-1".to_string(),
            name: "Mix".to_string(),
            track_ids: Vec::new(),
            created_at_epoch_ms: 0,
            updated_at_epoch_ms: 0,
        };
        let _search = SearchResult {
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
        };
        queue.clear();
        assert!(queue.is_empty());
    }
}
