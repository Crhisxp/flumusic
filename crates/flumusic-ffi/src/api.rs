use flumusic_core::domain::{
    AlbumDetail, ArtistDetail, AudioQueue, GenreBrowseResult, HomeFeed, LyricsLine, LyricsPayload,
    LyricsSource, MusicGenreCategory, MusicSearchFilter, MusicSearchResult, PlaybackError,
    PlaybackMediaMode, PlaybackState, Playlist, PlaylistImportReport, ProviderId, RepeatMode,
    ResolvedStreamSource, SearchResult, StreamSource, Track, TrackCounterpart, TrackId,
    YouTubeAuthStatus,
};
use flumusic_core::logging;
use flumusic_core::providers::{
    upgrade_autoplay_candidates_to_atv, AlbumArtworkResolver, ArtistDetailResolver,
    MusicSearchResolver, PublicPlaylistImporter,
};

use crate::frb_generated::StreamSink;
use crate::runtime::{
    wall_clock_epoch_ms, with_runtime_result, FfiRuntime, FrbStateSink, RuntimeHandle,
};

fn observe_api<T>(op: &str, res: Result<T, PlaybackError>) -> Result<T, PlaybackError> {
    crate::logger::ensure_initialized();
    if let Err(ref err) = res {
        logging::error(&format!(
            "api::{op} PlaybackError variant={} detail={}",
            logging::playback_error_variant(err),
            logging::redact_sensitive_text(&err.to_string()),
        ));
    }
    res
}

/// Initializes the global runtime with an on-disk SQLite database and default providers.
pub fn init_runtime(db_path: String) -> Result<(), PlaybackError> {
    observe_api(
        "init_runtime",
        with_runtime_result(|rt| rt.init_runtime(&db_path)),
    )
}

/// Searches for tracks using the configured audio source provider.
///
/// Releases the global runtime mutex before performing network I/O and enforces
/// [`crate::runtime::MAX_CONCURRENT_SEARCHES`].
pub fn search(query: String) -> Result<SearchResult, PlaybackError> {
    crate::logger::ensure_initialized();
    let (provider, limiter) =
        observe_api("search", with_runtime_result(FfiRuntime::search_handle))?;
    let _permit = limiter.acquire();
    observe_api("search", provider.search(&query))
}

/// Fetches synchronized lyrics (cache-first with provider fallback).
///
/// Releases the global runtime mutex before performing network I/O and enforces
/// [`crate::runtime::MAX_CONCURRENT_LYRICS`].
pub fn get_lyrics(track: Track) -> Result<(Vec<LyricsLine>, LyricsSource), PlaybackError> {
    crate::logger::ensure_initialized();
    let (provider, limiter) =
        observe_api("get_lyrics", with_runtime_result(FfiRuntime::lyrics_handle))?;
    let _permit = limiter.acquire();
    observe_api("get_lyrics", provider.fetch_lyrics(&track))
}

/// Fetches a 3-tier [`LyricsPayload`] (`Enhanced` / `Synced` / `Plain` / `None`)
/// using canonical cache keys and provider fallback without holding the runtime mutex.
pub fn fetch_lyrics(
    track_id: String,
    title: String,
    artist: String,
    duration_secs: u64,
) -> Result<LyricsPayload, PlaybackError> {
    crate::logger::ensure_initialized();
    let (provider, limiter) = observe_api(
        "fetch_lyrics",
        with_runtime_result(FfiRuntime::lyrics_handle),
    )?;
    let _permit = limiter.acquire();
    let track = Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: track_id,
        },
        title,
        artist,
        album: None,
        duration_ms: duration_secs.saturating_mul(1_000),
        artwork_url: None,
        explicit: false,
    };
    observe_api("fetch_lyrics", provider.fetch_lyrics_payload(&track))
}

/// Returns the persisted user lyrics synchronization offset in milliseconds (`-1500..=1500`).
pub fn get_lyrics_offset_ms() -> Result<i32, PlaybackError> {
    observe_api(
        "get_lyrics_offset_ms",
        with_runtime_result(FfiRuntime::get_lyrics_offset_ms),
    )
}

/// Clamps (`-1500..=1500`) and persists the user lyrics synchronization offset in milliseconds.
pub fn set_lyrics_offset_ms(offset_ms: i32) -> Result<i32, PlaybackError> {
    observe_api(
        "set_lyrics_offset_ms",
        with_runtime_result(|rt| rt.set_lyrics_offset_ms(offset_ms)),
    )
}

/// Resolves real square album/single artwork for `track` without holding the runtime mutex across network I/O.
pub fn resolve_track_artwork(track: Track) -> Result<Option<String>, PlaybackError> {
    crate::logger::ensure_initialized();
    let (http, store) = observe_api(
        "resolve_track_artwork",
        with_runtime_result(FfiRuntime::artwork_handles),
    )?;
    let resolver = AlbumArtworkResolver::new(http, store);
    Ok(resolver.resolve_artwork(&track))
}

/// Imports a public YouTube, YouTube Music, or Spotify playlist URL into local SQLite storage
/// without holding the runtime mutex across network I/O.
pub fn import_playlist_from_url(url: String) -> Result<PlaylistImportReport, PlaybackError> {
    crate::logger::ensure_initialized();
    let (http, audio_source, store) = observe_api(
        "import_playlist_from_url",
        with_runtime_result(FfiRuntime::playlist_import_handles),
    )?;
    let importer = PublicPlaylistImporter::new(http, audio_source, store);
    observe_api(
        "import_playlist_from_url",
        importer.import_url(&url, wall_clock_epoch_ms()),
    )
}

/// Fetches artist profile metadata, top tracks, albums/singles, and videos via InnerTube `browse`
/// with fallback to search, without holding the runtime mutex across network I/O.
pub fn fetch_artist_detail(
    artist_name: String,
    browse_id: Option<String>,
) -> Result<ArtistDetail, PlaybackError> {
    crate::logger::ensure_initialized();
    let (http, audio_source) = observe_api(
        "fetch_artist_detail",
        with_runtime_result(FfiRuntime::artist_handles),
    )?;
    let resolver = ArtistDetailResolver::new(http, audio_source);
    observe_api(
        "fetch_artist_detail",
        resolver.fetch_artist_detail(&artist_name, browse_id.as_deref()),
    )
}

/// Searches YouTube Music (`WEB_REMIX`) with filters (`All`, `Songs`, `Artists`, `Albums`, `Videos`)
/// without holding the runtime mutex across network I/O.
pub fn search_music(
    query: String,
    filter: MusicSearchFilter,
) -> Result<MusicSearchResult, PlaybackError> {
    crate::logger::ensure_initialized();
    let (http, audio_source, limiter) = observe_api(
        "search_music",
        with_runtime_result(FfiRuntime::music_search_handles),
    )?;
    let _permit = limiter.acquire();
    let resolver = MusicSearchResolver::new(http, audio_source);
    observe_api("search_music", resolver.search_music(&query, filter))
}

/// Fetches album or playlist metadata and ordered track list via InnerTube `WEB_REMIX` `/browse`
/// using the runtime's in-memory TTL cache (and active YouTube Music cookies if signed in)
/// without holding the runtime mutex across network I/O.
pub fn fetch_album_detail(browse_id: String) -> Result<AlbumDetail, PlaybackError> {
    crate::logger::ensure_initialized();
    let (resolver, auth) = observe_api(
        "fetch_album_detail",
        with_runtime_result(|rt| Ok(rt.album_auth_handles())),
    )?;
    observe_api(
        "fetch_album_detail",
        resolver.fetch_album_detail_with_auth(&browse_id, auth.as_ref()),
    )
}

/// Fetches aggregated YouTube Music Home recommendations (`Basado en lo que escuchas`,
/// `Top del país`, `Álbumes y Playlists recomendadas`, and optional signed-in `user_playlists`)
/// without holding the runtime mutex across network I/O.
pub fn fetch_home_feed(
    country_code: Option<String>,
    force_refresh: bool,
) -> Result<HomeFeed, PlaybackError> {
    crate::logger::ensure_initialized();
    let (resolver, seed_track, auth) = observe_api(
        "fetch_home_feed",
        with_runtime_result(FfiRuntime::home_feed_handles),
    )?;
    Ok(resolver.fetch_home_feed(
        country_code.as_deref(),
        seed_track.as_ref(),
        auth.as_ref(),
        force_refresh,
    ))
}

/// Validates and stores optional YouTube Music session cookies for personalized Home feeds
/// and user playlists without logging or returning secret cookie values.
pub fn set_youtube_auth_cookies(raw_cookies: String) -> Result<YouTubeAuthStatus, PlaybackError> {
    observe_api(
        "set_youtube_auth_cookies",
        with_runtime_result(|rt| rt.set_youtube_auth_cookies(&raw_cookies)),
    )
}

/// Clears stored YouTube Music session cookies and immediately returns to anonymous mode.
pub fn clear_youtube_auth_cookies() -> Result<YouTubeAuthStatus, PlaybackError> {
    observe_api(
        "clear_youtube_auth_cookies",
        with_runtime_result(FfiRuntime::clear_youtube_auth_cookies),
    )
}

/// Returns the current safe, non-secret YouTube Music authentication status.
pub fn get_youtube_auth_status() -> Result<YouTubeAuthStatus, PlaybackError> {
    observe_api(
        "get_youtube_auth_status",
        with_runtime_result(|rt| Ok(rt.get_youtube_auth_status())),
    )
}

/// Lists YouTube Music Moods & Genres hub categories using the runtime's 30-minute TTL cache
/// without holding the runtime mutex across network I/O.
pub fn list_music_genres() -> Result<Vec<MusicGenreCategory>, PlaybackError> {
    crate::logger::ensure_initialized();
    let resolver = observe_api(
        "list_music_genres",
        with_runtime_result(FfiRuntime::ensure_genres_resolver),
    )?;
    observe_api("list_music_genres", resolver.list_genres())
}

/// Browses a YouTube Music Moods & Genres category (falling back to `"{genre_label} hits playlist"`
/// search when unmapped or unavailable) without holding the runtime mutex across network I/O.
pub fn browse_music_genre(
    genre_label: String,
    params: Option<String>,
) -> Result<GenreBrowseResult, PlaybackError> {
    crate::logger::ensure_initialized();
    let resolver = observe_api(
        "browse_music_genre",
        with_runtime_result(FfiRuntime::ensure_genres_resolver),
    )?;
    observe_api(
        "browse_music_genre",
        resolver.browse_genre(&genre_label, params.as_deref()),
    )
}

/// Resolves a verified `Song` or `Video` counterpart for `track` without holding
/// the runtime mutex across network I/O.
pub fn resolve_track_counterpart(
    track: Track,
    target_mode: PlaybackMediaMode,
) -> Result<Option<TrackCounterpart>, PlaybackError> {
    crate::logger::ensure_initialized();
    let (http, audio_source) = observe_api(
        "resolve_track_counterpart",
        with_runtime_result(FfiRuntime::artist_handles),
    )?;
    let resolver = MusicSearchResolver::new(http, audio_source);
    observe_api(
        "resolve_track_counterpart",
        resolver.resolve_track_counterpart(&track, target_mode),
    )
}

/// Adds or updates a track in the user's favorites.
pub fn add_favorite(track: Track) -> Result<(), PlaybackError> {
    let now_epoch_ms = wall_clock_epoch_ms();
    with_runtime_result(|rt| rt.add_favorite(&track, now_epoch_ms))
}

/// Removes a track from the user's favorites; returns `true` if it was present.
pub fn remove_favorite(track_id: TrackId) -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| rt.remove_favorite(&track_id))
}

/// Lists all favorited tracks ordered by recency.
pub fn list_favorites() -> Result<Vec<Track>, PlaybackError> {
    with_runtime_result(FfiRuntime::list_favorites)
}

/// Returns `true` if `track_id` is currently favorited.
pub fn is_favorite(track_id: TrackId) -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| rt.is_favorite(&track_id))
}

/// Creates a new local playlist.
pub fn create_playlist(name: String) -> Result<Playlist, PlaybackError> {
    let now_epoch_ms = wall_clock_epoch_ms();
    with_runtime_result(|rt| rt.create_playlist(&name, now_epoch_ms))
}

/// Renames an existing local playlist.
pub fn rename_playlist(playlist_id: String, name: String) -> Result<Playlist, PlaybackError> {
    let now_epoch_ms = wall_clock_epoch_ms();
    with_runtime_result(|rt| rt.rename_playlist(&playlist_id, &name, now_epoch_ms))
}

/// Deletes a local playlist by identifier; returns `true` if it existed.
pub fn delete_playlist(playlist_id: String) -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| rt.delete_playlist(&playlist_id))
}

/// Appends a track to a local playlist.
pub fn add_track_to_playlist(playlist_id: String, track: Track) -> Result<Playlist, PlaybackError> {
    let now_epoch_ms = wall_clock_epoch_ms();
    with_runtime_result(|rt| rt.add_track_to_playlist(&playlist_id, &track, now_epoch_ms))
}

/// Removes a track from a local playlist.
pub fn remove_track_from_playlist(
    playlist_id: String,
    track_id: TrackId,
) -> Result<Playlist, PlaybackError> {
    let now_epoch_ms = wall_clock_epoch_ms();
    with_runtime_result(|rt| rt.remove_track_from_playlist(&playlist_id, &track_id, now_epoch_ms))
}

/// Reorders all tracks in a local playlist to match `ordered_track_ids`.
pub fn reorder_playlist_tracks(
    playlist_id: String,
    ordered_track_ids: Vec<TrackId>,
) -> Result<Playlist, PlaybackError> {
    let now_epoch_ms = wall_clock_epoch_ms();
    with_runtime_result(|rt| {
        rt.reorder_playlist_tracks(&playlist_id, &ordered_track_ids, now_epoch_ms)
    })
}

/// Lists all local playlists.
pub fn list_playlists() -> Result<Vec<Playlist>, PlaybackError> {
    with_runtime_result(FfiRuntime::list_playlists)
}

/// Records a playback history entry for `track`.
pub fn record_play(track: Track, played_at_epoch_ms: u64) -> Result<(), PlaybackError> {
    with_runtime_result(|rt| rt.record_play(&track, played_at_epoch_ms))
}

/// Lists up to `limit` most recently played tracks.
pub fn list_recent_history(limit: u32) -> Result<Vec<Track>, PlaybackError> {
    with_runtime_result(|rt| rt.list_recent_history(limit))
}

/// Deletes cached lyrics entries older than the 30-day TTL relative to `now_epoch_ms`.
pub fn clear_expired_lyrics_cache(now_epoch_ms: u64) -> Result<u64, PlaybackError> {
    with_runtime_result(|rt| rt.clear_expired_lyrics_cache(now_epoch_ms))
}

/// Enables or disables autoplay radio suggestions for the current runtime session.
pub fn set_autoplay_enabled(enabled: bool) -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| Ok(rt.set_autoplay_enabled(enabled)))
}

/// Returns whether autoplay radio suggestions are currently enabled.
pub fn is_autoplay_enabled() -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| Ok(rt.is_autoplay_enabled()))
}

/// Fetches filtered autoplay radio suggestions anchored to the active session without holding the mutex across network I/O.
pub fn fetch_autoplay_suggestions(
    seed_track: Track,
    limit: u32,
) -> Result<Vec<Track>, PlaybackError> {
    crate::logger::ensure_initialized();
    let target_limit = limit as usize;
    if target_limit == 0 {
        return Ok(Vec::new());
    }

    let (provider, anchor_ids, existing_queue, session_snapshot) = observe_api(
        "fetch_autoplay_suggestions",
        with_runtime_result(|rt| rt.radio_anchor_context(&seed_track)),
    )?;

    let mut accepted = Vec::new();
    let mut combined_existing = existing_queue;
    let mut last_error: Option<PlaybackError> = None;
    let mut had_success = false;

    for anchor_id in anchor_ids {
        if accepted.len() >= target_limit {
            break;
        }
        match provider.fetch_radio_candidates(&anchor_id) {
            Ok(candidates) => {
                had_success = true;
                let remaining = target_limit.saturating_sub(accepted.len());
                let filtered = session_snapshot.filter_radio_candidates(
                    candidates,
                    &combined_existing,
                    remaining,
                );
                let batch =
                    upgrade_autoplay_candidates_to_atv(filtered, &combined_existing, |track| {
                        provider.resolve_autoplay_atv_counterpart(track)
                    });
                combined_existing.extend(batch.iter().cloned());
                accepted.extend(batch);
            }
            Err(err @ PlaybackError::RateLimited { .. }) => {
                return observe_api("fetch_autoplay_suggestions", Err(err));
            }
            Err(err) => {
                last_error = Some(err);
            }
        }
    }

    if !had_success {
        if let Some(err) = last_error {
            return observe_api("fetch_autoplay_suggestions", Err(err));
        }
    }

    observe_api(
        "fetch_autoplay_suggestions",
        with_runtime_result(|rt| {
            rt.commit_autoplay_suggestions(&accepted);
            Ok(())
        }),
    )?;

    Ok(accepted)
}

/// Records an early skip for an autoplay suggestion and returns `true` if penalized.
pub fn record_autoplay_skip(track: Track, position_ms: u64) -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| Ok(rt.record_autoplay_skip(&track, position_ms)))
}

/// Records listening progress for `track` and returns `true` if anchored (`>= 60%`).
pub fn record_track_listen_progress(track: Track, listened_ms: u64) -> Result<bool, PlaybackError> {
    with_runtime_result(|rt| Ok(rt.record_track_listen_progress(&track, listened_ms)))
}

/// Replaces the queue with a single `track` and starts playback via the producer worker.
pub fn play_track(track: Track) -> Result<PlaybackState, PlaybackError> {
    observe_api("play_track", RuntimeHandle::global().play_track(track))
}

/// Resolves a playable media stream and clean HTTP headers for platform-native players
/// (e.g. Android Media3/ExoPlayer) without starting the local Symphonia/AAudio playback worker.
///
/// Releases the global runtime mutex before performing any network I/O.
pub fn resolve_stream_source(
    track_id: TrackId,
    mode: PlaybackMediaMode,
    exclude_clients: Vec<String>,
) -> Result<ResolvedStreamSource, PlaybackError> {
    crate::logger::ensure_initialized();
    let (provider, duration_ms) = observe_api(
        "resolve_stream_source",
        with_runtime_result(|rt| rt.resolve_stream_handles(&track_id)),
    )?;
    logging::info(&format!(
        "resolve_stream_source mode={mode:?} excluded_count={}",
        exclude_clients.len()
    ));
    let excluded_refs: Vec<&str> = exclude_clients
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|client| !client.is_empty())
        .collect();
    let source = if excluded_refs.is_empty() {
        provider.resolve_stream(&track_id)
    } else {
        provider.resolve_stream_excluding(&track_id, &excluded_refs)
    };
    observe_api(
        "resolve_stream_source",
        source.map(|resolved| ResolvedStreamSource::from_stream_source(resolved, duration_ms)),
    )
}

/// Replaces the queue with `tracks` starting at `start_index` and starts playback.
pub fn play_tracks(tracks: Vec<Track>, start_index: u32) -> Result<PlaybackState, PlaybackError> {
    observe_api(
        "play_tracks",
        RuntimeHandle::global().play_tracks(tracks, start_index),
    )
}

/// Stops any local producer worker and replaces the queue with `tracks` starting at `start_index`
/// (resetting the radio session seed) without starting the local Symphonia/AAudio worker.
pub fn select_queue_tracks(
    tracks: Vec<Track>,
    start_index: u32,
) -> Result<AudioQueue, PlaybackError> {
    observe_api(
        "select_queue_tracks",
        RuntimeHandle::global().select_queue_tracks(tracks, start_index),
    )
}

/// Appends `track` to the end of the queue.
pub fn add_to_queue(track: Track) -> Result<AudioQueue, PlaybackError> {
    observe_api("add_to_queue", RuntimeHandle::global().add_to_queue(track))
}

/// Inserts `track` immediately after the current track in the queue.
pub fn insert_next(track: Track) -> Result<AudioQueue, PlaybackError> {
    observe_api("insert_next", RuntimeHandle::global().insert_next(track))
}

/// Removes the track at `index` from the queue.
pub fn remove_from_queue(index: u32) -> Result<AudioQueue, PlaybackError> {
    observe_api(
        "remove_from_queue",
        RuntimeHandle::global().remove_from_queue(index),
    )
}

/// Moves a track from `from_index` to `to_index` in the queue.
pub fn reorder_queue(from_index: u32, to_index: u32) -> Result<AudioQueue, PlaybackError> {
    observe_api(
        "reorder_queue",
        RuntimeHandle::global().reorder_queue(from_index, to_index),
    )
}

/// Updates the reported output pipeline latency in milliseconds.
pub fn update_output_latency_ms(latency_ms: u32) -> Result<PlaybackState, PlaybackError> {
    observe_api(
        "update_output_latency_ms",
        RuntimeHandle::global().update_output_latency_ms(latency_ms),
    )
}

/// Starts or resumes playback of the current queue track.
pub fn play() -> Result<PlaybackState, PlaybackError> {
    observe_api("play", RuntimeHandle::global().play())
}

/// Pauses playback.
pub fn pause() -> Result<PlaybackState, PlaybackError> {
    observe_api("pause", RuntimeHandle::global().pause())
}

/// Advances playback to the next track in the queue.
pub fn next() -> Result<PlaybackState, PlaybackError> {
    observe_api("next", RuntimeHandle::global().next())
}

/// Moves playback to the previous track in the queue.
pub fn previous() -> Result<PlaybackState, PlaybackError> {
    observe_api("previous", RuntimeHandle::global().previous())
}

/// Seeks playback to `position_ms` (clamped to current track duration).
pub fn seek(position_ms: u64) -> Result<PlaybackState, PlaybackError> {
    observe_api("seek", RuntimeHandle::global().seek(position_ms))
}

/// Updates the active [`RepeatMode`].
pub fn set_repeat_mode(mode: RepeatMode) -> Result<PlaybackState, PlaybackError> {
    observe_api(
        "set_repeat_mode",
        with_runtime_result(|rt| {
            let now_ms = rt.now_ms();
            rt.set_repeat_mode(mode, now_ms)
        }),
    )
}

/// Enables or disables shuffle playback.
pub fn set_shuffle(enabled: bool) -> Result<PlaybackState, PlaybackError> {
    observe_api(
        "set_shuffle",
        with_runtime_result(|rt| {
            let now_ms = rt.now_ms();
            let seed = now_ms.wrapping_add(u64::try_from(rt.current_queue().len()).unwrap_or(0));
            rt.set_shuffle(enabled, seed, now_ms)
        }),
    )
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
