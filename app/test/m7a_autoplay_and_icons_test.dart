import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/up_next_queue_sheet.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/state_views.dart';

Track _track(
  String id, {
  String title = 'Track',
  String artist = 'Artist',
  int durationMs = 200000,
}) {
  return Track(
    id: TrackId(provider: ProviderId.youTube, externalId: id),
    title: title,
    artist: artist,
    album: 'Album',
    durationMs: BigInt.from(durationMs),
    explicit: false,
  );
}

PlaybackState _playbackState({
  required Track track,
  int positionMs = 0,
  int? durationMs,
  int queueIndex = 0,
  PlaybackStatus status = PlaybackStatus.playing,
}) {
  return PlaybackState(
    status: status,
    currentTrack: track,
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(positionMs + 10000),
    durationMs: BigInt.from(durationMs ?? track.durationMs.toInt()),
    queueIndex: BigInt.from(queueIndex),
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );
}

class _FakeBridge implements PlatformMediaBridge {
  String icon = 'vinyl';
  bool setIconReturn = true;
  final List<String> setIconCalls = <String>[];
  final StreamController<PlatformMediaEvent> eventsController =
      StreamController<PlatformMediaEvent>.broadcast();

  Future<void> dispose() => eventsController.close();

  @override
  Future<String?> getAppDataDir() async => '/tmp/flumusic_test';

  @override
  Future<bool> isPowerSaveMode() async => false;

  @override
  Future<void> updatePlaybackProjection(
    PlaybackState state, {
    bool manageAudioFocus = true,
  }) async {}

  @override
  Future<void> stopPlaybackService() async {}

  @override
  Future<bool> requestAudioFocus() async => true;

  @override
  Future<void> abandonAudioFocus() async {}

  @override
  Future<String> getAppIcon() async => icon;

  @override
  Future<bool> setAppIcon(String iconKey) async {
    setIconCalls.add(iconKey);
    if (setIconReturn) {
      icon = iconKey;
    }
    return setIconReturn;
  }

  @override
  Future<PickedFontFile?> pickFontFile() async => null;

  @override
  Stream<PlatformMediaEvent> get events => eventsController.stream;
}

class _FakeGateway implements FlumusicGateway {
  final StreamController<PlaybackState> playbackController =
      StreamController<PlaybackState>.broadcast();

  bool autoplayEnabled = false;
  List<Track> autoplaySuggestions = <Track>[];
  Completer<List<Track>>? pendingAutoplay;

  final List<bool> setAutoplayCalls = <bool>[];
  final List<(Track, int)> fetchAutoplayCalls = <(Track, int)>[];
  final List<(Track, BigInt)> skipCalls = <(Track, BigInt)>[];
  final List<(Track, BigInt)> listenProgressCalls = <(Track, BigInt)>[];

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

  void emitPlayback(PlaybackState nextState) {
    state = nextState;
    playbackController.add(nextState);
  }

  Future<void> dispose() => playbackController.close();

  @override
  Future<void> initRuntime({required String dbPath}) async {}

  @override
  Future<SearchResult> search({required String query}) async => SearchResult(
        tracks: const <Track>[],
        artists: const <String>[],
        albums: const <String>[],
      );

  @override
  Future<MusicSearchResult> searchMusic({
    required String query,
    required MusicSearchFilter filter,
  }) async =>
      const MusicSearchResult(
        songs: <Track>[],
        artists: <ArtistSearchItem>[],
        albums: <AlbumSearchItem>[],
        videos: <Track>[],
      );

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
  }) async =>
      (const <LyricsLine>[], LyricsSource.none);

  @override
  Future<LyricsPayload> fetchLyrics({
    required String trackId,
    required String title,
    required String artist,
    required BigInt durationSecs,
  }) async =>
      const LyricsPayload(
        kind: LyricsKind.none,
        source: LyricsSource.none,
        lines: <LyricsLine>[],
      );

  @override
  Future<int> getLyricsOffsetMs() async => 0;

  @override
  Future<int> setLyricsOffsetMs({required int offsetMs}) async =>
      offsetMs.clamp(-1500, 1500);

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
  Future<void> addFavorite({required Track track}) async {}

  @override
  Future<bool> removeFavorite({required TrackId trackId}) async => false;

  @override
  Future<List<Track>> listFavorites() async => const <Track>[];

  @override
  Future<bool> isFavorite({required TrackId trackId}) async => false;

  @override
  Future<Playlist> createPlaylist({required String name}) async => Playlist(
        id: 'p1',
        name: name,
        trackIds: const <TrackId>[],
        createdAtEpochMs: BigInt.zero,
        updatedAtEpochMs: BigInt.zero,
      );

  @override
  Future<Playlist> renamePlaylist({
    required String playlistId,
    required String name,
  }) async =>
      throw UnimplementedError();

  @override
  Future<bool> deletePlaylist({required String playlistId}) async => false;

  @override
  Future<Playlist> addTrackToPlaylist({
    required String playlistId,
    required Track track,
  }) async =>
      throw UnimplementedError();

  @override
  Future<Playlist> removeTrackFromPlaylist({
    required String playlistId,
    required TrackId trackId,
  }) async =>
      throw UnimplementedError();

  @override
  Future<Playlist> reorderPlaylistTracks({
    required String playlistId,
    required List<TrackId> orderedTrackIds,
  }) async =>
      throw UnimplementedError();

  @override
  Future<List<Playlist>> listPlaylists() async => const <Playlist>[];

  @override
  Future<void> recordPlay({
    required Track track,
    required BigInt playedAtEpochMs,
  }) async {}

  @override
  Future<List<Track>> listRecentHistory({required int limit}) async =>
      const <Track>[];

  @override
  Future<BigInt> clearExpiredLyricsCache({required BigInt nowEpochMs}) async =>
      BigInt.zero;

  @override
  Future<bool> setAutoplayEnabled({required bool enabled}) async {
    setAutoplayCalls.add(enabled);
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
    if (pendingAutoplay != null) {
      return pendingAutoplay!.future;
    }
    return autoplaySuggestions.take(limit).toList();
  }

  @override
  Future<bool> recordAutoplaySkip({
    required Track track,
    required BigInt positionMs,
  }) async {
    skipCalls.add((track, positionMs));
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
    state = _playbackState(track: track);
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
    state = _playbackState(track: tracks[startIndex], queueIndex: startIndex);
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
  Future<AudioQueue> insertNext({required Track track}) async => queue;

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
  }) async =>
      queue;

  @override
  Future<PlaybackState> updateOutputLatencyMs({
    required int latencyMs,
  }) async =>
      state;

  @override
  Future<PlaybackState> play() async => state;

  @override
  Future<PlaybackState> pause() async => state;

  @override
  Future<PlaybackState> next() async {
    final int nextIdx = (queue.currentIndex?.toInt() ?? 0) + 1;
    if (nextIdx < queue.items.length) {
      queue = AudioQueue(
        items: queue.items,
        currentIndex: BigInt.from(nextIdx),
        repeatMode: queue.repeatMode,
        shuffleEnabled: queue.shuffleEnabled,
        shuffleOrder: queue.shuffleOrder,
      );
      state = _playbackState(track: queue.items[nextIdx], queueIndex: nextIdx);
      playbackController.add(state);
    }
    return state;
  }

  @override
  Future<PlaybackState> previous() async => state;

  @override
  Future<PlaybackState> seek({required BigInt positionMs}) async {
    state = _playbackState(
      track: state.currentTrack!,
      positionMs: positionMs.toInt(),
      queueIndex: state.queueIndex?.toInt() ?? 0,
    );
    return state;
  }

  @override
  Future<PlaybackState> setRepeatMode({required RepeatMode mode}) async =>
      state;

  @override
  Future<PlaybackState> setShuffle({required bool enabled}) async => state;

  @override
  Future<PlaybackState> currentPlaybackState() async => state;

  @override
  Future<AudioQueue> currentQueue() async => queue;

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

  group('MethodChannelPlatformMediaBridge app icon', () {
    const MethodChannel controlChannel =
        MethodChannel('com.flumusic.app/media_control');

    tearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, null);
    });

    test('getAppIcon and setAppIcon forward to native channel', () async {
      final List<MethodCall> calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        calls.add(call);
        if (call.method == 'getAppIcon') return 'cassette';
        if (call.method == 'setAppIcon') return true;
        return null;
      });

      final MethodChannelPlatformMediaBridge bridge =
          MethodChannelPlatformMediaBridge();

      expect(await bridge.getAppIcon(), 'cassette');
      expect(await bridge.setAppIcon('banana'), isTrue);
      expect(calls[0].method, 'getAppIcon');
      expect(calls[1].method, 'setAppIcon');
      expect(calls[1].arguments, <String, Object?>{'icon': 'banana'});
    });

    test('getAppIcon falls back to vinyl and setAppIcon to false on error',
        () async {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        throw PlatformException(code: 'UNAVAILABLE');
      });

      final MethodChannelPlatformMediaBridge bridge =
          MethodChannelPlatformMediaBridge();

      expect(await bridge.getAppIcon(), 'vinyl');
      expect(await bridge.setAppIcon('banana'), isFalse);
    });
  });

  group('FlumusicController Autoplay & App Icon', () {
    late _FakeGateway gateway;
    late _FakeBridge bridge;
    late FlumusicController controller;

    setUp(() {
      gateway = _FakeGateway();
      bridge = _FakeBridge();
      controller = FlumusicController(gateway: gateway, bridge: bridge);
    });

    tearDown(() async {
      controller.dispose();
      await gateway.dispose();
      await bridge.dispose();
    });

    test('syncs autoplayEnabled and selectedAppIcon on initialize()', () async {
      gateway.autoplayEnabled = true;
      bridge.icon = 'banana';

      await controller.initialize();

      expect(controller.autoplayEnabled, isTrue);
      expect(controller.selectedAppIcon, AppIconOption.banana);
    });

    test('does not preload when autoplay is disabled', () async {
      await controller.initialize();
      gateway.autoplaySuggestions = <Track>[_track('sug-1')];

      await controller.playTrack(_track('t-1'));
      await Future<void>.delayed(Duration.zero);

      expect(gateway.fetchAutoplayCalls, isEmpty);
      expect(controller.queue.items, hasLength(1));
    });

    test('does not preload when more than 2 upcoming tracks remain', () async {
      gateway.autoplayEnabled = true;
      gateway.autoplaySuggestions = <Track>[_track('sug-1')];
      await controller.initialize();

      await controller.playTracks(<Track>[
        _track('t-1'),
        _track('t-2'),
        _track('t-3'),
        _track('t-4'),
      ]);
      await Future<void>.delayed(Duration.zero);

      // 3 upcoming tracks (t-2, t-3, t-4) > 2 -> no preload
      expect(gateway.fetchAutoplayCalls, isEmpty);
      expect(controller.queue.items, hasLength(4));
    });

    test('preloads suggestions when autoplay enabled and <= 2 upcoming tracks',
        () async {
      final Completer<List<Track>> completer = Completer<List<Track>>();
      gateway.pendingAutoplay = completer;
      await controller.initialize();

      await controller.playTracks(<Track>[
        _track('t-1'),
        _track('t-2'),
        _track('t-3'),
      ]);
      await Future<void>.delayed(Duration.zero);
      expect(gateway.fetchAutoplayCalls, isEmpty);

      await controller.setAutoplayEnabled(true);
      await Future<void>.delayed(Duration.zero);

      expect(controller.autoplayEnabled, isTrue);
      expect(controller.isPreloadingAutoplay, isTrue);
      expect(gateway.fetchAutoplayCalls, hasLength(1));
      expect(gateway.fetchAutoplayCalls.single.$1.id.externalId, 't-1');
      expect(gateway.fetchAutoplayCalls.single.$2, 5);

      completer.complete(<Track>[_track('sug-1'), _track('sug-2')]);
      await Future<void>.delayed(Duration.zero);
      await Future<void>.delayed(Duration.zero);

      expect(controller.isPreloadingAutoplay, isFalse);
      expect(controller.queue.items.map((Track t) => t.id.externalId), <String>[
        't-1',
        't-2',
        't-3',
        'sug-1',
        'sug-2',
      ]);
    });

    test('preloads when removeFromQueue drops upcoming count to <= 2',
        () async {
      gateway.autoplayEnabled = true;
      gateway.autoplaySuggestions = <Track>[_track('sug-1')];
      await controller.initialize();

      await controller.playTracks(<Track>[
        _track('t-1'),
        _track('t-2'),
        _track('t-3'),
        _track('t-4'),
      ]);
      await Future<void>.delayed(Duration.zero);
      expect(gateway.fetchAutoplayCalls, isEmpty);

      await controller.removeFromQueue(3);
      await Future<void>.delayed(Duration.zero);
      await Future<void>.delayed(Duration.zero);

      expect(gateway.fetchAutoplayCalls, hasLength(1));
      expect(controller.queue.items.last.id.externalId, 'sug-1');
    });

    test('reports listen progress once per track at >= 60%', () async {
      await controller.initialize();
      final Track track = _track('anchor-1', durationMs: 100000);
      await controller.playTrack(track);

      gateway.emitPlayback(_playbackState(track: track, positionMs: 59999));
      await Future<void>.delayed(Duration.zero);
      expect(gateway.listenProgressCalls, isEmpty);

      gateway.emitPlayback(_playbackState(track: track, positionMs: 60000));
      await Future<void>.delayed(Duration.zero);
      expect(gateway.listenProgressCalls, hasLength(1));
      expect(gateway.listenProgressCalls.single.$2, BigInt.from(60000));

      gateway.emitPlayback(_playbackState(track: track, positionMs: 80000));
      await Future<void>.delayed(Duration.zero);
      expect(gateway.listenProgressCalls, hasLength(1));

      final Track next = _track('anchor-2', durationMs: 100000);
      gateway.emitPlayback(_playbackState(track: next, positionMs: 65000));
      await Future<void>.delayed(Duration.zero);
      expect(gateway.listenProgressCalls, hasLength(2));
      expect(gateway.listenProgressCalls.last.$1.id.externalId, 'anchor-2');
    });

    test('reports early skip when nextTrack() called before 20 s', () async {
      await controller.initialize();
      final Track t1 = _track('skip-1');
      final Track t2 = _track('skip-2');
      await controller.playTracks(<Track>[t1, t2]);

      gateway.emitPlayback(_playbackState(track: t1, positionMs: 12000));
      await Future<void>.delayed(Duration.zero);
      await controller.nextTrack();
      expect(gateway.skipCalls, hasLength(1));
      expect(gateway.skipCalls.single.$1.id.externalId, 'skip-1');
      expect(gateway.skipCalls.single.$2, BigInt.from(12000));

      gateway.emitPlayback(
        _playbackState(track: t2, positionMs: 20000, queueIndex: 1),
      );
      await Future<void>.delayed(Duration.zero);
      await controller.nextTrack();
      expect(gateway.skipCalls, hasLength(1));
    });

    test('setAppIcon updates state, notifies, and returns bridge result',
        () async {
      await controller.initialize();
      int notifications = 0;
      controller.addListener(() => notifications++);

      final bool ok = await controller.setAppIcon(AppIconOption.cassette);

      expect(ok, isTrue);
      expect(controller.selectedAppIcon, AppIconOption.cassette);
      expect(bridge.setIconCalls, <String>['cassette']);
      expect(notifications, 1);
    });
  });

  group('UpNextQueueSheet Autoplay UI', () {
    testWidgets('renders Autoplay switch, triggers callback, shows spinner',
        (WidgetTester tester) async {
      bool? toggledValue;
      final AudioQueue queue = AudioQueue(
        items: <Track>[_track('q-1', title: 'Now Song')],
        currentIndex: BigInt.zero,
        repeatMode: RepeatMode.off,
        shuffleEnabled: false,
        shuffleOrder: Uint64List(0),
      );

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: Scaffold(
            body: UpNextQueueSheet(
              state: FlumusicViewState.active,
              queue: queue,
              autoplayEnabled: false,
              isLoadingAutoplay: true,
              onToggleAutoplay: (bool v) => toggledValue = v,
            ),
          ),
        ),
      );

      expect(find.text('Autoplay'), findsOneWidget);
      expect(
        find.text('Sugerencias coherentes al final de la cola'),
        findsOneWidget,
      );
      expect(find.byType(CircularProgressIndicator), findsOneWidget);

      await tester.tap(find.byType(Switch));
      await tester.pump();
      expect(toggledValue, isTrue);
    });

    testWidgets('hides spinner when not loading autoplay',
        (WidgetTester tester) async {
      final AudioQueue queue = AudioQueue(
        items: <Track>[_track('q-1', title: 'Now Song')],
        currentIndex: BigInt.zero,
        repeatMode: RepeatMode.off,
        shuffleEnabled: false,
        shuffleOrder: Uint64List(0),
      );

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: Scaffold(
            body: UpNextQueueSheet(
              state: FlumusicViewState.active,
              queue: queue,
              autoplayEnabled: true,
              isLoadingAutoplay: false,
              onToggleAutoplay: (_) {},
            ),
          ),
        ),
      );

      expect(find.byType(CircularProgressIndicator), findsNothing);
    });
  });

  group('SettingsScreen Apariencia section', () {
    testWidgets('shows 3 icon options, updates selection, displays notice',
        (WidgetTester tester) async {
      AppIconOption? selected;

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: SettingsScreen(
            initialAppIcon: AppIconOption.vinyl,
            onAppIconChanged: (AppIconOption icon) => selected = icon,
          ),
        ),
      );
      await tester.pumpAndSettle();

      final Finder appearanceFinder = find.text('Apariencia');
      await tester.scrollUntilVisible(
        appearanceFinder,
        200.0,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.ensureVisible(appearanceFinder);
      await tester.pumpAndSettle();

      expect(appearanceFinder, findsOneWidget);
      expect(find.text('Vinilo'), findsOneWidget);
      expect(find.text('Casete'), findsOneWidget);
      expect(find.text('Banana'), findsOneWidget);
      final Finder noticeFinder = find.text(
        'El launcher puede tardar un par de segundos en actualizar el ícono.',
      );
      await tester.ensureVisible(noticeFinder);
      await tester.pumpAndSettle();
      expect(noticeFinder, findsOneWidget);

      await tester.ensureVisible(find.text('Casete'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Casete'));
      await tester.pumpAndSettle();
      expect(selected, AppIconOption.cassette);

      final Semantics bananaSemantics = tester.widget<Semantics>(
        find.byWidgetPredicate(
          (Widget w) => w is Semantics && w.properties.label == 'Banana',
        ),
      );
      expect(bananaSemantics.properties.selected, isFalse);

      await tester.tap(find.text('Banana'));
      await tester.pumpAndSettle();
      expect(selected, AppIconOption.banana);

      final Semantics bananaAfter = tester.widget<Semantics>(
        find.byWidgetPredicate(
          (Widget w) => w is Semantics && w.properties.label == 'Banana',
        ),
      );
      expect(bananaAfter.properties.selected, isTrue);
    });
  });
}
