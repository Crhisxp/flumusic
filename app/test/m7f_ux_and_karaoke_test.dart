import 'dart:async';

import 'package:flumusic/screens/album_screen.dart';
import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/artist_screen.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/player_controls.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

Track _track({
  required String id,
  required String title,
  String artist = 'Daft Punk',
  String? album = 'Discovery',
  String? artworkUrl,
  int durationMs = 215000,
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
  int positionMs = 0,
  int durationMs = 215000,
  AudioCodec? activeCodec,
  AudioQuality? activeQuality,
}) =>
    PlaybackState(
      status: track == null ? PlaybackStatus.idle : status,
      currentTrack: track,
      positionMs: BigInt.from(positionMs),
      bufferedMs: BigInt.from(positionMs),
      durationMs: BigInt.from(durationMs),
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      audioFocusDucked: false,
      outputLatencyMs: 0,
      activeCodec: activeCodec,
      activeQuality: activeQuality,
    );

Widget _wrapApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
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

  final List<(String, MusicSearchFilter)> searchMusicCalls =
      <(String, MusicSearchFilter)>[];
  final List<(String, String?)> browseGenreCalls = <(String, String?)>[];
  final List<Track> playTrackCalls = <Track>[];

  bool emitPlaybackSynchronously = true;

  MusicSearchResult nextMusicResult = const MusicSearchResult(
    songs: <Track>[],
    artists: <ArtistSearchItem>[],
    albums: <AlbumSearchItem>[],
    videos: <Track>[],
  );
  GenreBrowseResult? nextGenreBrowseResult;

  PlaybackState state = _playback();
  AudioQueue queue = AudioQueue(
    items: const <Track>[],
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    shuffleOrder: Uint64List(0),
  );

  void emitPlayback(PlaybackState next) {
    state = next;
    _playbackController.add(next);
  }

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
  }) async {
    searchMusicCalls.add((query, filter));
    return nextMusicResult;
  }

  @override
  Future<AlbumDetail> fetchAlbumDetail({required String browseId}) async {
    return AlbumDetail(
      browseId: browseId,
      title: 'Discovery',
      artist: 'Daft Punk',
      artistBrowseId: 'UC-daft',
      year: '2001',
      tracks: <Track>[
        _track(id: 'alb-t1', title: 'One More Time'),
        _track(id: 'alb-t2', title: 'Aerodynamic'),
      ],
    );
  }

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
  }) async {
    browseGenreCalls.add((genreLabel, params));
    return nextGenreBrowseResult ??
        GenreBrowseResult(
          title: genreLabel,
          playlists: const <GenrePlaylistItem>[],
          albums: const <AlbumSearchItem>[],
          songs: const <Track>[],
          usedFallbackSearch: false,
        );
  }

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
  Future<ArtistDetail> fetchArtistDetail({
    required String artistName,
    String? browseId,
  }) async {
    return ArtistDetail(
      name: artistName,
      browseId: browseId,
      topTracks: <Track>[
        _track(
          id: 'art-t1',
          title: 'Harder Better Faster',
          artist: artistName,
          album: 'Alive 2007',
        ),
      ],
      albums: const <ArtistAlbum>[
        ArtistAlbum(
          id: 'MPREb_discovery',
          title: 'Discovery',
          year: '2001',
          isSingle: false,
        ),
      ],
      videos: <Track>[
        _track(
          id: 'art-v1',
          title: 'Around the World (Official Video)',
          artist: artistName,
        ),
      ],
    );
  }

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
    playTrackCalls.add(track);
    queue = AudioQueue(
      items: <Track>[track],
      currentIndex: BigInt.zero,
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: Uint64List(0),
    );
    if (emitPlaybackSynchronously) {
      state = _playback(track: track, durationMs: track.durationMs.toInt());
      _playbackController.add(state);
    }
    return state;
  }

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    final Track selected = tracks[startIndex];
    return playTrack(track: selected);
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
  group('M7-F Bloque 1: MiniPlayer persistente y navegación anidada', () {
    testWidgets(
        'MiniPlayer y bottom nav permanecen visibles en AlbumScreen y ArtistScreen, y Atrás hace pop en orden',
        (WidgetTester tester) async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final Track current = _track(id: 'curr-1', title: 'One More Time');
      gateway.nextMusicResult = const MusicSearchResult(
        songs: <Track>[],
        artists: <ArtistSearchItem>[
          ArtistSearchItem(name: 'Daft Punk', browseId: 'UC-daft'),
        ],
        albums: <AlbumSearchItem>[
          AlbumSearchItem(
            browseId: 'MPREb_discovery',
            title: 'Discovery',
            artist: 'Daft Punk',
            year: '2001',
            isSingle: false,
          ),
        ],
        videos: <Track>[],
      );

      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        searchDebounce: Duration.zero,
        metadataDebounce: Duration.zero,
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });

      await controller.initialize();
      await controller.playTrack(current);

      await tester.pumpWidget(
        _wrapApp(AppShell(initialTab: AppTab.search, controller: controller)),
      );
      await tester.pumpAndSettle();

      await tester.enterText(find.byType(TextField), 'Daft Punk');
      await tester.pumpAndSettle();

      // Open AlbumScreen from SearchScreen.
      await tester.tap(find.text('Discovery'));
      await tester.pumpAndSettle();
      expect(find.byType(AlbumScreen), findsOneWidget);
      expect(find.byType(MiniPlayer), findsOneWidget);
      expect(find.text('Home'), findsOneWidget);
      expect(
        tester.widget<AlbumScreen>(find.byType(AlbumScreen)).bottomPadding,
        greaterThanOrEqualTo(FlumusicLayout.bottomOverlayInsetWithMiniPlayer),
      );

      // Open ArtistScreen from AlbumScreen.
      await tester.tap(find.byKey(const ValueKey<String>('album_artist_link')));
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsOneWidget);
      expect(find.byType(MiniPlayer), findsOneWidget);
      expect(
        tester.widget<ArtistScreen>(find.byType(ArtistScreen)).bottomPadding,
        greaterThanOrEqualTo(FlumusicLayout.bottomOverlayInsetWithMiniPlayer),
      );

      // System Back 1: ArtistScreen -> AlbumScreen (shell stays alive).
      final bool handled1 = await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(handled1, isTrue);
      expect(find.byType(ArtistScreen), findsNothing);
      expect(find.byType(AlbumScreen), findsOneWidget);
      expect(find.byType(AppShell), findsOneWidget);
      expect(find.byType(MiniPlayer), findsOneWidget);

      // System Back 2: AlbumScreen -> Search tab (shell stays alive).
      final bool handled2 = await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(handled2, isTrue);
      expect(find.byType(AlbumScreen), findsNothing);
      expect(find.byType(SearchScreen), findsOneWidget);
      expect(find.byType(AppShell), findsOneWidget);

      // Re-open ArtistScreen and tap current tab (Search) to popUntil root.
      await tester.tap(
        find
            .descendant(
              of: find.byType(SearchScreen),
              matching: find.text('Daft Punk'),
            )
            .last,
      );
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsOneWidget);
      await tester.tap(find.byTooltip('Search'));
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsNothing);
      expect(find.byType(SearchScreen), findsOneWidget);
    });

    testWidgets(
        'onGoToArtist desde NowPlayingScreen cierra el modal y muestra ArtistScreen con MiniPlayer visible',
        (WidgetTester tester) async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        searchDebounce: Duration.zero,
        metadataDebounce: Duration.zero,
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });

      await controller.initialize();
      await controller.playTrack(
        _track(id: 'np-1', title: 'Instant Crush', artist: 'Daft Punk'),
      );

      await tester.pumpWidget(
        _wrapApp(AppShell(initialTab: AppTab.home, controller: controller)),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byType(MiniPlayer));
      await tester.pumpAndSettle();
      expect(find.byType(NowPlayingScreen), findsOneWidget);

      await tester.tap(
        find.byKey(const ValueKey<String>('now_playing_artist_link')),
      );
      await tester.pumpAndSettle();

      expect(find.byType(NowPlayingScreen), findsNothing);
      expect(find.byType(ArtistScreen), findsOneWidget);
      expect(find.byType(MiniPlayer), findsOneWidget);
    });
  });

  group('M7-F Bloque 2: Reacomodo de íconos en NowPlayingScreen', () {
    for (final ({String name, Size size}) viewport in <({String name, Size size})>[
      (name: 'compacto 360x640', size: const Size(360, 640)),
      (name: 'estándar 412x915', size: const Size(412, 915)),
    ]) {
      testWidgets(
          'Letras y Cola visibles justo debajo de controles sin overflow en ${viewport.name}',
          (WidgetTester tester) async {
        tester.view.physicalSize = viewport.size;
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.reset);

        await tester.pumpWidget(
          _wrapApp(
            NowPlayingScreen(
              playbackState: _playback(
                track: _track(id: 'np-layout', title: 'Digital Love'),
                positionMs: 65000,
                durationMs: 298000,
                activeCodec: AudioCodec.opus,
                activeQuality: AudioQuality.high,
              ),
              onSwitchMediaMode: (_) {},
              onPlayPause: () {},
              onNextTrack: () {},
              onPreviousTrack: () {},
              onToggleShuffle: () {},
              onCycleRepeat: () {},
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);

        final Finder lyricsFinder = find.byIcon(
          FlumusicTransportIcons.lyricsOutline,
        );
        final Finder queueFinder = find.byIcon(FlumusicTransportIcons.queue);
        final Finder playPauseFinder = find.byIcon(FlumusicTransportIcons.pause);

        expect(lyricsFinder, findsOneWidget);
        expect(queueFinder, findsOneWidget);

        final Rect playRect = tester.getRect(playPauseFinder);
        final Rect lyricsRect = tester.getRect(lyricsFinder);
        final Rect queueRect = tester.getRect(queueFinder);

        // Both utility icons are inside the viewport vertically.
        expect(lyricsRect.bottom, lessThanOrEqualTo(viewport.size.height));
        expect(queueRect.bottom, lessThanOrEqualTo(viewport.size.height));

        // Positioned immediately below transport controls with balanced gap.
        expect(lyricsRect.top, greaterThan(playRect.bottom));
        expect(lyricsRect.top - playRect.bottom, lessThan(80.0));
        expect((lyricsRect.center.dy - queueRect.center.dy).abs(), lessThan(2.0));
      });
    }
  });

  group('M7-F Bloque 3: Búsqueda musical, géneros y modo video', () {
    testWidgets(
        'en vista Todo ordena: Resultado principal < Canciones < Artistas < Álbumes < Videos',
        (WidgetTester tester) async {
      Track? tappedVideo;
      final Track song = _track(id: 's1', title: 'Starboy Song');
      final Track video = _track(id: 'v1', title: 'Starboy Official Video');
      const ArtistSearchItem artist = ArtistSearchItem(
        name: 'The Weeknd',
        browseId: 'UC-weeknd',
      );
      const AlbumSearchItem album = AlbumSearchItem(
        browseId: 'MPREb_starboy',
        title: 'Starboy Album',
        artist: 'The Weeknd',
        year: '2016',
        isSingle: false,
      );

      await tester.pumpWidget(
        _wrapApp(
          Scaffold(
            body: SearchScreen(
              state: FlumusicViewState.active,
              musicSearchResult: MusicSearchResult(
                topResult: TopSearchResult(
                  kind: MusicSearchItemKind.song,
                  title: 'Starboy Top',
                  subtitle: 'Canción · The Weeknd',
                  track: song,
                ),
                songs: <Track>[song],
                artists: const <ArtistSearchItem>[artist],
                albums: const <AlbumSearchItem>[album],
                videos: <Track>[video],
              ),
              onVideoTap: (Track v) => tappedVideo = v,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final double topY = tester.getTopLeft(find.text('Resultado principal')).dy;
      final double songsY = tester.getTopLeft(find.text('Starboy Song')).dy;
      final double artistsY = tester.getTopLeft(find.text('The Weeknd')).dy;
      final double albumsY = tester.getTopLeft(find.text('Starboy Album')).dy;
      final double videosY =
          tester.getTopLeft(find.text('Starboy Official Video')).dy;

      expect(topY, lessThan(songsY));
      expect(songsY, lessThan(artistsY));
      expect(artistsY, lessThan(albumsY));
      expect(albumsY, lessThan(videosY));

      await tester.ensureVisible(find.text('Starboy Official Video'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Starboy Official Video'));
      await tester.pump();
      expect(tappedVideo?.id.externalId, 'v1');
    });

    testWidgets(
        'estado vacío muestra 12 géneros, toque abre vista de género curada y botón volver restaura cuadrícula',
        (WidgetTester tester) async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      gateway.nextGenreBrowseResult = GenreBrowseResult(
        title: 'Pop',
        playlists: const <GenrePlaylistItem>[],
        albums: const <AlbumSearchItem>[],
        songs: <Track>[_track(id: 'g-s1', title: 'Pop Anthem')],
        usedFallbackSearch: false,
      );

      // Non-zero debounce proves browseGenre bypasses debounce delay.
      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        searchDebounce: const Duration(seconds: 5),
        metadataDebounce: Duration.zero,
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });

      await controller.initialize();
      await tester.pumpWidget(
        _wrapApp(AppShell(initialTab: AppTab.search, controller: controller)),
      );
      await tester.pumpAndSettle();

      expect(find.text('Géneros y estados de ánimo'), findsOneWidget);
      final GridView grid = tester.widget<GridView>(
        find.byKey(const ValueKey<String>('search_genres_grid')),
      );
      expect(grid.shrinkWrap, isTrue);
      expect(grid.physics, isA<NeverScrollableScrollPhysics>());
      expect(
        (grid.gridDelegate as SliverGridDelegateWithFixedCrossAxisCount)
            .crossAxisCount,
        2,
      );

      const List<String> expectedGenres = <String>[
        'Pop',
        'Rock',
        'Hip-Hop / Rap',
        'Latina / Reggaetón',
        'Electrónica',
        'Indie / Alternativo',
        'R&B / Soul',
        'Baladas',
        'Relax / Lo-fi',
        'Entrenamiento',
        'Focus',
        'Jazz',
      ];
      expect(kSearchGenres.length, 12);
      for (final String label in expectedGenres) {
        await tester.ensureVisible(find.text(label));
        expect(find.text(label), findsOneWidget);
      }

      // Tap Pop -> immediate browseMusicGenre without waiting for 5s debounce.
      await tester.ensureVisible(find.text('Pop'));
      await tester.tap(find.text('Pop'));
      await tester.pumpAndSettle();

      expect(gateway.browseGenreCalls.last, ('Pop', null));
      expect(find.text('Pop Anthem'), findsOneWidget);
      expect(
        find.byKey(const ValueKey<String>('search_genres_grid')),
        findsNothing,
      );

      // Back button restores genre grid.
      await tester.tap(
        find.byKey(const ValueKey<String>('genre_browse_back_button')),
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey<String>('search_genres_grid')),
        findsOneWidget,
      );
    });

    test(
        'playVideoTrack conserva modo video tras PlaybackState inicial asíncrono y usa respaldo ytimg',
        () async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      gateway.emitPlaybackSynchronously = false;

      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        searchDebounce: Duration.zero,
        metadataDebounce: Duration.zero,
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });

      await controller.initialize();
      final Track videoNoThumb = _track(
        id: 'dQw4w9WgXcQ',
        title: 'Official Video',
        artworkUrl: null,
      );
      await controller.playVideoTrack(videoNoThumb);

      // First PlaybackState arrives asynchronously AFTER playVideoTrack returns.
      gateway.emitPlayback(_playback(track: videoNoThumb, positionMs: 500));
      await Future<void>.delayed(Duration.zero);

      expect(controller.activeMediaMode, PlaybackMediaMode.video);
      expect(
        controller.videoPreviewThumbnailUrl,
        'https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg',
      );

      // Playing a different normal track resets back to song mode.
      final Track nextSong = _track(id: 'song-2', title: 'Next Track');
      gateway.emitPlayback(_playback(track: nextSong));
      await Future<void>.delayed(Duration.zero);
      expect(controller.activeMediaMode, PlaybackMediaMode.song);
      expect(controller.videoPreviewThumbnailUrl, isNull);
    });
  });

  group('M7-F Bloque 4: Espaciado karaoke y modos automáticos', () {
    test('normalizeKaraokeWordSpacing repara palabras pegadas y respeta puntuación, CJK y sílabas',
        () {
      // Legacy trimmed SQLite words without spaces.
      final List<ParsedLyricWord> legacy = normalizeKaraokeWordSpacing(
        const <ParsedLyricWord>[
          ParsedLyricWord(startMs: 0, endMs: 500, text: 'Hello'),
          ParsedLyricWord(startMs: 500, endMs: 1000, text: 'world'),
          ParsedLyricWord(startMs: 1000, endMs: 1500, text: 'tonight'),
        ],
        fullLineText: 'Hello world tonight',
      );
      expect(legacy.map((ParsedLyricWord w) => w.text).toList(),
          <String>['Hello ', 'world ', 'tonight']);

      // Multiple spaces and leading spaces normalized and shifted to previous end.
      final List<ParsedLyricWord> spaced = normalizeKaraokeWordSpacing(
        const <ParsedLyricWord>[
          ParsedLyricWord(startMs: 0, endMs: 500, text: '  Hello   '),
          ParsedLyricWord(startMs: 500, endMs: 1000, text: '  world'),
          ParsedLyricWord(startMs: 1000, endMs: 1500, text: ' tonight  '),
        ],
      );
      expect(spaced.map((ParsedLyricWord w) => w.text).toList(),
          <String>['Hello ', 'world ', 'tonight']);

      // Closing & opening punctuation.
      final List<ParsedLyricWord> punct = normalizeKaraokeWordSpacing(
        const <ParsedLyricWord>[
          ParsedLyricWord(startMs: 0, endMs: 200, text: '('),
          ParsedLyricWord(startMs: 200, endMs: 500, text: 'Hola'),
          ParsedLyricWord(startMs: 500, endMs: 700, text: ','),
          ParsedLyricWord(startMs: 700, endMs: 1000, text: 'mundo'),
          ParsedLyricWord(startMs: 1000, endMs: 1100, text: '!'),
          ParsedLyricWord(startMs: 1100, endMs: 1200, text: ')'),
        ],
      );
      expect(punct.map((ParsedLyricWord w) => w.text).toList(),
          <String>['(', 'Hola', ', ', 'mundo', '!', ')']);

      // CJK characters without spaces.
      final List<ParsedLyricWord> cjk = normalizeKaraokeWordSpacing(
        const <ParsedLyricWord>[
          ParsedLyricWord(startMs: 0, endMs: 300, text: 'こん'),
          ParsedLyricWord(startMs: 300, endMs: 600, text: 'にち'),
          ParsedLyricWord(startMs: 600, endMs: 900, text: 'は'),
        ],
      );
      expect(cjk.map((ParsedLyricWord w) => w.text).toList(),
          <String>['こん', 'にち', 'は']);

      // Glued syllables guided by fullLineText.
      final List<ParsedLyricWord> syllables = normalizeKaraokeWordSpacing(
        const <ParsedLyricWord>[
          ParsedLyricWord(startMs: 0, endMs: 300, text: 'to'),
          ParsedLyricWord(startMs: 300, endMs: 600, text: 'night'),
          ParsedLyricWord(startMs: 600, endMs: 1000, text: 'baby'),
        ],
        fullLineText: 'tonight baby',
      );
      expect(syllables.map((ParsedLyricWord w) => w.text).toList(),
          <String>['to', 'night ', 'baby']);
    });

    testWidgets(
        'aplica lyricsOffsetMs exacto a palabra activa, usa RepaintBoundary y activa enhanced/synced/plain automáticamente',
        (WidgetTester tester) async {
      final List<LyricsLine> enhancedLines = <LyricsLine>[
        LyricsLine(
          startMs: BigInt.from(1000),
          endMs: BigInt.from(4000),
          text: 'Hello world tonight',
          words: <LyricsWord>[
            LyricsWord(
              startMs: BigInt.from(1000),
              endMs: BigInt.from(2000),
              text: 'Hello',
            ),
            LyricsWord(
              startMs: BigInt.from(2000),
              endMs: BigInt.from(3000),
              text: 'world',
            ),
            LyricsWord(
              startMs: BigInt.from(3000),
              endMs: BigInt.from(4000),
              text: 'tonight',
            ),
          ],
        ),
      ];

      // Enhanced: raw 1500ms + offset +600ms = 2100ms -> 'Hello ' completed, 'world ' active.
      await tester.pumpWidget(
        _wrapApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _track(id: 'lyr-1', title: 'Karaoke Song'),
            lines: enhancedLines,
            lyricsKind: LyricsKind.enhanced,
            positionMs: BigInt.from(1500),
            lyricsOffsetMs: 600,
            playbackStatus: PlaybackStatus.paused,
          ),
        ),
      );
      await tester.pump();

      expect(
        find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
        findsOneWidget,
      );
      expect(
        find.byKey(const ValueKey<String>('lyrics_karaoke_shader_mask_0')),
        findsOneWidget,
      );
      expect(
        computeEnhancedLineProgress(
          resolveEnhancedWords(enhancedLines.first)!,
          1500 + 600,
        ),
        closeTo(6.6 / 19.0, 0.001),
      );
      expect(find.text('Hello world tonight'), findsNWidgets(2));

      // Synced: automatic line-by-line (no karaoke RepaintBoundary).
      await tester.pumpWidget(
        _wrapApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _track(id: 'lyr-1', title: 'Synced Song'),
            lines: enhancedLines,
            lyricsKind: LyricsKind.synced,
            positionMs: BigInt.from(1500),
            playbackStatus: PlaybackStatus.paused,
          ),
        ),
      );
      await tester.pump();
      expect(
        find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
        findsNothing,
      );
      expect(find.text('Hello world tonight'), findsOneWidget);

      // Plain: automatic clean plain text mode.
      await tester.pumpWidget(
        _wrapApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _track(id: 'lyr-1', title: 'Plain Song'),
            lines: enhancedLines,
            lyricsKind: LyricsKind.plain,
            positionMs: BigInt.from(1500),
            playbackStatus: PlaybackStatus.paused,
          ),
        ),
      );
      await tester.pump();
      expect(
        find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
        findsNothing,
      );
      expect(find.text('Texto plano · Sin sincronización'), findsOneWidget);
      expect(find.text('Hello world tonight'), findsOneWidget);
    });
  });
}
