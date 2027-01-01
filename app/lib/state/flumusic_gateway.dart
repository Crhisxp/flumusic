import '../src/rust/api.dart' as rust_api;
import '../src/rust/third_party/flumusic_core/audio/dsp.dart';
import '../src/rust/third_party/flumusic_core/domain/types.dart';

/// Gateway abstraction over the Rust FFI domain and playback runtime.
///
/// All domain, queue, persistence, lyrics, and playback operations in Dart
/// delegate through this interface so UI state can be tested with fakes.
abstract class FlumusicGateway {
  Future<void> initRuntime({required String dbPath});

  Future<SearchResult> search({required String query});

  Future<(List<LyricsLine>, LyricsSource)> getLyrics({required Track track});

  Future<LyricsPayload> fetchLyrics({
    required String trackId,
    required String title,
    required String artist,
    required BigInt durationSecs,
    String? album,
  });

  Future<int> getLyricsOffsetMs();

  Future<int> setLyricsOffsetMs({required int offsetMs});

  Future<String?> resolveTrackArtwork({required Track track});

  Future<PlaylistImportReport> importPlaylistFromUrl({required String url});

  Future<ArtistDetail> fetchArtistDetail({
    required String artistName,
    String? browseId,
  });

  Future<MusicSearchResult> searchMusic({
    required String query,
    required MusicSearchFilter filter,
  });

  Future<AlbumDetail> fetchAlbumDetail({required String browseId});

  Future<HomeFeed> fetchHomeFeed({
    String? countryCode,
    bool forceRefresh = false,
  });

  Future<YouTubeAuthStatus> setYouTubeAuthCookies({
    required String rawCookies,
  });

  Future<YouTubeAuthStatus> clearYouTubeAuthCookies();

  Future<YouTubeAuthStatus> getYouTubeAuthStatus();

  Future<List<MusicGenreCategory>> listMusicGenres();

  Future<GenreBrowseResult> browseMusicGenre({
    required String genreLabel,
    String? params,
  });

  Future<TrackCounterpart?> resolveTrackCounterpart({
    required Track track,
    required PlaybackMediaMode targetMode,
  });

  Future<void> addFavorite({required Track track});

  Future<bool> removeFavorite({required TrackId trackId});

  Future<List<Track>> listFavorites();

  Future<bool> isFavorite({required TrackId trackId});

  Future<Playlist> createPlaylist({required String name});

  Future<Playlist> renamePlaylist({
    required String playlistId,
    required String name,
  });

  Future<bool> deletePlaylist({required String playlistId});

  Future<Playlist> addTrackToPlaylist({
    required String playlistId,
    required Track track,
  });

  Future<Playlist> removeTrackFromPlaylist({
    required String playlistId,
    required TrackId trackId,
  });

  Future<Playlist> reorderPlaylistTracks({
    required String playlistId,
    required List<TrackId> orderedTrackIds,
  });

  Future<List<Playlist>> listPlaylists();

  Future<void> recordPlay({
    required Track track,
    required BigInt playedAtEpochMs,
  });

  Future<List<Track>> listRecentHistory({required int limit});

  Future<BigInt> clearExpiredLyricsCache({required BigInt nowEpochMs});

  Future<bool> setAutoplayEnabled({required bool enabled});

  Future<bool> isAutoplayEnabled();

  Future<List<Track>> fetchAutoplaySuggestions({
    required Track seedTrack,
    required int limit,
  });

  Future<bool> recordAutoplaySkip({
    required Track track,
    required BigInt positionMs,
  });

  Future<bool> recordTrackListenProgress({
    required Track track,
    required BigInt listenedMs,
  });

  Future<PlaybackState> playTrack({required Track track});

  Future<ResolvedStreamSource> resolveStreamSource({
    required TrackId trackId,
    required PlaybackMediaMode mode,
    List<String> excludeClients = const <String>[],
  });

  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  });

  Future<AudioQueue> selectQueueTracks({
    required List<Track> tracks,
    required int startIndex,
  });

  Future<AudioQueue> addToQueue({required Track track});

  Future<AudioQueue> insertNext({required Track track});

  Future<AudioQueue> removeFromQueue({required int index});

  Future<AudioQueue> reorderQueue({
    required int fromIndex,
    required int toIndex,
  });

  Future<PlaybackState> updateOutputLatencyMs({required int latencyMs});

  Future<PlaybackState> play();

  Future<PlaybackState> pause();

  Future<PlaybackState> next();

  Future<PlaybackState> previous();

  Future<PlaybackState> seek({required BigInt positionMs});

  Future<PlaybackState> setRepeatMode({required RepeatMode mode});

  Future<PlaybackState> setShuffle({required bool enabled});

  Future<PlaybackState> currentPlaybackState();

  Future<AudioQueue> currentQueue();

  Future<PlaybackState> loadQueue({required AudioQueue queue});

  Stream<PlaybackState> subscribePlaybackState();
}

/// Production [FlumusicGateway] backed by `flutter_rust_bridge` bindings.
class RustFlumusicGateway implements FlumusicGateway {
  const RustFlumusicGateway();

  @override
  Future<void> initRuntime({required String dbPath}) =>
      rust_api.initRuntime(dbPath: dbPath);

  Future<void> setContentLocale({
    required String languageCode,
    required String countryCode,
  }) =>
      rust_api.setContentLocale(
        languageCode: languageCode,
        countryCode: countryCode,
      );

  Future<bool> prefetchStreamSource({required TrackId trackId}) =>
      rust_api.prefetchStreamSource(trackId: trackId);

  Future<BigInt> cancelPendingStreamResolutions() =>
      rust_api.cancelPendingStreamResolutions();

  Future<AppPreferences> getAppPreferences() => rust_api.getAppPreferences();

  Future<AppPreferences> setAppPreferences({required AppPreferences prefs}) =>
      rust_api.setAppPreferences(prefs: prefs);

  Future<void> saveQueueSnapshot({required BigInt positionMs}) =>
      rust_api.saveQueueSnapshot(positionMs: positionMs);

  Future<void> updateQueuePositionMs({required BigInt positionMs}) =>
      rust_api.updateQueuePositionMs(positionMs: positionMs);

  Future<QueueSnapshot?> restoreQueueSnapshot() =>
      rust_api.restoreQueueSnapshot();

  Future<StorageStats> getStorageStats() => rust_api.getStorageStats();

  Future<BigInt> clearCache({required CacheClearScope scope}) =>
      rust_api.clearCache(scope: scope);

  Future<String> exportRedactedDiagnostics() =>
      rust_api.exportRedactedDiagnostics();

  Future<DownloadedTrackInfo> downloadTrackOffline({
    required Track track,
    bool isAutoDownload = false,
  }) =>
      rust_api.downloadTrackOffline(
        track: track,
        isAutoDownload: isAutoDownload,
      );

  Future<bool> cancelTrackDownload({required TrackId trackId}) =>
      rust_api.cancelTrackDownload(trackId: trackId);

  Future<bool> deleteDownloadedTrack({required TrackId trackId}) =>
      rust_api.deleteDownloadedTrack(trackId: trackId);

  Future<List<DownloadedTrackInfo>> listDownloadedTracks() =>
      rust_api.listDownloadedTracks();

  Future<SmartDownloadPlan> planSmartDownloads() =>
      rust_api.planSmartDownloads();

  Future<BigInt> applySmartDownloadEviction() =>
      rust_api.applySmartDownloadEviction();

  Future<EqProfile> getEqState() => rust_api.getEqState();

  Future<EqProfile> setEqProfile({required EqProfile profile}) =>
      rust_api.setEqProfile(profile: profile);

  Future<EqProfile> setEqEnabled({required bool enabled}) =>
      rust_api.setEqEnabled(enabled: enabled);

  Future<List<EqProfile>> listEqProfiles() => rust_api.listEqProfiles();

  Future<EqProfile> saveEqProfile({required EqProfile profile}) =>
      rust_api.saveEqProfile(profile: profile);

  Future<bool> deleteEqProfile({required String profileId}) =>
      rust_api.deleteEqProfile(profileId: profileId);

  Future<EqProfile> importAutoeqProfile({
    required String name,
    required String rawText,
  }) =>
      rust_api.importAutoeqProfile(name: name, rawText: rawText);

  List<double> evaluateEqCurve({
    required EqProfile profile,
    required List<double> freqsHz,
  }) =>
      rust_api
          .evaluateEqCurve(profile: profile, freqsHz: freqsHz)
          .map((double v) => v)
          .toList(growable: false);

  @override
  Future<SearchResult> search({required String query}) =>
      rust_api.search(query: query);

  @override
  Future<(List<LyricsLine>, LyricsSource)> getLyrics({required Track track}) =>
      rust_api.getLyrics(track: track);

  @override
  Future<LyricsPayload> fetchLyrics({
    required String trackId,
    required String title,
    required String artist,
    required BigInt durationSecs,
    String? album,
  }) =>
      rust_api.fetchLyrics(
        trackId: trackId,
        title: title,
        artist: artist,
        durationSecs: durationSecs,
        album: album,
      );

  @override
  Future<int> getLyricsOffsetMs() => rust_api.getLyricsOffsetMs();

  @override
  Future<int> setLyricsOffsetMs({required int offsetMs}) =>
      rust_api.setLyricsOffsetMs(offsetMs: offsetMs);

  @override
  Future<String?> resolveTrackArtwork({required Track track}) =>
      rust_api.resolveTrackArtwork(track: track);

  @override
  Future<PlaylistImportReport> importPlaylistFromUrl({required String url}) =>
      rust_api.importPlaylistFromUrl(url: url);

  @override
  Future<ArtistDetail> fetchArtistDetail({
    required String artistName,
    String? browseId,
  }) =>
      rust_api.fetchArtistDetail(artistName: artistName, browseId: browseId);

  @override
  Future<MusicSearchResult> searchMusic({
    required String query,
    required MusicSearchFilter filter,
  }) =>
      rust_api.searchMusic(query: query, filter: filter);

  @override
  Future<AlbumDetail> fetchAlbumDetail({required String browseId}) =>
      rust_api.fetchAlbumDetail(browseId: browseId);

  @override
  Future<HomeFeed> fetchHomeFeed({
    String? countryCode,
    bool forceRefresh = false,
  }) =>
      rust_api.fetchHomeFeed(
        countryCode: countryCode,
        forceRefresh: forceRefresh,
      );

  @override
  Future<YouTubeAuthStatus> setYouTubeAuthCookies({
    required String rawCookies,
  }) =>
      rust_api.setYoutubeAuthCookies(rawCookies: rawCookies);

  @override
  Future<YouTubeAuthStatus> clearYouTubeAuthCookies() =>
      rust_api.clearYoutubeAuthCookies();

  @override
  Future<YouTubeAuthStatus> getYouTubeAuthStatus() =>
      rust_api.getYoutubeAuthStatus();

  @override
  Future<List<MusicGenreCategory>> listMusicGenres() =>
      rust_api.listMusicGenres();

  @override
  Future<GenreBrowseResult> browseMusicGenre({
    required String genreLabel,
    String? params,
  }) =>
      rust_api.browseMusicGenre(genreLabel: genreLabel, params: params);

  @override
  Future<TrackCounterpart?> resolveTrackCounterpart({
    required Track track,
    required PlaybackMediaMode targetMode,
  }) =>
      rust_api.resolveTrackCounterpart(track: track, targetMode: targetMode);

  @override
  Future<void> addFavorite({required Track track}) =>
      rust_api.addFavorite(track: track);

  @override
  Future<bool> removeFavorite({required TrackId trackId}) =>
      rust_api.removeFavorite(trackId: trackId);

  @override
  Future<List<Track>> listFavorites() => rust_api.listFavorites();

  @override
  Future<bool> isFavorite({required TrackId trackId}) =>
      rust_api.isFavorite(trackId: trackId);

  @override
  Future<Playlist> createPlaylist({required String name}) =>
      rust_api.createPlaylist(name: name);

  @override
  Future<Playlist> renamePlaylist({
    required String playlistId,
    required String name,
  }) =>
      rust_api.renamePlaylist(playlistId: playlistId, name: name);

  @override
  Future<bool> deletePlaylist({required String playlistId}) =>
      rust_api.deletePlaylist(playlistId: playlistId);

  @override
  Future<Playlist> addTrackToPlaylist({
    required String playlistId,
    required Track track,
  }) =>
      rust_api.addTrackToPlaylist(playlistId: playlistId, track: track);

  @override
  Future<Playlist> removeTrackFromPlaylist({
    required String playlistId,
    required TrackId trackId,
  }) =>
      rust_api.removeTrackFromPlaylist(playlistId: playlistId, trackId: trackId);

  @override
  Future<Playlist> reorderPlaylistTracks({
    required String playlistId,
    required List<TrackId> orderedTrackIds,
  }) =>
      rust_api.reorderPlaylistTracks(
        playlistId: playlistId,
        orderedTrackIds: orderedTrackIds,
      );

  @override
  Future<List<Playlist>> listPlaylists() => rust_api.listPlaylists();

  @override
  Future<void> recordPlay({
    required Track track,
    required BigInt playedAtEpochMs,
  }) =>
      rust_api.recordPlay(track: track, playedAtEpochMs: playedAtEpochMs);

  @override
  Future<List<Track>> listRecentHistory({required int limit}) =>
      rust_api.listRecentHistory(limit: limit);

  @override
  Future<BigInt> clearExpiredLyricsCache({required BigInt nowEpochMs}) =>
      rust_api.clearExpiredLyricsCache(nowEpochMs: nowEpochMs);

  @override
  Future<bool> setAutoplayEnabled({required bool enabled}) =>
      rust_api.setAutoplayEnabled(enabled: enabled);

  @override
  Future<bool> isAutoplayEnabled() => rust_api.isAutoplayEnabled();

  @override
  Future<List<Track>> fetchAutoplaySuggestions({
    required Track seedTrack,
    required int limit,
  }) =>
      rust_api.fetchAutoplaySuggestions(seedTrack: seedTrack, limit: limit);

  @override
  Future<bool> recordAutoplaySkip({
    required Track track,
    required BigInt positionMs,
  }) =>
      rust_api.recordAutoplaySkip(track: track, positionMs: positionMs);

  @override
  Future<bool> recordTrackListenProgress({
    required Track track,
    required BigInt listenedMs,
  }) =>
      rust_api.recordTrackListenProgress(track: track, listenedMs: listenedMs);

  @override
  Future<PlaybackState> playTrack({required Track track}) =>
      rust_api.playTrack(track: track);

  @override
  Future<ResolvedStreamSource> resolveStreamSource({
    required TrackId trackId,
    required PlaybackMediaMode mode,
    List<String> excludeClients = const <String>[],
  }) =>
      rust_api.resolveStreamSource(
        trackId: trackId,
        mode: mode,
        excludeClients: excludeClients,
      );

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) =>
      rust_api.playTracks(tracks: tracks, startIndex: startIndex);

  @override
  Future<AudioQueue> selectQueueTracks({
    required List<Track> tracks,
    required int startIndex,
  }) =>
      rust_api.selectQueueTracks(tracks: tracks, startIndex: startIndex);

  @override
  Future<AudioQueue> addToQueue({required Track track}) =>
      rust_api.addToQueue(track: track);

  @override
  Future<AudioQueue> insertNext({required Track track}) =>
      rust_api.insertNext(track: track);

  @override
  Future<AudioQueue> removeFromQueue({required int index}) =>
      rust_api.removeFromQueue(index: index);

  @override
  Future<AudioQueue> reorderQueue({
    required int fromIndex,
    required int toIndex,
  }) =>
      rust_api.reorderQueue(fromIndex: fromIndex, toIndex: toIndex);

  @override
  Future<PlaybackState> updateOutputLatencyMs({required int latencyMs}) =>
      rust_api.updateOutputLatencyMs(latencyMs: latencyMs);

  @override
  Future<PlaybackState> play() => rust_api.play();

  @override
  Future<PlaybackState> pause() => rust_api.pause();

  @override
  Future<PlaybackState> next() => rust_api.next();

  @override
  Future<PlaybackState> previous() => rust_api.previous();

  @override
  Future<PlaybackState> seek({required BigInt positionMs}) =>
      rust_api.seek(positionMs: positionMs);

  @override
  Future<PlaybackState> setRepeatMode({required RepeatMode mode}) =>
      rust_api.setRepeatMode(mode: mode);

  @override
  Future<PlaybackState> setShuffle({required bool enabled}) =>
      rust_api.setShuffle(enabled: enabled);

  @override
  Future<PlaybackState> currentPlaybackState() =>
      rust_api.currentPlaybackState();

  @override
  Future<AudioQueue> currentQueue() => rust_api.currentQueue();

  @override
  Future<PlaybackState> loadQueue({required AudioQueue queue}) =>
      rust_api.loadQueue(queue: queue);

  @override
  Stream<PlaybackState> subscribePlaybackState() =>
      rust_api.subscribePlaybackState();
}
