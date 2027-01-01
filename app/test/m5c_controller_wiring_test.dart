import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/library_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/ambient_background.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/state_views.dart';

Track _sampleTrack({
  String id = 'yt-1',
  String title = 'Midnight Drift',
  String artist = 'Synth Artist',
  int durationMs = 210000,
}) {
  return Track(
    id: TrackId(provider: ProviderId.youTube, externalId: id),
    title: title,
    artist: artist,
    album: 'Night Waves',
    durationMs: BigInt.from(durationMs),
    explicit: false,
  );
}

PlaybackState _samplePlaybackState({
  PlaybackStatus status = PlaybackStatus.playing,
  Track? track,
  AudioCodec? codec = AudioCodec.aac,
  AudioQuality? quality = AudioQuality.high,
  int positionMs = 15000,
}) {
  final Track current = track ?? _sampleTrack();
  return PlaybackState(
    status: status,
    currentTrack: current,
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(45000),
    durationMs: current.durationMs,
    queueIndex: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
    activeCodec: codec,
    activeQuality: quality,
  );
}

class FakePlatformMediaBridge implements PlatformMediaBridge {
  FakePlatformMediaBridge({
    this.appDataDir = '/data/user/0/com.flumusic.app/files',
    this.powerSaveMode = false,
  });

  String? appDataDir;
  bool powerSaveMode;
  String appIcon = 'vinyl';
  final List<String> setAppIconCalls = <String>[];
  final List<PlaybackState> projections = <PlaybackState>[];
  final StreamController<PlatformMediaEvent> eventsController =
      StreamController<PlatformMediaEvent>.broadcast();

  void emit(PlatformMediaEvent event) => eventsController.add(event);

  Future<void> dispose() => eventsController.close();

  @override
  Future<String?> getAppDataDir() async => appDataDir;

  @override
  Future<bool> isPowerSaveMode() async => powerSaveMode;

  @override
  Future<void> updatePlaybackProjection(
    PlaybackState state, {
    bool manageAudioFocus = true,
  }) async {
    projections.add(state);
  }

  @override
  Future<void> stopPlaybackService() async {}

  @override
  Future<bool> requestAudioFocus() async => true;

  @override
  Future<void> abandonAudioFocus() async {}

  @override
  Future<String> getAppIcon() async => appIcon;

  @override
  Future<bool> setAppIcon(String iconKey) async {
    setAppIconCalls.add(iconKey);
    appIcon = iconKey;
    return true;
  }

  PickedFontFile? nextPickedFontFile;

  @override
  Future<PickedFontFile?> pickFontFile() async => nextPickedFontFile;

  @override
  Stream<PlatformMediaEvent> get events => eventsController.stream;
}

class FakeFlumusicGateway implements FlumusicGateway {
  final StreamController<PlaybackState> playbackController =
      StreamController<PlaybackState>.broadcast();

  String? initializedDbPath;
  int clearExpiredLyricsCalls = 0;
  int listFavoritesCalls = 0;
  int listPlaylistsCalls = 0;
  int listHistoryCalls = 0;
  int currentQueueCalls = 0;
  int pauseCalls = 0;
  int playCalls = 0;
  int nextCalls = 0;
  int previousCalls = 0;
  bool autoplayEnabled = false;
  final List<Track> autoplaySuggestions = <Track>[];
  final List<(Track, int)> fetchAutoplayCalls = <(Track, int)>[];
  final List<(Track, BigInt)> autoplaySkipCalls = <(Track, BigInt)>[];
  final List<(Track, BigInt)> listenProgressCalls = <(Track, BigInt)>[];
  final List<int> latencyUpdates = <int>[];
  final List<String> searchQueries = <String>[];
  Object? searchError;
  SearchResult nextSearchResult = SearchResult(
    tracks: <Track>[_sampleTrack(id: 'search-1', title: 'Found Track')],
    artists: const <String>['Found Artist'],
    albums: const <String>['Found Album'],
  );

  final List<Track> favorites = <Track>[];
  final List<Playlist> playlists = <Playlist>[];
  final List<Track> history = <Track>[];
  List<LyricsLine> lyricsLines = <LyricsLine>[
    LyricsLine(startMs: BigInt.zero, text: 'First lyric line'),
    LyricsLine(startMs: BigInt.from(10000), text: 'Second lyric line'),
    LyricsLine(startMs: BigInt.from(20000), text: 'Third lyric line'),
  ];
  LyricsKind lyricsKind = LyricsKind.synced;
  LyricsSource lyricsSource = LyricsSource.lrclib;
  int lyricsOffsetMs = 0;

  PlaybackState state = PlaybackState(
    status: PlaybackStatus.idle,
    positionMs: BigInt.zero,
    bufferedMs: BigInt.zero,
    durationMs: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );

  AudioQueue queue = AudioQueue(
    items: const <Track>[],
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    shuffleOrder: Uint64List(0),
  );

  int _nextPlaylistSeq = 1;

  void emitPlayback(PlaybackState nextState) {
    state = nextState;
    playbackController.add(nextState);
  }

  Future<void> dispose() => playbackController.close();

  @override
  Future<void> initRuntime({required String dbPath}) async {
    initializedDbPath = dbPath;
  }

  @override
  Future<SearchResult> search({required String query}) async {
    searchQueries.add(query);
    if (searchError != null) {
      throw searchError!;
    }
    return nextSearchResult;
  }

  @override
  Future<MusicSearchResult> searchMusic({
    required String query,
    required MusicSearchFilter filter,
  }) async {
    final SearchResult r = await search(query: query);
    return MusicSearchResult(
      songs: r.tracks,
      artists: r.artists
          .map((String name) => ArtistSearchItem(name: name))
          .toList(growable: false),
      albums: r.albums
          .map(
            (String title) => AlbumSearchItem(
              browseId: 'alb-$title',
              title: title,
              artist: '',
              isSingle: false,
            ),
          )
          .toList(growable: false),
      videos: const <Track>[],
    );
  }

  @override
  Future<AlbumDetail> fetchAlbumDetail({required String browseId}) async =>
      AlbumDetail(
        browseId: browseId,
        title: 'Album $browseId',
        artist: 'Artist',
        tracks: const <Track>[],
      );

  @override
  Future<HomeFeed> fetchHomeFeed({
    String? countryCode,
    bool forceRefresh = false,
  }) async =>
      const HomeFeed(
        countryCode: 'PE',
        personalized: false,
        basedOnTracks: <Track>[],
        trendingTracks: <Track>[],
        recommendedCollections: <HomePlaylistItem>[],
        userPlaylists: <HomePlaylistItem>[],
      );

  @override
  Future<YouTubeAuthStatus> setYouTubeAuthCookies({
    required String rawCookies,
  }) async =>
      const YouTubeAuthStatus(signedIn: true, hasSapisid: true, cookieCount: 1);

  @override
  Future<YouTubeAuthStatus> clearYouTubeAuthCookies() async =>
      const YouTubeAuthStatus(
        signedIn: false,
        hasSapisid: false,
        cookieCount: 0,
      );

  @override
  Future<YouTubeAuthStatus> getYouTubeAuthStatus() async =>
      const YouTubeAuthStatus(
        signedIn: false,
        hasSapisid: false,
        cookieCount: 0,
      );

  @override
  Future<List<MusicGenreCategory>> listMusicGenres() async =>
      const <MusicGenreCategory>[];

  @override
  Future<GenreBrowseResult> browseMusicGenre({
    required String genreLabel,
    String? params,
  }) async =>
      GenreBrowseResult(
        title: genreLabel,
        playlists: const <GenrePlaylistItem>[],
        albums: const <AlbumSearchItem>[],
        songs: const <Track>[],
        usedFallbackSearch: false,
      );

  @override
  Future<TrackCounterpart?> resolveTrackCounterpart({
    required Track track,
    required PlaybackMediaMode targetMode,
  }) async =>
      null;

  @override
  Future<(List<LyricsLine>, LyricsSource)> getLyrics({
    required Track track,
  }) async {
    return (lyricsLines, lyricsSource);
  }

  @override
  Future<LyricsPayload> fetchLyrics({
    required String trackId,
    required String title,
    required String artist,
    required BigInt durationSecs,
    String? album,
  }) async {
    return LyricsPayload(
      kind: lyricsLines.isEmpty ? LyricsKind.none : lyricsKind,
      source: lyricsSource,
      lines: lyricsLines,
    );
  }

  @override
  Future<int> getLyricsOffsetMs() async => lyricsOffsetMs;

  @override
  Future<int> setLyricsOffsetMs({required int offsetMs}) async {
    lyricsOffsetMs = offsetMs.clamp(-1500, 1500);
    return lyricsOffsetMs;
  }

  @override
  Future<String?> resolveTrackArtwork({required Track track}) async => null;

  @override
  Future<PlaylistImportReport> importPlaylistFromUrl({
    required String url,
  }) async =>
      throw UnimplementedError();

  @override
  Future<ArtistDetail> fetchArtistDetail({
    required String artistName,
    String? browseId,
  }) async =>
      ArtistDetail(
        name: artistName,
        browseId: browseId,
        topTracks: const <Track>[],
        albums: const <ArtistAlbum>[],
        videos: const <Track>[],
      );

  @override
  Future<void> addFavorite({required Track track}) async {
    if (!favorites.any((Track t) => t.id == track.id)) {
      favorites.add(track);
    }
  }

  @override
  Future<bool> removeFavorite({required TrackId trackId}) async {
    final int before = favorites.length;
    favorites.removeWhere((Track t) => t.id == trackId);
    return favorites.length < before;
  }

  @override
  Future<List<Track>> listFavorites() async {
    listFavoritesCalls++;
    return List<Track>.from(favorites);
  }

  @override
  Future<bool> isFavorite({required TrackId trackId}) async =>
      favorites.any((Track t) => t.id == trackId);

  @override
  Future<Playlist> createPlaylist({required String name}) async {
    final Playlist playlist = Playlist(
      id: 'pl-${_nextPlaylistSeq++}',
      name: name,
      trackIds: const <TrackId>[],
      createdAtEpochMs: BigInt.from(1000),
      updatedAtEpochMs: BigInt.from(1000),
    );
    playlists.add(playlist);
    return playlist;
  }

  @override
  Future<Playlist> renamePlaylist({
    required String playlistId,
    required String name,
  }) async {
    final int idx = playlists.indexWhere((Playlist p) => p.id == playlistId);
    final Playlist updated = Playlist(
      id: playlists[idx].id,
      name: name,
      trackIds: playlists[idx].trackIds,
      createdAtEpochMs: playlists[idx].createdAtEpochMs,
      updatedAtEpochMs: BigInt.from(2000),
    );
    playlists[idx] = updated;
    return updated;
  }

  @override
  Future<bool> deletePlaylist({required String playlistId}) async {
    final int before = playlists.length;
    playlists.removeWhere((Playlist p) => p.id == playlistId);
    return playlists.length < before;
  }

  @override
  Future<Playlist> addTrackToPlaylist({
    required String playlistId,
    required Track track,
  }) async {
    final int idx = playlists.indexWhere((Playlist p) => p.id == playlistId);
    final Playlist existing = playlists[idx];
    final Playlist updated = Playlist(
      id: existing.id,
      name: existing.name,
      trackIds: <TrackId>[...existing.trackIds, track.id],
      createdAtEpochMs: existing.createdAtEpochMs,
      updatedAtEpochMs: BigInt.from(3000),
    );
    playlists[idx] = updated;
    return updated;
  }

  @override
  Future<Playlist> removeTrackFromPlaylist({
    required String playlistId,
    required TrackId trackId,
  }) async {
    final int idx = playlists.indexWhere((Playlist p) => p.id == playlistId);
    final Playlist existing = playlists[idx];
    final Playlist updated = Playlist(
      id: existing.id,
      name: existing.name,
      trackIds: existing.trackIds.where((TrackId id) => id != trackId).toList(),
      createdAtEpochMs: existing.createdAtEpochMs,
      updatedAtEpochMs: BigInt.from(4000),
    );
    playlists[idx] = updated;
    return updated;
  }

  @override
  Future<Playlist> reorderPlaylistTracks({
    required String playlistId,
    required List<TrackId> orderedTrackIds,
  }) async {
    final int idx = playlists.indexWhere((Playlist p) => p.id == playlistId);
    final Playlist existing = playlists[idx];
    final Playlist updated = Playlist(
      id: existing.id,
      name: existing.name,
      trackIds: orderedTrackIds,
      createdAtEpochMs: existing.createdAtEpochMs,
      updatedAtEpochMs: BigInt.from(5000),
    );
    playlists[idx] = updated;
    return updated;
  }

  @override
  Future<List<Playlist>> listPlaylists() async {
    listPlaylistsCalls++;
    return List<Playlist>.from(playlists);
  }

  @override
  Future<void> recordPlay({
    required Track track,
    required BigInt playedAtEpochMs,
  }) async {
    history.removeWhere((Track t) => t.id == track.id);
    history.insert(0, track);
  }

  @override
  Future<List<Track>> listRecentHistory({required int limit}) async {
    listHistoryCalls++;
    return history.take(limit).toList();
  }

  @override
  Future<BigInt> clearExpiredLyricsCache({required BigInt nowEpochMs}) async {
    clearExpiredLyricsCalls++;
    return BigInt.from(3);
  }

  @override
  Future<bool> setAutoplayEnabled({required bool enabled}) async {
    autoplayEnabled = enabled;
    return autoplayEnabled;
  }

  @override
  Future<bool> isAutoplayEnabled() async => autoplayEnabled;

  @override
  Future<List<Track>> fetchAutoplaySuggestions({
    required Track seedTrack,
    required int limit,
  }) async {
    fetchAutoplayCalls.add((seedTrack, limit));
    return autoplaySuggestions.take(limit).toList();
  }

  @override
  Future<bool> recordAutoplaySkip({
    required Track track,
    required BigInt positionMs,
  }) async {
    autoplaySkipCalls.add((track, positionMs));
    return true;
  }

  @override
  Future<bool> recordTrackListenProgress({
    required Track track,
    required BigInt listenedMs,
  }) async {
    listenProgressCalls.add((track, listenedMs));
    return true;
  }

  @override
  Future<ResolvedStreamSource> resolveStreamSource({
    required TrackId trackId,
    required PlaybackMediaMode mode,
    List<String> excludeClients = const <String>[],
  }) async =>
      throw UnimplementedError();

  @override
  Future<AudioQueue> selectQueueTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async =>
      queue;

  @override
  Future<PlaybackState> playTrack({required Track track}) async {
    queue = AudioQueue(
      items: <Track>[track],
      currentIndex: BigInt.zero,
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      shuffleOrder: Uint64List(0),
    );
    state = _samplePlaybackState(track: track);
    playbackController.add(state);
    return state;
  }

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    queue = AudioQueue(
      items: List<Track>.from(tracks),
      currentIndex: BigInt.from(startIndex),
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      shuffleOrder: Uint64List(0),
    );
    state = _samplePlaybackState(track: tracks[startIndex]);
    playbackController.add(state);
    return state;
  }

  @override
  Future<AudioQueue> addToQueue({required Track track}) async {
    queue = AudioQueue(
      items: <Track>[...queue.items, track],
      currentIndex: queue.currentIndex,
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: queue.shuffleOrder,
    );
    return queue;
  }

  @override
  Future<AudioQueue> insertNext({required Track track}) async {
    final List<Track> items = List<Track>.from(queue.items);
    final int insertAt = (queue.currentIndex?.toInt() ?? -1) + 1;
    items.insert(insertAt.clamp(0, items.length), track);
    queue = AudioQueue(
      items: items,
      currentIndex: queue.currentIndex,
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: queue.shuffleOrder,
    );
    return queue;
  }

  @override
  Future<AudioQueue> removeFromQueue({required int index}) async {
    final List<Track> items = List<Track>.from(queue.items)..removeAt(index);
    queue = AudioQueue(
      items: items,
      currentIndex: queue.currentIndex,
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: queue.shuffleOrder,
    );
    return queue;
  }

  @override
  Future<AudioQueue> reorderQueue({
    required int fromIndex,
    required int toIndex,
  }) async {
    final List<Track> items = List<Track>.from(queue.items);
    final Track moved = items.removeAt(fromIndex);
    items.insert(toIndex.clamp(0, items.length), moved);
    queue = AudioQueue(
      items: items,
      currentIndex: queue.currentIndex,
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: queue.shuffleOrder,
    );
    return queue;
  }

  @override
  Future<PlaybackState> updateOutputLatencyMs({required int latencyMs}) async {
    latencyUpdates.add(latencyMs);
    state = PlaybackState(
      status: state.status,
      currentTrack: state.currentTrack,
      positionMs: state.positionMs,
      bufferedMs: state.bufferedMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: latencyMs,
      activeCodec: state.activeCodec,
      activeQuality: state.activeQuality,
      lastError: state.lastError,
    );
    return state;
  }

  @override
  Future<PlaybackState> play() async {
    playCalls++;
    state = PlaybackState(
      status: PlaybackStatus.playing,
      currentTrack: state.currentTrack,
      positionMs: state.positionMs,
      bufferedMs: state.bufferedMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: state.outputLatencyMs,
      activeCodec: state.activeCodec,
      activeQuality: state.activeQuality,
    );
    playbackController.add(state);
    return state;
  }

  @override
  Future<PlaybackState> pause() async {
    pauseCalls++;
    state = PlaybackState(
      status: PlaybackStatus.paused,
      currentTrack: state.currentTrack,
      positionMs: state.positionMs,
      bufferedMs: state.bufferedMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: state.outputLatencyMs,
      activeCodec: state.activeCodec,
      activeQuality: state.activeQuality,
    );
    playbackController.add(state);
    return state;
  }

  @override
  Future<PlaybackState> next() async {
    nextCalls++;
    return state;
  }

  @override
  Future<PlaybackState> previous() async {
    previousCalls++;
    return state;
  }

  @override
  Future<PlaybackState> seek({required BigInt positionMs}) async {
    state = PlaybackState(
      status: state.status,
      currentTrack: state.currentTrack,
      positionMs: positionMs,
      bufferedMs: state.bufferedMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: state.outputLatencyMs,
      activeCodec: state.activeCodec,
      activeQuality: state.activeQuality,
    );
    playbackController.add(state);
    return state;
  }

  @override
  Future<PlaybackState> setRepeatMode({required RepeatMode mode}) async {
    state = PlaybackState(
      status: state.status,
      currentTrack: state.currentTrack,
      positionMs: state.positionMs,
      bufferedMs: state.bufferedMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: mode,
      shuffleEnabled: state.shuffleEnabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: state.outputLatencyMs,
      activeCodec: state.activeCodec,
      activeQuality: state.activeQuality,
    );
    return state;
  }

  @override
  Future<PlaybackState> setShuffle({required bool enabled}) async {
    state = PlaybackState(
      status: state.status,
      currentTrack: state.currentTrack,
      positionMs: state.positionMs,
      bufferedMs: state.bufferedMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: state.repeatMode,
      shuffleEnabled: enabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: state.outputLatencyMs,
      activeCodec: state.activeCodec,
      activeQuality: state.activeQuality,
    );
    return state;
  }

  @override
  Future<PlaybackState> currentPlaybackState() async => state;

  @override
  Future<AudioQueue> currentQueue() async {
    currentQueueCalls++;
    return queue;
  }

  @override
  Future<PlaybackState> loadQueue({required AudioQueue queue}) async {
    this.queue = queue;
    return state;
  }

  @override
  Stream<PlaybackState> subscribePlaybackState() => playbackController.stream;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('MethodChannelPlatformMediaBridge', () {
    const MethodChannel controlChannel =
        MethodChannel('com.flumusic.app/media_control');
    const String eventsChannelName = 'com.flumusic.app/media_events';
    const StandardMethodCodec codec = StandardMethodCodec();

    tearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, null);
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMessageHandler(eventsChannelName, null);
    });

    test('invokes getAppDataDir, isPowerSaveMode, and updatePlaybackProjection',
        () async {
      final List<MethodCall> calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        calls.add(call);
        switch (call.method) {
          case 'getAppDataDir':
            return '/mock/app/data';
          case 'isPowerSaveMode':
            return true;
          case 'updatePlaybackProjection':
            return null;
          default:
            return null;
        }
      });

      final MethodChannelPlatformMediaBridge bridge =
          MethodChannelPlatformMediaBridge();

      expect(await bridge.getAppDataDir(), '/mock/app/data');
      expect(await bridge.isPowerSaveMode(), isTrue);
      await bridge.updatePlaybackProjection(_samplePlaybackState());

      expect(
        calls.map((MethodCall c) => c.method).toList(),
        <String>[
          'getAppDataDir',
          'isPowerSaveMode',
          'updatePlaybackProjection',
        ],
      );
      final Map<Object?, Object?> projection =
          calls.last.arguments as Map<Object?, Object?>;
      expect(projection['title'], 'Midnight Drift');
      expect(projection['isPlaying'], isTrue);
    });

    test('decodes becoming_noisy, next, and output_latency_ms events',
        () async {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMessageHandler(
        eventsChannelName,
        (ByteData? message) async {
          final MethodCall call = codec.decodeMethodCall(message);
          if (call.method == 'listen') {
            Future<void>.microtask(() async {
              for (final Object event in <Object>[
                'becoming_noisy',
                'next',
                <String, Object>{
                  'type': 'output_latency_ms',
                  'output_latency_ms': 140,
                },
              ]) {
                await TestDefaultBinaryMessengerBinding
                    .instance.defaultBinaryMessenger
                    .handlePlatformMessage(
                  eventsChannelName,
                  codec.encodeSuccessEnvelope(event),
                  (ByteData? _) {},
                );
              }
            });
            return codec.encodeSuccessEnvelope(null);
          }
          return codec.encodeSuccessEnvelope(null);
        },
      );

      final MethodChannelPlatformMediaBridge bridge =
          MethodChannelPlatformMediaBridge();

      final List<PlatformMediaEvent> received =
          await bridge.events.take(3).toList();

      expect(received[0], isA<PlatformBecomingNoisyEvent>());
      expect(received[1], isA<PlatformNextEvent>());
      expect(received[2], const PlatformOutputLatencyChangedEvent(140));
    });
  });

  group('FlumusicController & AppShell wiring', () {
    late FakeFlumusicGateway gateway;
    late FakePlatformMediaBridge bridge;
    late FlumusicController controller;

    setUp(() {
      gateway = FakeFlumusicGateway();
      bridge = FakePlatformMediaBridge();
      controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        metadataDebounce: Duration.zero,
      );
    });

    tearDown(() async {
      controller.dispose();
      await gateway.dispose();
      await bridge.dispose();
    });

    test('1. startup lifecycle initializes runtime, loads data, clears cache',
        () async {
      final Track fav = _sampleTrack(id: 'fav-1', title: 'Favorite Song');
      gateway.favorites.add(fav);
      gateway.history.add(fav);
      await gateway.createPlaylist(name: 'Road Trip');

      await controller.initialize();
      await Future<void>.delayed(Duration.zero);

      expect(
        gateway.initializedDbPath,
        '/data/user/0/com.flumusic.app/files/flumusic.db',
      );
      expect(controller.isInitialized, isTrue);
      expect(gateway.listFavoritesCalls, 1);
      expect(gateway.listPlaylistsCalls, 1);
      expect(gateway.listHistoryCalls, 1);
      expect(gateway.currentQueueCalls, greaterThanOrEqualTo(1));
      expect(gateway.clearExpiredLyricsCalls, 1);
      expect(controller.favorites, hasLength(1));
      expect(controller.playlists, hasLength(1));

      gateway.emitPlayback(_samplePlaybackState(track: fav));
      await Future<void>.delayed(Duration.zero);
      expect(controller.playbackState.currentTrack?.id, fav.id);
      expect(bridge.projections, isNotEmpty);
    });

    test('2. debounced search fires once after typing settles and retries',
        () async {
      await controller.initialize();

      controller.onSearchQueryChanged('s');
      controller.onSearchQueryChanged('sy');
      controller.onSearchQueryChanged('synth');

      expect(gateway.searchQueries, isEmpty);
      expect(controller.searchState, FlumusicViewState.loading);

      await Future<void>.delayed(const Duration(milliseconds: 420));

      expect(gateway.searchQueries, <String>['synth']);
      expect(controller.searchState, FlumusicViewState.active);
      expect(controller.searchResult?.tracks.single.title, 'Found Track');

      gateway.searchError = Exception('network offline');
      controller.onSearchQueryChanged('ambient');
      await Future<void>.delayed(const Duration(milliseconds: 420));

      expect(controller.searchState, FlumusicViewState.error);
      expect(controller.searchErrorMessage, contains('network offline'));

      gateway.searchError = null;
      await controller.retrySearch();
      expect(controller.searchState, FlumusicViewState.active);
      expect(gateway.searchQueries, <String>['synth', 'ambient', 'ambient']);
    });

    test('patch3 instant search settles within 350ms and caches repeat queries',
        () async {
      await controller.initialize();

      controller.onSearchQueryChanged('daft punk');
      await Future<void>.delayed(const Duration(milliseconds: 350));
      expect(gateway.searchQueries, <String>['daft punk']);
      expect(controller.searchState, FlumusicViewState.active);

      // Re-typing the exact same query hits in-memory cache with 0 extra network calls.
      controller.onSearchQueryChanged('daft');
      controller.onSearchQueryChanged('daft punk');
      await Future<void>.delayed(const Duration(milliseconds: 350));
      expect(gateway.searchQueries, <String>['daft punk']);
      expect(controller.searchState, FlumusicViewState.active);
    });

    test('3. playlist CRUD and favorite toggle update controller state',
        () async {
      await controller.initialize();
      final Track track = _sampleTrack(id: 'crud-1', title: 'CRUD Track');

      await controller.toggleFavorite(track);
      expect(controller.isFavorite(track.id), isTrue);
      expect(gateway.favorites, hasLength(1));

      await controller.toggleFavorite(track);
      expect(controller.isFavorite(track.id), isFalse);
      expect(gateway.favorites, isEmpty);

      await controller.createPlaylist('Focus');
      expect(controller.playlists.single.name, 'Focus');
      final String playlistId = controller.playlists.single.id;

      await controller.renamePlaylist(playlistId, 'Deep Focus');
      expect(controller.playlists.single.name, 'Deep Focus');

      await controller.deletePlaylist(playlistId);
      expect(controller.playlists, isEmpty);
    });

    test('4. native media events forward to gateway commands', () async {
      await controller.initialize();

      bridge.emit(const PlatformBecomingNoisyEvent());
      bridge.emit(const PlatformNextEvent());
      bridge.emit(const PlatformOutputLatencyChangedEvent(185));
      await Future<void>.delayed(Duration.zero);

      expect(gateway.pauseCalls, 1);
      expect(gateway.nextCalls, 1);
      expect(gateway.latencyUpdates, <int>[185]);
    });

    testWidgets(
      '5. NowPlayingScreen displays dynamic AAC -> Opus codec badge',
      (WidgetTester tester) async {
        await controller.initialize();
        gateway.emitPlayback(
          _samplePlaybackState(codec: AudioCodec.aac, quality: AudioQuality.high),
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(controller: controller),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(MiniPlayer), findsOneWidget);
        await tester.tap(find.byType(MiniPlayer));
        await tester.pumpAndSettle();

        expect(find.text('AAC · High'), findsOneWidget);
        expect(find.text('Opus · High'), findsNothing);

        gateway.emitPlayback(
          _samplePlaybackState(
            codec: AudioCodec.opus,
            quality: AudioQuality.high,
          ),
        );
        await tester.pumpAndSettle();

        expect(find.text('Opus · High'), findsOneWidget);
        expect(find.text('AAC · High'), findsNothing);
      },
    );

    testWidgets(
      '6. power save mode propagates to AmbientBackground, GlassSurface, and SyncedLyricsScreen',
      (WidgetTester tester) async {
        bridge.powerSaveMode = true;
        await controller.initialize();
        gateway.emitPlayback(_samplePlaybackState());

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(controller: controller),
          ),
        );
        await tester.pumpAndSettle();

        final AmbientBackground shellAmbient = tester.widget<AmbientBackground>(
          find.byType(AmbientBackground).first,
        );
        expect(shellAmbient.isPowerSaveMode, isTrue);

        final Iterable<GlassSurface> shellGlasses =
            tester.widgetList<GlassSurface>(find.byType(GlassSurface));
        expect(shellGlasses, isNotEmpty);
        expect(
          shellGlasses.every((GlassSurface g) => g.isPowerSaveMode),
          isTrue,
        );

        await tester.tap(find.byType(MiniPlayer));
        await tester.pumpAndSettle();

        final Finder lyricsButton = find.byTooltip('Synced Lyrics');
        await tester.ensureVisible(lyricsButton);
        await tester.pumpAndSettle();
        await tester.tap(lyricsButton);
        await tester.pumpAndSettle();

        final SyncedLyricsScreen lyricsScreen =
            tester.widget<SyncedLyricsScreen>(find.byType(SyncedLyricsScreen));
        expect(lyricsScreen.isPowerSaveMode, isTrue);
        expect(
          find.descendant(
            of: find.byType(SyncedLyricsScreen),
            matching: find.byType(ImageFiltered),
          ),
          findsNothing,
        );
      },
    );

    testWidgets(
      'AppShell renders wired LibraryScreen playlist actions menu',
      (WidgetTester tester) async {
        await gateway.createPlaylist(name: 'My Mix');
        await controller.initialize();

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(
              initialTab: AppTab.library,
              controller: controller,
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(LibraryScreen), findsOneWidget);
        expect(find.text('My Mix'), findsOneWidget);
        expect(find.byTooltip('Playlist actions'), findsOneWidget);
      },
    );
  });
}
