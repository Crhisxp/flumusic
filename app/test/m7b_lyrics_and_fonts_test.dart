import 'dart:async';
import 'dart:io';

// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/lyrics_font_service.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/lyrics_appearance_sheet.dart';
import 'package:flumusic/widgets/state_views.dart';

Uint8List _fakeTtfBytes({int seed = 1}) =>
    Uint8List.fromList(<int>[0x00, 0x01, 0x00, 0x00, 0x00, 0x0A, seed, 0x42]);

Uint8List _fakeOtfBytes({int seed = 2}) =>
    Uint8List.fromList(<int>[0x4F, 0x54, 0x54, 0x4F, 0x00, 0x08, seed, 0x99]);

Track _track(
  String id, {
  String title = 'Bruma Nocturna',
  String artist = 'Corazón Eléctrico',
  int durationMs = 200000,
}) {
  return Track(
    id: TrackId(provider: ProviderId.youTube, externalId: id),
    title: title,
    artist: artist,
    album: 'Señales',
    durationMs: BigInt.from(durationMs),
    explicit: false,
  );
}

PlaybackState _playbackState({
  required Track track,
  int positionMs = 0,
  PlaybackStatus status = PlaybackStatus.paused,
}) {
  return PlaybackState(
    status: status,
    currentTrack: track,
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(positionMs + 5000),
    durationMs: track.durationMs,
    queueIndex: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );
}

class _FakeBridge implements PlatformMediaBridge {
  _FakeBridge({this.appDataDir});

  final String? appDataDir;
  PickedFontFile? pickedFont;
  final StreamController<PlatformMediaEvent> _events =
      StreamController<PlatformMediaEvent>.broadcast();

  Future<void> dispose() => _events.close();

  @override
  Future<String?> getAppDataDir() async => appDataDir;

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
  Future<String> getAppIcon() async => 'vinyl';

  @override
  Future<bool> setAppIcon(String iconKey) async => true;

  @override
  Future<PickedFontFile?> pickFontFile() async => pickedFont;

  @override
  Stream<PlatformMediaEvent> get events => _events.stream;
}

class _FakeGateway implements FlumusicGateway {
  final StreamController<PlaybackState> _playback =
      StreamController<PlaybackState>.broadcast();

  LyricsPayload nextPayload = const LyricsPayload(
    kind: LyricsKind.none,
    source: LyricsSource.none,
    lines: <LyricsLine>[],
  );
  int persistedOffsetMs = 0;
  final List<int> setOffsetCalls = <int>[];
  final List<(String, String, String, BigInt)> fetchLyricsCalls =
      <(String, String, String, BigInt)>[];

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

  final AudioQueue queue = AudioQueue(
    items: const <Track>[],
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    shuffleOrder: Uint64List(0),
  );

  void emitPlayback(PlaybackState nextState) {
    state = nextState;
    _playback.add(nextState);
  }

  Future<void> dispose() => _playback.close();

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
      (nextPayload.lines, nextPayload.source);

  @override
  Future<LyricsPayload> fetchLyrics({
    required String trackId,
    required String title,
    required String artist,
    required BigInt durationSecs,
    String? album,
  }) async {
    fetchLyricsCalls.add((trackId, title, artist, durationSecs));
    return nextPayload;
  }

  @override
  Future<int> getLyricsOffsetMs() async => persistedOffsetMs;

  @override
  Future<int> setLyricsOffsetMs({required int offsetMs}) async {
    setOffsetCalls.add(offsetMs);
    persistedOffsetMs = offsetMs.clamp(-1500, 1500);
    return persistedOffsetMs;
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
  Future<void> addFavorite({required Track track}) async {}

  @override
  Future<bool> removeFavorite({required TrackId trackId}) async => false;

  @override
  Future<List<Track>> listFavorites() async => const <Track>[];

  @override
  Future<bool> isFavorite({required TrackId trackId}) async => false;

  @override
  Future<Playlist> createPlaylist({required String name}) async =>
      throw UnimplementedError();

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
  Future<bool> setAutoplayEnabled({required bool enabled}) async => enabled;

  @override
  Future<bool> isAutoplayEnabled() async => false;

  @override
  Future<List<Track>> fetchAutoplaySuggestions({
    required Track seedTrack,
    required int limit,
  }) async =>
      const <Track>[];

  @override
  Future<bool> recordAutoplaySkip({
    required Track track,
    required BigInt positionMs,
  }) async =>
      false;

  @override
  Future<bool> recordTrackListenProgress({
    required Track track,
    required BigInt listenedMs,
  }) async =>
      false;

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
    state = _playbackState(track: track, status: PlaybackStatus.playing);
    return state;
  }

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async =>
      state;

  @override
  Future<AudioQueue> addToQueue({required Track track}) async => queue;

  @override
  Future<AudioQueue> insertNext({required Track track}) async => queue;

  @override
  Future<AudioQueue> removeFromQueue({required int index}) async => queue;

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
  Future<PlaybackState> next() async => state;

  @override
  Future<PlaybackState> previous() async => state;

  @override
  Future<PlaybackState> seek({required BigInt positionMs}) async => state;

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
  Future<PlaybackState> loadQueue({required AudioQueue queue}) async => state;

  @override
  Stream<PlaybackState> subscribePlaybackState() => _playback.stream;
}

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('MethodChannelPlatformMediaBridge pickFontFile', () {
    const MethodChannel controlChannel =
        MethodChannel('com.flumusic.app/media_control');

    tearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, null);
    });

    test('returns PickedFontFile on success and null on cancel/error',
        () async {
      final MethodChannelPlatformMediaBridge bridge =
          MethodChannelPlatformMediaBridge();

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        expect(call.method, 'pickFontFile');
        return <String, Object?>{
          'name': 'MiFuente.otf',
          'path': '/cache/MiFuente.otf',
        };
      });
      final PickedFontFile? picked = await bridge.pickFontFile();
      expect(
        picked,
        const PickedFontFile(name: 'MiFuente.otf', path: '/cache/MiFuente.otf'),
      );

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        return null;
      });
      expect(await bridge.pickFontFile(), isNull);

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        throw PlatformException(code: 'cancelled');
      });
      expect(await bridge.pickFontFile(), isNull);

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(controlChannel, (MethodCall call) async {
        throw MissingPluginException('missing');
      });
      expect(await bridge.pickFontFile(), isNull);
    });
  });

  group('FlumusicController lyrics kinds and offset', () {
    late Directory tempDir;
    late _FakeGateway gateway;
    late _FakeBridge bridge;
    late LyricsFontService fontService;
    late FlumusicController controller;

    setUp(() async {
      tempDir = await Directory.systemTemp.createTemp('flumusic_m7b_ctrl_');
      gateway = _FakeGateway()..persistedOffsetMs = 150;
      bridge = _FakeBridge(appDataDir: tempDir.path);
      fontService = LyricsFontService(
        storageDirectory: tempDir,
        httpBytesFetcher: (_) async =>
            throw StateError('Should never download automatically'),
        fontRegistrar: (_, __) async {},
      );
      controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        lyricsFontService: fontService,
        metadataDebounce: Duration.zero,
      );
      await controller.initialize();
    });

    tearDown(() async {
      controller.dispose();
      fontService.dispose();
      await gateway.dispose();
      await bridge.dispose();
      if (await tempDir.exists()) {
        await tempDir.delete(recursive: true);
      }
    });

    test('maps enhanced, synced, plain, and none payloads properly', () async {
      final Track track = _track('t-kinds', durationMs: 205400);

      gateway.nextPayload = LyricsPayload(
        kind: LyricsKind.enhanced,
        source: LyricsSource.lrclib,
        lines: <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            endMs: BigInt.from(3000),
            text: '<00:01.00>Hola <00:02.00>mundo',
          ),
        ],
      );
      gateway.emitPlayback(_playbackState(track: track));
      await Future<void>.delayed(Duration.zero);
      expect(controller.lyricsState, FlumusicViewState.active);
      expect(controller.lyricsKind, LyricsKind.enhanced);
      expect(gateway.fetchLyricsCalls.last.$1, 't-kinds');
      expect(gateway.fetchLyricsCalls.last.$4, BigInt.from(205));

      gateway.nextPayload = LyricsPayload(
        kind: LyricsKind.synced,
        source: LyricsSource.lrclib,
        lines: <LyricsLine>[
          LyricsLine(startMs: BigInt.from(2000), text: 'Línea sincronizada'),
        ],
      );
      await controller.loadLyricsForCurrentTrack(forceRefresh: true);
      expect(controller.lyricsState, FlumusicViewState.active);
      expect(controller.lyricsKind, LyricsKind.synced);

      gateway.nextPayload = LyricsPayload(
        kind: LyricsKind.plain,
        source: LyricsSource.lrclib,
        lines: <LyricsLine>[
          LyricsLine(startMs: BigInt.zero, text: 'Verso en texto plano'),
        ],
      );
      await controller.loadLyricsForCurrentTrack(forceRefresh: true);
      expect(controller.lyricsState, FlumusicViewState.active);
      expect(controller.lyricsKind, LyricsKind.plain);

      gateway.nextPayload = const LyricsPayload(
        kind: LyricsKind.none,
        source: LyricsSource.none,
        lines: <LyricsLine>[],
      );
      await controller.loadLyricsForCurrentTrack(forceRefresh: true);
      expect(controller.lyricsState, FlumusicViewState.empty);
      expect(controller.lyricsKind, LyricsKind.none);
    });

    test('loads, adjusts, clamps, and resets lyricsOffsetMs', () async {
      expect(controller.lyricsOffsetMs, 150);

      await controller.adjustLyricsOffsetMs(100);
      expect(controller.lyricsOffsetMs, 250);

      await controller.setLyricsOffsetMs(2200);
      expect(controller.lyricsOffsetMs, 1500);

      await controller.setLyricsOffsetMs(-3000);
      expect(controller.lyricsOffsetMs, -1500);

      await controller.resetLyricsOffsetMs();
      expect(controller.lyricsOffsetMs, 0);
    });
  });

  group('SyncedLyricsScreen M7-B offset, plain mode, and font isolation', () {
    testWidgets(
      'applies positive and negative lyricsOffsetMs to active line and enhanced words',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(startMs: BigInt.zero, text: 'Primera línea'),
          LyricsLine(startMs: BigInt.from(5000), text: 'Segunda línea'),
          LyricsLine(startMs: BigInt.from(10000), text: 'Tercera línea'),
        ];

        // Raw pos 4800ms + offset +400ms => 5200ms => line 2 active (opacity 1.0).
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track('off-1'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(4800),
              lyricsOffsetMs: 400,
              playbackStatus: PlaybackStatus.paused,
              isPowerSaveMode: true,
            ),
          ),
        );

        Opacity lineOpacity(String text) {
          return tester.widget<Opacity>(
            find.ancestor(
              of: find.text(text),
              matching: find.byType(Opacity),
            ).first,
          );
        }

        expect(lineOpacity('Segunda línea').opacity, 1.0);
        expect(lineOpacity('Primera línea').opacity, 0.52);

        // Negative offset: 4800ms - 500ms => 4300ms => line 1 active.
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track('off-1'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(4800),
              lyricsOffsetMs: -500,
              playbackStatus: PlaybackStatus.paused,
              isPowerSaveMode: true,
            ),
          ),
        );
        expect(lineOpacity('Primera línea').opacity, 1.0);
        expect(lineOpacity('Segunda línea').opacity, 0.52);

        // Enhanced word-level highlight shifts with offset.
        final List<LyricsLine> enhanced = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            endMs: BigInt.from(4000),
            text: '<00:01.00>Luz <00:02.00>nueva <00:03.00>hoy<00:04.00>',
          ),
        ];
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track('off-2'),
              lines: enhanced,
              lyricsKind: LyricsKind.enhanced,
              positionMs: BigInt.from(1800),
              lyricsOffsetMs: 300, // effective 2100ms: "Luz " done, "hoy" upcoming
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_shader_mask_0')),
          findsOneWidget,
        );
        final List<ParsedLyricWord> parsedEnhanced =
            resolveEnhancedWords(enhanced.first)!;
        // 'Luz ' (4) + 'nueva ' (6) + 'hoy' (3) = 13 chars.
        // At 1800ms + 300ms offset = 2100ms -> 4 + 0.1 * 6 = 4.6 / 13.
        expect(
          computeEnhancedLineProgress(parsedEnhanced, 1800 + 300),
          closeTo(4.6 / 13.0, 0.001),
        );
        expect(
          computeEnhancedLineProgress(parsedEnhanced, 1800 - 300),
          closeTo(2.0 / 13.0, 0.001),
        );
      },
    );

    testWidgets('supports seek on tap in synced mode',
        (WidgetTester tester) async {
      LyricsLine? tapped;
      final List<LyricsLine> lines = <LyricsLine>[
        LyricsLine(startMs: BigInt.zero, text: 'Inicio'),
        LyricsLine(startMs: BigInt.from(8000), text: 'Estribillo'),
      ];

      await tester.pumpWidget(
        _wrapWithApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _track('tap-1'),
            lines: lines,
            lyricsKind: LyricsKind.synced,
            positionMs: BigInt.zero,
            onLineTap: (LyricsLine line) => tapped = line,
          ),
        ),
      );

      await tester.tap(find.text('Estribillo'));
      await tester.pump();
      expect(tapped?.text, 'Estribillo');
      expect(tapped?.startMs, BigInt.from(8000));
    });

    testWidgets(
      'renders clean plain reading mode without onLineTap or spotlight',
      (WidgetTester tester) async {
        bool tapped = false;
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(startMs: BigInt.zero, text: 'Verso uno sin tiempo'),
          LyricsLine(startMs: BigInt.zero, text: 'Verso dos sin tiempo'),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track('plain-1'),
              lines: lines,
              lyricsKind: LyricsKind.plain,
              playbackStatus: PlaybackStatus.playing,
              lyricsFontFamily: 'flumusic_lyrics_lora',
              lyricsFontScale: 1.25,
              onLineTap: (_) => tapped = true,
            ),
          ),
        );

        expect(find.text('Texto plano · Sin sincronización'), findsOneWidget);
        expect(find.byType(ShaderMask), findsOneWidget);
        expect(
          find.descendant(
            of: find.byType(ListView),
            matching: find.byType(InkWell),
          ),
          findsNothing,
        );
        expect(find.byType(AnimatedOpacity), findsNothing);

        await tester.tap(find.text('Verso uno sin tiempo'));
        await tester.pump();
        expect(tapped, isFalse);

        final Text verse = tester.widget<Text>(find.text('Verso uno sin tiempo'));
        expect(verse.style?.fontFamily, 'flumusic_lyrics_lora');
        expect(verse.style?.fontSize, closeTo(25.0, 0.01));

        final Text note =
            tester.widget<Text>(find.text('Texto plano · Sin sincronización'));
        expect(note.style?.fontFamily, isNot('flumusic_lyrics_lora'));
      },
    );

    testWidgets(
      'applies lyricsFontFamily and lyricsFontScale only to lyric verses',
      (WidgetTester tester) async {
        bool openedAppearance = false;
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(startMs: BigInt.zero, text: 'Canción de otoño'),
          LyricsLine(startMs: BigInt.from(5000), text: 'Señales de luz'),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track('font-1', title: 'Título UI', artist: 'Artista UI'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              source: LyricsSource.lrclib,
              positionMs: BigInt.zero,
              lyricsFontFamily: 'flumusic_lyrics_inter',
              lyricsFontScale: 1.2,
              onOpenAppearance: () => openedAppearance = true,
            ),
          ),
        );

        final Text activeVerse = tester.widget<Text>(find.text('Canción de otoño'));
        expect(activeVerse.style?.fontFamily, 'flumusic_lyrics_inter');
        expect(activeVerse.style?.fontSize, closeTo(28.0 * 1.2, 0.01));

        final Text headerTitle = tester.widget<Text>(find.text('Título UI'));
        expect(headerTitle.style?.fontFamily, FlumusicTypography.bodyFontFamily);
        final Text attribution =
            tester.widget<Text>(find.text('Letras · LRCLIB'));
        expect(attribution.style?.fontFamily, FlumusicTypography.bodyFontFamily);

        await tester.tap(find.byTooltip('Apariencia de letras'));
        await tester.pump();
        expect(openedAppearance, isTrue);
      },
    );
  });

  group('LyricsFontService and LyricsAppearanceSheet', () {
    late Directory tempDir;

    setUp(() async {
      tempDir = await Directory.systemTemp.createTemp('flumusic_m7b_fonts_');
    });

    tearDown(() async {
      if (await tempDir.exists()) {
        await tempDir.delete(recursive: true);
      }
    });

    test('has 5 curated SIL OFL fonts and performs zero automatic downloads',
        () async {
      int fetchCount = 0;
      final LyricsFontService service = LyricsFontService(
        storageDirectory: tempDir,
        httpBytesFetcher: (_) async {
          fetchCount++;
          return _fakeTtfBytes();
        },
        fontRegistrar: (_, __) async {},
      );
      addTearDown(service.dispose);

      expect(service.catalog.length, 5);
      for (final CatalogLyricsFont font in service.catalog) {
        expect(font.license, 'SIL OFL 1.1');
      }

      await service.initialize();
      expect(fetchCount, 0);
      expect(service.activeFontFamily, isNull);
    });

    test(
      'downloads catalog font, registers it, persists offline, and reverts on delete',
      () async {
        final List<String> registeredFamilies = <String>[];
        final List<Uri> fetchedUrls = <Uri>[];

        final LyricsFontService service = LyricsFontService(
          storageDirectory: tempDir,
          httpBytesFetcher: (Uri url) async {
            fetchedUrls.add(url);
            return _fakeTtfBytes(seed: 7);
          },
          fontRegistrar: (String family, List<Uint8List> bytes) async {
            registeredFamilies.add(family);
            expect(bytes, isNotEmpty);
          },
        );

        await service.initialize();
        await service.downloadCatalogFont('lora');

        expect(fetchedUrls, isNotEmpty);
        expect(service.isCatalogFontDownloaded('lora'), isTrue);
        expect(service.activeFontFamily, 'flumusic_lyrics_lora');
        expect(registeredFamilies, <String>['flumusic_lyrics_lora']);

        await service.setFontScale(1.3);
        service.dispose();

        // Re-initialize offline with a throwing fetcher.
        final List<String> offlineRegistered = <String>[];
        final LyricsFontService offlineService = LyricsFontService(
          storageDirectory: tempDir,
          httpBytesFetcher: (_) async =>
              throw StateError('Network must not be called offline'),
          fontRegistrar: (String family, List<Uint8List> _) async {
            offlineRegistered.add(family);
          },
        );
        addTearDown(offlineService.dispose);

        await offlineService.initialize();
        expect(offlineService.isCatalogFontDownloaded('lora'), isTrue);
        expect(offlineService.activeFontFamily, 'flumusic_lyrics_lora');
        expect(offlineService.fontScale, closeTo(1.3, 0.001));
        expect(offlineRegistered, <String>['flumusic_lyrics_lora']);

        // Delete active font -> reverts to default.
        await offlineService.deleteCatalogFont('lora');
        expect(offlineService.isCatalogFontDownloaded('lora'), isFalse);
        expect(offlineService.activeFontFamily, isNull);
      },
    );

    test(
      'imports valid TTF/OTF fonts, rejects invalid magic bytes, and deletes cleanly',
      () async {
        final List<String> registered = <String>[];
        final LyricsFontService service = LyricsFontService(
          storageDirectory: tempDir,
          fontRegistrar: (String family, List<Uint8List> _) async {
            registered.add(family);
          },
        );
        addTearDown(service.dispose);
        await service.initialize();

        // Reject invalid bytes.
        await expectLater(
          service.importFontBytes(
            name: 'Corrupt.ttf',
            bytes: Uint8List.fromList(<int>[0x12, 0x34, 0x56, 0x78]),
          ),
          throwsA(isA<FormatException>()),
        );

        final File invalidFile = File('${tempDir.path}/bad.ttf');
        await invalidFile.writeAsBytes(<int>[0xDE, 0xAD, 0xBE, 0xEF]);
        expect(
          await service.importFontFromFile(
            name: 'bad.ttf',
            path: invalidFile.path,
          ),
          isNull,
        );

        // Import valid OTF via bytes.
        final ImportedLyricsFont importedOtf = await service.importFontBytes(
          name: 'MiFuente.otf',
          bytes: _fakeOtfBytes(),
        );
        expect(importedOtf.extension, 'otf');
        expect(service.activeFontFamily, importedOtf.familyName);
        expect(registered, contains(importedOtf.familyName));

        // Import valid TTF via file.
        final File goodFile = File('${tempDir.path}/CustomLyrics.ttf');
        await goodFile.writeAsBytes(_fakeTtfBytes(seed: 11));
        final ImportedLyricsFont? importedTtf =
            await service.importFontFromFile(
          name: 'CustomLyrics.ttf',
          path: goodFile.path,
        );
        expect(importedTtf, isNotNull);
        expect(importedTtf!.extension, 'ttf');
        expect(service.activeFontFamily, importedTtf.familyName);

        // Delete active imported font -> reverts to default.
        await service.deleteImportedFont(importedTtf.id);
        expect(service.activeFontFamily, isNull);
        expect(service.importedFonts.length, 1);
      },
    );

    testWidgets(
      'LyricsAppearanceSheet wires offset buttons, scale slider, download, and import',
      (WidgetTester tester) async {
        final LyricsFontService service = LyricsFontService(
          storageDirectory: tempDir,
          httpBytesFetcher: (_) async => _fakeTtfBytes(),
          fontRegistrar: (_, __) async {},
        );
        addTearDown(service.dispose);
        await service.initialize();

        int currentOffset = 0;
        int importCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            Scaffold(
              body: StatefulBuilder(
                builder: (BuildContext context, StateSetter setState) {
                  return LyricsAppearanceSheet(
                    fontService: service,
                    lyricsOffsetMs: currentOffset,
                    onOffsetChanged: (int next) {
                      setState(() {
                        currentOffset = next;
                      });
                    },
                    onResetOffset: () {
                      setState(() {
                        currentOffset = 0;
                      });
                    },
                    onImportFont: () async {
                      importCalls++;
                      return null;
                    },
                  );
                },
              ),
            ),
          ),
        );

        expect(find.text('0 ms'), findsOneWidget);
        expect(find.text('100%'), findsOneWidget);
        expect(find.text('Predeterminada'), findsOneWidget);
        expect(find.text('Inter'), findsOneWidget);
        expect(find.text('SIL OFL'), findsWidgets);
        // The font selector is inside a bounded scrollable ListView.
        expect(
          find.descendant(
            of: find.byType(ListView),
            matching: find.byKey(const ValueKey<String>('lyrics_font_default')),
          ),
          findsOneWidget,
        );

        await tester.tap(find.byKey(const ValueKey<String>('lyrics_offset_plus_100')));
        await tester.pump();
        expect(currentOffset, 100);
        expect(find.text('+100 ms'), findsNWidgets(2)); // button + readout

        await tester.tap(find.byKey(const ValueKey<String>('lyrics_offset_minus_100')));
        await tester.pump();
        expect(currentOffset, 0);

        await tester.tap(find.byKey(const ValueKey<String>('lyrics_offset_minus_100')));
        await tester.pump();
        expect(currentOffset, -100);

        await tester.tap(find.byKey(const ValueKey<String>('lyrics_offset_reset')));
        await tester.pump();
        expect(currentOffset, 0);

        // Adjust text scale slider toward maximum.
        final Finder scaleSlider =
            find.byKey(const ValueKey<String>('lyrics_scale_slider'));
        await tester.drag(scaleSlider, const Offset(300, 0));
        await tester.pumpAndSettle();
        expect(service.fontScale, greaterThan(1.0));

        // Download Inter from catalog.
        final Finder downloadInter =
            find.byKey(const ValueKey<String>('lyrics_font_download_inter'));
        await tester.ensureVisible(downloadInter);
        await tester.tap(downloadInter);
        await tester.pumpAndSettle();
        expect(service.isCatalogFontDownloaded('inter'), isTrue);
        expect(find.text('Activa'), findsOneWidget);

        // Import font button.
        final Finder importButton =
            find.byKey(const ValueKey<String>('lyrics_import_font_button'));
        await tester.ensureVisible(importButton);
        await tester.tap(importButton);
        await tester.pump();
        expect(importCalls, 1);
      },
    );

    testWidgets('SettingsScreen opens lyrics appearance entry in Apariencia',
        (WidgetTester tester) async {
      bool opened = false;
      await tester.pumpWidget(
        _wrapWithApp(
          SettingsScreen(
            lyricsAppearanceSubtitle: 'Offset +200 ms · Fuente Lora',
            onOpenLyricsAppearance: () => opened = true,
          ),
        ),
      );

      final Finder entry = find.text('Apariencia de letras');
      await tester.scrollUntilVisible(
        entry,
        200.0,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.ensureVisible(entry);
      await tester.pumpAndSettle();
      expect(entry, findsOneWidget);
      expect(find.text('Offset +200 ms · Fuente Lora'), findsOneWidget);

      await tester.tap(entry);
      await tester.pump();
      expect(opened, isTrue);
    });
  });
}
