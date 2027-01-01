import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/home_screen.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/dynamic_artwork_background.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/player_controls.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

/// Valid 1x1 transparent PNG bytes for deterministic offline image provider tests.
final Uint8List _k1x1PngBytes = Uint8List.fromList(<int>[
  0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A,
  0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
  0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
  0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
  0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41,
  0x54, 0x78, 0x9C, 0x63, 0x60, 0x60, 0xF8, 0x0F,
  0x00, 0x01, 0x04, 0x01, 0x00, 0xA8, 0x93, 0x3E,
  0xD0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
  0x44, 0xAE, 0x42, 0x60, 0x82,
]);

Track _track({
  required String id,
  required String title,
  String artist = 'Artist',
  String? album = 'Album',
  int durationMs = 210000,
  String? artworkUrl,
}) =>
    Track(
      id: TrackId(provider: ProviderId.youTube, externalId: id),
      title: title,
      artist: artist,
      album: album,
      durationMs: BigInt.from(durationMs),
      artworkUrl: artworkUrl,
      explicit: false,
    );

PlaybackState _playback({
  Track? track,
  PlaybackStatus status = PlaybackStatus.playing,
  int positionMs = 45000,
  int durationMs = 210000,
}) =>
    PlaybackState(
      status: status,
      currentTrack: track ?? _track(id: 'np-1', title: 'Midnight Glass'),
      positionMs: BigInt.from(positionMs),
      bufferedMs: BigInt.from(durationMs),
      durationMs: BigInt.from(durationMs),
      queueIndex: BigInt.zero,
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      audioFocusDucked: false,
      outputLatencyMs: 0,
      activeCodec: AudioCodec.opus,
      activeQuality: AudioQuality.high,
    );

Widget _wrapApp(Widget child, {bool withScaffold = true}) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: withScaffold ? Scaffold(body: child) : child,
  );
}

class _FakeBridge implements PlatformMediaBridge {
  final StreamController<PlatformMediaEvent> _events =
      StreamController<PlatformMediaEvent>.broadcast();

  @override
  Stream<PlatformMediaEvent> get events => _events.stream;

  @override
  Future<String?> getAppDataDir() async => null;

  @override
  Future<String> getAppIcon() async => 'vinyl';

  @override
  Future<bool> isPowerSaveMode() async => false;

  @override
  Future<PickedFontFile?> pickFontFile() async => null;

  @override
  Future<bool> setAppIcon(String iconKey) async => true;

  @override
  Future<void> updatePlaybackProjection(
    PlaybackState state, {
    bool manageAudioFocus = true,
  }) async {}

  @override
  Future<bool> requestAudioFocus() async => true;

  @override
  Future<void> abandonAudioFocus() async {}

  @override
  Future<void> stopPlaybackService() async {}

  Future<void> dispose() => _events.close();
}

class _FakeGateway implements FlumusicGateway {
  final StreamController<PlaybackState> _playbackController =
      StreamController<PlaybackState>.broadcast();

  List<Track> recentHistoryToReturn = <Track>[];
  List<Track>? lastPlayedTracks;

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

  Future<void> dispose() => _playbackController.close();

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
  Future<AlbumDetail> fetchAlbumDetail({required String browseId}) async =>
      throw UnimplementedError();

  @override
  Future<ArtistDetail> fetchArtistDetail({
    required String artistName,
    String? browseId,
  }) async =>
      throw UnimplementedError();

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
    String? album,
  }) async =>
      const LyricsPayload(
        kind: LyricsKind.none,
        source: LyricsSource.none,
        lines: <LyricsLine>[],
      );

  @override
  Future<int> getLyricsOffsetMs() async => 0;

  @override
  Future<int> setLyricsOffsetMs({required int offsetMs}) async => offsetMs;

  @override
  Future<String?> resolveTrackArtwork({required Track track}) async => null;

  @override
  Future<PlaylistImportReport> importPlaylistFromUrl({
    required String url,
  }) async =>
      throw UnimplementedError();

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
      recentHistoryToReturn.take(limit).toList(growable: false);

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
  Future<PlaybackState> playTrack({required Track track}) async => state;

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    lastPlayedTracks = tracks;
    return state;
  }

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
  Future<PlaybackState> updateOutputLatencyMs({required int latencyMs}) async =>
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
  Stream<PlaybackState> subscribePlaybackState() => _playbackController.stream;
}

void main() {
  group('M9-A Bloque 2: Recently Played deduplicado y compacto', () {
    test('deduplicateRecentTracks conserva solo la entrada más reciente por pista',
        () {
      final Track aLatest = _track(id: 'vid-a', title: 'Track A (Latest)');
      final Track b = _track(id: 'vid-b', title: 'Track B');
      final Track aOlder = _track(id: 'vid-a', title: 'Track A (Older)');
      final Track c = _track(id: 'vid-c', title: 'Track C');

      final List<Track> result = deduplicateRecentTracks(<Track>[
        aLatest,
        b,
        aOlder,
        c,
        b,
      ]);

      expect(result.map((Track t) => t.id.externalId).toList(), <String>[
        'vid-a',
        'vid-b',
        'vid-c',
      ]);
      expect(result.first.title, 'Track A (Latest)');
    });

    testWidgets(
      'HomeScreen deduplica Recently Played en columnas compactas y expone botón Reproducir todo',
      (WidgetTester tester) async {
        List<Track>? playedAll;
        Track? tappedTrack;

        final List<Track> inputWithDuplicates = <Track>[
          _track(id: 'v1', title: 'Song One', artist: 'Artist 1', album: 'LP 1'),
          _track(id: 'v2', title: 'Song Two', artist: 'Artist 2', album: 'LP 2'),
          _track(id: 'v1', title: 'Song One', artist: 'Artist 1', album: 'LP 1'),
          _track(id: 'v3', title: 'Song Three', artist: 'Artist 3', album: 'LP 3'),
          _track(id: 'v4', title: 'Song Four', artist: 'Artist 4', album: 'LP 4'),
          _track(id: 'v5', title: 'Song Five', artist: 'Artist 5', album: 'LP 5'),
        ];

        await tester.pumpWidget(
          _wrapApp(
            HomeScreen(
              state: FlumusicViewState.active,
              recentlyPlayed: inputWithDuplicates,
              onTrackTap: (Track t) => tappedTrack = t,
              onPlayAllRecentlyPlayed: (List<Track> tracks) =>
                  playedAll = tracks,
            ),
          ),
        );

        expect(find.text('Recently Played'), findsOneWidget);
        expect(find.text('Reproducir todo'), findsOneWidget);
        // Deduplicated: Song One appears once, not twice.
        expect(find.text('Song One'), findsOneWidget);
        expect(find.text('Song Two'), findsOneWidget);
        expect(find.text('Song Three'), findsOneWidget);
        expect(find.text('Song Four'), findsOneWidget);
        // Brief metadata shown alongside artist.
        expect(find.text('Artist 1 · LP 1'), findsOneWidget);
        expect(find.byType(BackdropFilter), findsNothing);

        await tester.tap(
          find.byKey(const ValueKey<String>('home_recently_played_play_all')),
        );
        await tester.pump();

        expect(playedAll, isNotNull);
        expect(
          playedAll!.map((Track t) => t.id.externalId).toList(),
          <String>['v1', 'v2', 'v3', 'v4', 'v5'],
        );

        await tester.tap(find.text('Song Two'));
        await tester.pump();
        expect(tappedTrack?.id.externalId, 'v2');
      },
    );

    test('FlumusicController deduplica recentHistory al cargar biblioteca',
        () async {
      final _FakeGateway gateway = _FakeGateway()
        ..recentHistoryToReturn = <Track>[
          _track(id: 'd1', title: 'First'),
          _track(id: 'd2', title: 'Second'),
          _track(id: 'd1', title: 'First Older'),
        ];
      final _FakeBridge bridge = _FakeBridge();
      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });

      await controller.initialize();
      expect(
        controller.recentHistory.map((Track t) => t.id.externalId).toList(),
        <String>['d1', 'd2'],
      );
    });
  });

  group('M9-A Bloque 3: Limpieza de Search y visibilidad condicional de filtros',
      () {
    testWidgets(
      'oculta lupa central y chips de filtro cuando barra vacía, y muestra chips al escribir o con resultados',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapApp(
            const SearchScreen(state: FlumusicViewState.empty),
          ),
        );

        // No center magnifying glass empty state copy.
        expect(find.text('Search Flumusic'), findsNothing);
        expect(
          find.text('Find tracks, artists, and albums across your providers.'),
          findsNothing,
        );
        // Directly displays genres section.
        expect(find.text('Géneros y estados de ánimo'), findsOneWidget);
        expect(
          find.byKey(const ValueKey<String>('search_genres_grid')),
          findsOneWidget,
        );
        // Filter chips hidden while bar is empty.
        expect(
          find.byKey(const ValueKey<String>('search_filter_row')),
          findsNothing,
        );
        expect(find.text('Todo'), findsNothing);
        expect(find.text('Canciones'), findsNothing);
        expect(find.text('Artistas'), findsNothing);
        expect(find.text('Álbumes'), findsNothing);

        // Enter text -> filter chips appear.
        await tester.enterText(find.byType(TextField), 'daft punk');
        await tester.pump();

        expect(
          find.byKey(const ValueKey<String>('search_filter_row')),
          findsOneWidget,
        );
        expect(find.text('Todo'), findsOneWidget);
        expect(find.text('Canciones'), findsOneWidget);
        expect(find.text('Artistas'), findsOneWidget);
        expect(find.text('Álbumes'), findsOneWidget);

        // Clear text -> filter chips disappear and genres return directly.
        await tester.tap(find.byIcon(CupertinoIcons.xmark));
        await tester.pump();

        expect(
          find.byKey(const ValueKey<String>('search_filter_row')),
          findsNothing,
        );
        expect(find.text('Géneros y estados de ánimo'), findsOneWidget);
      },
    );
  });

  group('M9-A Bloque 4: Fondo dinámico en letras, controles vivos y Liquid Glass',
      () {
    testWidgets(
      'DynamicArtworkBackground usa textura 48x48 en RepaintBoundary, velo oscuro, sin BackdropFilter y pausa al pausar o desactivar',
      (WidgetTester tester) async {
        final MemoryImage memImage = MemoryImage(_k1x1PngBytes);

        // 1. Dynamic + playing: ticker active, 48x48 ResizeImage, RepaintBoundary, veil, zero BackdropFilter.
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'dyn-1', title: 'Aurora'),
              lines: <LyricsLine>[
                LyricsLine(startMs: BigInt.zero, text: 'Shining light'),
              ],
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(500),
              playbackStatus: PlaybackStatus.playing,
              ambientPalette: AlbumPalette.fallback,
              dynamicBackgroundEnabled: true,
              backgroundImageProvider: memImage,
            ),
            withScaffold: false,
          ),
        );
        await tester.pump(const Duration(milliseconds: 50));

        expect(find.byType(BackdropFilter), findsNothing);
        expect(find.byType(ImageFiltered), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('dynamic_artwork_background_active')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('dynamic_artwork_repaint_boundary')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('dynamic_artwork_veil')),
          findsOneWidget,
        );

        final Iterable<Image> bgImages = tester
            .widgetList<Image>(
              find.descendant(
                of: find.byKey(
                  const ValueKey<String>('dynamic_artwork_repaint_boundary'),
                ),
                matching: find.byType(Image),
              ),
            );
        expect(bgImages.length, 3);
        for (final Image img in bgImages) {
          expect(img.image, isA<ResizeImage>());
          final ResizeImage resized = img.image as ResizeImage;
          expect(resized.width, kDynamicArtworkCacheExtent);
          expect(resized.height, kDynamicArtworkCacheExtent);
        }

        // Capture transform matrix while playing and verify it rotates over time.
        Matrix4 readFirstLayerTransform() {
          final Iterable<Transform> transforms = tester.widgetList<Transform>(
            find.descendant(
              of: find.byKey(
                const ValueKey<String>('dynamic_artwork_repaint_boundary'),
              ),
              matching: find.byType(Transform),
            ),
          );
          // Second Transform is the rotateZ+scale transform (first is translate).
          return transforms.elementAt(1).transform;
        }

        final Matrix4 playingT0 = readFirstLayerTransform();
        await tester.pump(const Duration(seconds: 2));
        final Matrix4 playingT1 = readFirstLayerTransform();
        expect(playingT1, isNot(equals(playingT0)));

        // 2. Paused: animation pauses (transform freezes cleanly).
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'dyn-1', title: 'Aurora'),
              lines: <LyricsLine>[
                LyricsLine(startMs: BigInt.zero, text: 'Shining light'),
              ],
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(2500),
              playbackStatus: PlaybackStatus.paused,
              ambientPalette: AlbumPalette.fallback,
              dynamicBackgroundEnabled: true,
              backgroundImageProvider: memImage,
            ),
            withScaffold: false,
          ),
        );
        await tester.pump();
        final Matrix4 pausedT0 = readFirstLayerTransform();
        await tester.pump(const Duration(seconds: 2));
        final Matrix4 pausedT1 = readFirstLayerTransform();
        expect(pausedT1, equals(pausedT0));

        // 3. Static mode (toggle Estático): switches cleanly to static background.
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'dyn-1', title: 'Aurora'),
              lines: <LyricsLine>[
                LyricsLine(startMs: BigInt.zero, text: 'Shining light'),
              ],
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(2500),
              playbackStatus: PlaybackStatus.paused,
              ambientPalette: AlbumPalette.fallback,
              dynamicBackgroundEnabled: false,
              backgroundImageProvider: memImage,
            ),
            withScaffold: false,
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('dynamic_artwork_background_static')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('dynamic_artwork_background_active')),
          findsNothing,
        );
      },
    );

    testWidgets(
      'SettingsScreen expone selector de Estilo visual (Normal / Liquid Glass) y Fondo de reproductor y letras (Cuadrado / Rotativo)',
      (WidgetTester tester) async {
        final List<FlumusicVisualStyle> styles = <FlumusicVisualStyle>[];
        final List<bool> dynamicBgValues = <bool>[];

        await tester.pumpWidget(
          _wrapApp(
            SettingsScreen(
              state: FlumusicViewState.active,
              initialVisualStyle: FlumusicVisualStyle.liquidGlass,
              initialDynamicLyricsBackground: true,
              onVisualStyleChanged: styles.add,
              onDynamicLyricsBackgroundChanged: dynamicBgValues.add,
            ),
            withScaffold: false,
          ),
        );

        final Finder visualRow = find.byKey(
          const ValueKey<String>('settings_visual_style_row'),
        );
        await tester.scrollUntilVisible(visualRow, 200.0);
        await tester.ensureVisible(visualRow);
        await tester.pumpAndSettle();

        expect(find.text('Estilo visual'), findsOneWidget);
        await tester.tap(visualRow);
        await tester.pumpAndSettle();

        expect(find.text('Liquid Glass (Beta)'), findsWidgets);
        expect(find.text('Normal'), findsOneWidget);

        await tester.tap(
          find.byKey(const ValueKey<String>('settings_visual_style_normal')),
        );
        await tester.pumpAndSettle();

        final Finder lyricsBgRow = find.byKey(
          const ValueKey<String>('settings_lyrics_bg_row'),
        );
        await tester.scrollUntilVisible(lyricsBgRow, 200.0);
        await tester.ensureVisible(lyricsBgRow);
        await tester.pumpAndSettle();
        await tester.tap(lyricsBgRow);
        await tester.pumpAndSettle();

        await tester.tap(
          find.byKey(const ValueKey<String>('settings_player_bg_square')),
        );
        await tester.pumpAndSettle();

        expect(styles, <FlumusicVisualStyle>[FlumusicVisualStyle.normal]);
        expect(dynamicBgValues, <bool>[false]);
      },
    );

    test('VisualPreferencesService persiste Estilo visual y Fondo de reproductor y letras en disco',
        () async {
      final Directory tempDir = Directory.systemTemp.createTempSync(
        'flumusic_visual_prefs_',
      );
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final VisualPreferencesService service1 = VisualPreferencesService(
        storageDirectory: tempDir,
      );
      await service1.initialize();
      expect(service1.visualStyle, FlumusicVisualStyle.normal);
      expect(service1.playerBackgroundStyle, PlayerBackgroundStyle.square);
      expect(service1.dynamicLyricsBackground, isFalse);

      await service1.setVisualStyle(FlumusicVisualStyle.liquidGlass);
      await service1.setPlayerBackgroundStyle(PlayerBackgroundStyle.rotating);
      service1.dispose();

      final VisualPreferencesService service2 = VisualPreferencesService(
        storageDirectory: tempDir,
      );
      addTearDown(service2.dispose);
      await service2.initialize();

      expect(service2.visualStyle, FlumusicVisualStyle.liquidGlass);
      expect(service2.playerBackgroundStyle, PlayerBackgroundStyle.rotating);
      expect(service2.dynamicLyricsBackground, isTrue);
    });

    testWidgets(
      'GlassSurface aplica superficie tonal limpia en contenido (none) y bisel óptico en flotantes (regular) sin BackdropFilter en listas',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.none,
                child: Text('Content Card'),
              ),
            ),
          ),
        );

        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsNothing,
        );

        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.regular,
                child: Text('Floating Bar'),
              ),
            ),
          ),
        );

        expect(find.byType(BackdropFilter), findsOneWidget);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsOneWidget,
        );

        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.normal,
              child: GlassSurface(
                useBlur: false,
                child: Text('Solid Card'),
              ),
            ),
          ),
        );

        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsNothing,
        );
        final Container container = tester.widget<Container>(
          find
              .descendant(
                of: find.byType(GlassSurface),
                matching: find.byType(Container),
              )
              .first,
        );
        final BoxDecoration decoration = container.decoration! as BoxDecoration;
        expect(decoration.gradient, isNull);
        expect(decoration.color, isNotNull);
      },
    );

    testWidgets(
      'NowPlayingScreen, SyncedLyricsScreen y MiniPlayer muestran Play/Pause sin círculo e iconos Cupertino consistentes',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapApp(
            FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: NowPlayingScreen(
                playbackState: _playback(status: PlaybackStatus.playing),
                lyrics: <LyricsLine>[
                  LyricsLine(startMs: BigInt.zero, text: 'Line'),
                ],
                lyricsKind: LyricsKind.synced,
                lyricsState: FlumusicViewState.active,
                ambientPalette: AlbumPalette.fallback,
                onPlayPause: () {},
                onNextTrack: () {},
                onPreviousTrack: () {},
                onToggleShuffle: () {},
                onCycleRepeat: () {},
                onSwitchMediaMode: (_) {},
              ),
            ),
            withScaffold: false,
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(BackdropFilter), findsWidgets);
        expect(find.byIcon(FlumusicTransportIcons.previous), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.next), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.pause), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.lyrics), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.queue), findsOneWidget);

        final Finder npPlayPause = find.byKey(
          const ValueKey<String>('now_playing_play_pause_button'),
        );
        expect(npPlayPause, findsOneWidget);
        // No circular container around Play/Pause.
        expect(
          find.descendant(of: npPlayPause, matching: find.byType(Container)),
          findsNothing,
        );
        expect(
          find.byKey(const ValueKey<String>('now_playing_lyrics_bubble_button')),
          findsOneWidget,
        );
        expect(find.byType(LivelyPressButton), findsWidgets);

        // MiniPlayer: circle-free Play/Pause glyph + consistent Cupertino icon.
        await tester.pumpWidget(
          _wrapApp(
            FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: MiniPlayer(
                playbackState: _playback(status: PlaybackStatus.playing),
                ambientPalette: AlbumPalette.fallback,
                onPlayPause: () {},
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(BackdropFilter), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.pause), findsOneWidget);
        final Finder miniPlayPause = find.byKey(
          const ValueKey<String>('mini_player_play_pause_button'),
        );
        expect(miniPlayPause, findsOneWidget);
        expect(
          find.descendant(of: miniPlayPause, matching: find.byType(Container)),
          findsNothing,
        );
        expect(find.byType(LivelyPressButton), findsOneWidget);
        expect(find.byType(LivelyPlayPauseIcon), findsOneWidget);

        // SyncedLyricsScreen with onPlayPause: circle-free Play/Pause glyph.
        int lyricsPlayPauseTaps = 0;
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'ly-pp', title: 'Clean Glyph'),
              lines: <LyricsLine>[
                LyricsLine(startMs: BigInt.zero, text: 'Verse one'),
              ],
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.zero,
              playbackStatus: PlaybackStatus.paused,
              ambientPalette: AlbumPalette.fallback,
              onPlayPause: () => lyricsPlayPauseTaps++,
            ),
            withScaffold: false,
          ),
        );
        await tester.pumpAndSettle();

        final Finder lyricsPlayPause = find.byKey(
          const ValueKey<String>('lyrics_play_pause_button'),
        );
        expect(lyricsPlayPause, findsOneWidget);
        expect(
          find.descendant(
            of: lyricsPlayPause,
            matching: find.byType(Container),
          ),
          findsNothing,
        );
        expect(find.byIcon(FlumusicTransportIcons.play), findsOneWidget);
        await tester.tap(lyricsPlayPause);
        await tester.pump();
        expect(lyricsPlayPauseTaps, 1);
      },
    );

    testWidgets(
      'AppShell propaga toggles de Liquid Glass y Fondo de letras al controlador',
      (WidgetTester tester) async {
        final _FakeGateway gateway = _FakeGateway();
        final _FakeBridge bridge = _FakeBridge();
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
        );
        addTearDown(() async {
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });

        await controller.initialize();
        await tester.pumpWidget(
          _wrapApp(
            AppShell(controller: controller),
            withScaffold: false,
          ),
        );
        await tester.pumpAndSettle();

        expect(controller.visualStyle, FlumusicVisualStyle.normal);
        expect(controller.playerBackgroundStyle, PlayerBackgroundStyle.square);
        expect(controller.dynamicLyricsBackground, isFalse);

        await tester.tap(find.byIcon(CupertinoIcons.settings));
        await tester.pumpAndSettle();

        final Finder visualRow = find.byKey(
          const ValueKey<String>('settings_visual_style_row'),
        );
        await tester.scrollUntilVisible(visualRow, 200.0);
        await tester.ensureVisible(visualRow);
        await tester.pumpAndSettle();
        await tester.tap(visualRow);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('settings_visual_style_liquid_glass')),
        );
        await tester.pumpAndSettle();

        final Finder lyricsBgRow = find.byKey(
          const ValueKey<String>('settings_lyrics_bg_row'),
        );
        await tester.scrollUntilVisible(lyricsBgRow, 200.0);
        await tester.ensureVisible(lyricsBgRow);
        await tester.pumpAndSettle();
        await tester.tap(lyricsBgRow);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('settings_player_bg_rotating')),
        );
        await tester.pumpAndSettle();

        expect(controller.visualStyle, FlumusicVisualStyle.liquidGlass);
        expect(controller.playerBackgroundStyle, PlayerBackgroundStyle.rotating);
        expect(controller.dynamicLyricsBackground, isTrue);
      },
    );
  });
}
