import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/library_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/lyrics_font_service.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/import_playlist_dialog.dart';
import 'package:flumusic/widgets/lyrics_appearance_sheet.dart';
import 'package:flumusic/widgets/state_views.dart';

Track _sampleTrack({
  String id = 'track-1',
  String title = 'Midnight Echo',
  String artist = 'Synth Runner',
  String? artworkUrl = 'https://i.ytimg.com/vi/abc/hqdefault.jpg',
}) {
  return Track(
    id: TrackId(provider: ProviderId.youTube, externalId: id),
    title: title,
    artist: artist,
    album: 'Night Drive',
    durationMs: BigInt.from(210000),
    artworkUrl: artworkUrl,
    explicit: false,
  );
}

Uint8List _fakeTtfBytes({int seed = 1}) {
  return Uint8List.fromList(<int>[
    0x00,
    0x01,
    0x00,
    0x00,
    seed & 0xFF,
    0x10,
    0x20,
    0x30,
  ]);
}

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
  );
}

class _FakeBridge implements PlatformMediaBridge {
  final StreamController<PlatformMediaEvent> _events =
      StreamController<PlatformMediaEvent>.broadcast();

  Future<void> dispose() => _events.close();

  @override
  Future<String?> getAppDataDir() async => null;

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
  Future<PickedFontFile?> pickFontFile() async => null;

  @override
  Stream<PlatformMediaEvent> get events => _events.stream;
}

class _FakeGateway implements FlumusicGateway {
  final StreamController<PlaybackState> _playback =
      StreamController<PlaybackState>.broadcast();

  final List<Track> resolveArtworkCalls = <Track>[];
  Future<String?> Function(Track track)? artworkResolver;
  Future<PlaylistImportReport> Function(String url)? playlistImporter;

  final List<Playlist> playlists = <Playlist>[];
  int listPlaylistsCalls = 0;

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

  void emitPlayback(PlaybackState next) {
    state = next;
    _playback.add(next);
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
  Future<int> setLyricsOffsetMs({required int offsetMs}) async =>
      offsetMs.clamp(-1500, 1500);

  @override
  Future<String?> resolveTrackArtwork({required Track track}) async {
    resolveArtworkCalls.add(track);
    if (artworkResolver != null) {
      return artworkResolver!(track);
    }
    return null;
  }

  @override
  Future<PlaylistImportReport> importPlaylistFromUrl({
    required String url,
  }) async {
    if (playlistImporter != null) {
      return playlistImporter!(url);
    }
    throw UnimplementedError();
  }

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
  Future<List<Playlist>> listPlaylists() async {
    listPlaylistsCalls++;
    return List<Playlist>.from(playlists);
  }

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
  Future<PlaybackState> playTrack({required Track track}) async => state;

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
  Stream<PlaybackState> subscribePlaybackState() => _playback.stream;
}

class _FakePaletteService extends AlbumPaletteService {
  final List<String> requestedUrls = <String>[];

  @override
  Future<AlbumPalette> extractForUrl(
    String artworkUrl, {
    String? cacheKey,
  }) async {
    requestedUrls.add(artworkUrl);
    return AlbumPalette.fallback;
  }
}

void main() {
  group('M7-C Bloque 1: LyricsAppearanceSheet search and scrollable list', () {
    late Directory tempDir;

    setUp(() async {
      tempDir = await Directory.systemTemp.createTemp('flumusic_m7c_fonts_');
    });

    tearDown(() async {
      if (await tempDir.exists()) {
        await tempDir.delete(recursive: true);
      }
    });

    testWidgets(
      'filters fonts case-insensitively inside a scrollable ListView with empty state and clear button',
      (WidgetTester tester) async {
        final LyricsFontService service = LyricsFontService(
          storageDirectory: tempDir,
          httpBytesFetcher: (_) async => _fakeTtfBytes(),
          fontRegistrar: (_, __) async {},
        );
        addTearDown(service.dispose);
        await service.initialize();
        await service.importFontBytes(
          name: 'MiFuenteCustom.ttf',
          bytes: _fakeTtfBytes(seed: 9),
        );

        await tester.pumpWidget(
          _wrapWithApp(
            Scaffold(
              body: LyricsAppearanceSheet(
                fontService: service,
                lyricsOffsetMs: 0,
                onOffsetChanged: (_) {},
                onResetOffset: () {},
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final Finder searchField =
            find.byKey(const ValueKey<String>('lyrics_font_search_field'));
        expect(searchField, findsOneWidget);
        expect(find.byType(ListView), findsOneWidget);

        // Case-insensitive match on catalog font name.
        await tester.enterText(searchField, 'LORA');
        await tester.pumpAndSettle();
        expect(find.text('Lora'), findsOneWidget);
        expect(find.text('Inter'), findsNothing);
        expect(find.text('Predeterminada'), findsNothing);

        // Clear with suffix clear icon restores default & imported entries.
        await tester.tap(find.byIcon(CupertinoIcons.xmark_circle_fill));
        await tester.pumpAndSettle();
        expect(find.text('Predeterminada'), findsOneWidget);

        // Case-insensitive match on locally imported font name.
        await tester.enterText(searchField, 'mifuente');
        await tester.pumpAndSettle();
        expect(find.text('MiFuenteCustom'), findsOneWidget);

        // Non-matching query displays empty state and "Limpiar filtro" button.
        await tester.enterText(searchField, 'zzz_no_existe');
        await tester.pumpAndSettle();
        expect(
          find.text("No se encontraron fuentes para 'zzz_no_existe'"),
          findsOneWidget,
        );
        final Finder clearFilterButton =
            find.byKey(const ValueKey<String>('lyrics_font_clear_filter'));
        expect(clearFilterButton, findsOneWidget);

        await tester.ensureVisible(clearFilterButton);
        await tester.pumpAndSettle();
        await tester.tap(clearFilterButton);
        await tester.pumpAndSettle();
        expect(find.text('Predeterminada'), findsOneWidget);
        expect(clearFilterButton, findsNothing);
      },
    );
  });

  group('M7-C Bloque 2.1: SyncedLyricsScreen multi-cycle auto-scroll recovery',
      () {
    testWidgets(
      'supports 3 consecutive far manual scrolls and always returns to the active line',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = List<LyricsLine>.generate(
          60,
          (int i) => LyricsLine(
            startMs: BigInt.from(i * 3000),
            text: 'Verso de prueba número ${i + 1} con texto largo',
          ),
        );

        // Active line is index 1 (3000 ms), near the top.
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              positionMs: BigInt.from(3000),
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );
        await tester.pumpAndSettle();

        final ScrollableState scrollableState =
            tester.state<ScrollableState>(find.byType(Scrollable).first);
        final ScrollController scrollController =
            scrollableState.widget.controller!;

        final Finder resumeButton =
            find.byKey(const ValueKey<String>('lyrics_resume_sync_button'));
        expect(resumeButton, findsNothing);

        for (int cycle = 1; cycle <= 3; cycle++) {
          // Scroll far down so the active line (index 1) is unmounted by ListView.builder.
          await tester.drag(find.byType(ListView), const Offset(0, -1400));
          await tester.pump();
          await tester.drag(find.byType(ListView), const Offset(0, -1200));
          await tester.pump();

          final double farOffset = scrollController.offset;
          expect(
            farOffset,
            greaterThan(500.0),
            reason: 'cycle $cycle should scroll far away from active line',
          );
          expect(
            find.text('Volver a la línea actual'),
            findsOneWidget,
            reason: 'cycle $cycle should show resume button',
          );
          expect(
            resumeButton,
            findsOneWidget,
            reason: 'cycle $cycle should expose keyed resume button',
          );

          await tester.tap(resumeButton);
          await tester.pumpAndSettle();

          expect(
            resumeButton,
            findsNothing,
            reason: 'cycle $cycle should dismiss resume button after tap',
          );
          expect(
            scrollController.offset,
            lessThan(farOffset * 0.4),
            reason: 'cycle $cycle should scroll back toward the active line',
          );
          expect(
            find.text('Verso de prueba número 2 con texto largo'),
            findsOneWidget,
            reason: 'cycle $cycle should remount the active line',
          );
        }
      },
    );
  });

  group('M7-C Bloque 3: Asynchronous real album artwork resolution', () {
    test(
      'updates currentTrackWithArtwork and requests palette without blocking playback',
      () async {
        final _FakeGateway gateway = _FakeGateway();
        final _FakeBridge bridge = _FakeBridge();
        final _FakePaletteService paletteService = _FakePaletteService();
        final Completer<String?> artworkCompleter = Completer<String?>();
        gateway.artworkResolver = (_) => artworkCompleter.future;

        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
          paletteService: paletteService,
          metadataDebounce: Duration.zero,
        );
        addTearDown(() async {
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });

        await controller.initialize();

        final Track ytTrack = _sampleTrack(
          id: 'yt-art-1',
          artworkUrl: 'https://i.ytimg.com/vi/abc/hqdefault.jpg',
        );
        gateway.emitPlayback(
          PlaybackState(
            status: PlaybackStatus.playing,
            currentTrack: ytTrack,
            positionMs: BigInt.from(1000),
            bufferedMs: BigInt.from(5000),
            durationMs: ytTrack.durationMs,
            repeatMode: RepeatMode.off,
            shuffleEnabled: false,
            audioFocusDucked: false,
            outputLatencyMs: 0,
          ),
        );
        await Future<void>.delayed(Duration.zero);

        // Before network resolution completes, original artworkUrl is exposed.
        expect(
          controller.currentTrackWithArtwork?.artworkUrl,
          'https://i.ytimg.com/vi/abc/hqdefault.jpg',
        );
        expect(gateway.resolveArtworkCalls.length, 1);

        // Complete with square iTunes/Deezer artwork.
        const String realArt =
            'https://is1-ssl.mzstatic.com/image/thumb/cover/600x600bb.jpg';
        artworkCompleter.complete(realArt);
        await Future<void>.delayed(const Duration(milliseconds: 20));

        expect(controller.currentTrackWithArtwork?.artworkUrl, realArt);
        expect(controller.resolvedArtworkUrlFor(ytTrack), realArt);
        expect(controller.playbackStateWithArtwork.currentTrack?.artworkUrl,
            realArt);
        expect(paletteService.requestedUrls, contains(realArt));
      },
    );

    test(
      'tolerates resolveTrackArtwork failures without disrupting playback',
      () async {
        final _FakeGateway gateway = _FakeGateway();
        final _FakeBridge bridge = _FakeBridge();
        gateway.artworkResolver = (_) async => throw Exception('network error');

        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
          metadataDebounce: Duration.zero,
        );
        addTearDown(() async {
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });

        await controller.initialize();

        final Track ytTrack = _sampleTrack(id: 'yt-art-fail');
        gateway.emitPlayback(
          PlaybackState(
            status: PlaybackStatus.playing,
            currentTrack: ytTrack,
            positionMs: BigInt.zero,
            bufferedMs: BigInt.zero,
            durationMs: ytTrack.durationMs,
            repeatMode: RepeatMode.off,
            shuffleEnabled: false,
            audioFocusDucked: false,
            outputLatencyMs: 0,
          ),
        );
        await Future<void>.delayed(const Duration(milliseconds: 20));

        expect(controller.playbackState.status, PlaybackStatus.playing);
        expect(
          controller.currentTrackWithArtwork?.artworkUrl,
          ytTrack.artworkUrl,
        );
      },
    );
  });

  group('M7-C Bloque 4: ImportPlaylistUrlDialog and LibraryScreen wiring', () {
    testWidgets(
      'validates URL, displays progress, handles private Spotify error, and shows import report',
      (WidgetTester tester) async {
        Completer<PlaylistImportReport>? pendingImport;
        int attempt = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            Scaffold(
              body: ImportPlaylistUrlDialog(
                onImport: (String url) async {
                  attempt++;
                  if (attempt == 1) {
                    pendingImport = Completer<PlaylistImportReport>();
                    return pendingImport!.future;
                  }
                  return PlaylistImportReport(
                    playlist: Playlist(
                      id: 'pl-imported',
                      name: 'Roadtrip Clásico',
                      trackIds: const <TrackId>[],
                      createdAtEpochMs: BigInt.zero,
                      updatedAtEpochMs: BigInt.zero,
                    ),
                    sourceName: 'Spotify',
                    totalFound: 10,
                    importedCount: 7,
                    skippedCount: 1,
                    notFoundCount: 2,
                    notFoundTitles: const <String>[
                      'Canción Perdida 1',
                      'Canción Perdida 2',
                    ],
                  );
                },
              ),
            ),
          ),
        );

        final Finder urlField =
            find.byKey(const ValueKey<String>('import_playlist_url_field'));
        final Finder submitButton =
            find.byKey(const ValueKey<String>('import_playlist_submit_button'));

        // Empty submission validation.
        await tester.tap(submitButton);
        await tester.pump();
        expect(
          find.byKey(const ValueKey<String>('import_playlist_error_text')),
          findsOneWidget,
        );
        expect(attempt, 0);

        // Non-http(s) URL validation.
        await tester.enterText(urlField, 'spotify:playlist:123');
        await tester.tap(submitButton);
        await tester.pump();
        expect(find.text('La URL debe comenzar con http:// o https://.'),
            findsOneWidget);
        expect(attempt, 0);

        // Valid URL triggers progress state and blocks duplicate submits.
        await tester.enterText(
          urlField,
          'https://open.spotify.com/playlist/private123',
        );
        await tester.tap(submitButton);
        await tester.pump();
        expect(find.text('Importando y emparejando pistas...'), findsOneWidget);
        expect(find.byType(CircularProgressIndicator), findsOneWidget);

        await tester.tap(submitButton);
        await tester.pump();
        expect(attempt, 1);

        // Fail with private Spotify error -> stays open with friendly message.
        pendingImport!.completeError(Exception('Spotify playlist is private'));
        await tester.pumpAndSettle();
        expect(
          find.text(
            'Esta playlist parece ser privada. Configúrala como pública e inténtalo de nuevo.',
          ),
          findsOneWidget,
        );
        expect(urlField, findsOneWidget);

        // Retry with public URL -> shows report counters and missing titles.
        await tester.enterText(
          urlField,
          'https://open.spotify.com/playlist/public456',
        );
        await tester.tap(submitButton);
        await tester.pumpAndSettle();

        expect(find.text('Importación completada'), findsOneWidget);
        expect(find.text('Roadtrip Clásico'), findsOneWidget);
        expect(find.text('Importadas'), findsOneWidget);
        expect(find.text('7'), findsOneWidget);
        expect(find.text('Omitidas'), findsOneWidget);
        expect(find.text('1'), findsOneWidget);
        expect(find.text('No encontradas'), findsOneWidget);
        expect(find.text('2'), findsOneWidget);
        expect(find.text('• Canción Perdida 1'), findsOneWidget);
        expect(find.text('• Canción Perdida 2'), findsOneWidget);
        expect(
          find.byKey(const ValueKey<String>('import_playlist_done_button')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'LibraryScreen exposes "Importar por URL" when empty and AppShell opens dialog and refreshes library',
      (WidgetTester tester) async {
        final _FakeGateway gateway = _FakeGateway();
        final _FakeBridge bridge = _FakeBridge();
        gateway.playlistImporter = (String url) async {
          final Playlist pl = Playlist(
            id: 'pl-new',
            name: 'Desde URL',
            trackIds: const <TrackId>[],
            createdAtEpochMs: BigInt.zero,
            updatedAtEpochMs: BigInt.zero,
          );
          gateway.playlists.add(pl);
          return PlaylistImportReport(
            playlist: pl,
            sourceName: 'YouTube',
            totalFound: 3,
            importedCount: 3,
            skippedCount: 0,
            notFoundCount: 0,
            notFoundTitles: const <String>[],
          );
        };

        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
          metadataDebounce: Duration.zero,
        );
        addTearDown(() async {
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });
        await controller.initialize();

        // Empty LibraryScreen still exposes "Importar por URL".
        await tester.pumpWidget(
          _wrapWithApp(
            Scaffold(
              body: LibraryScreen(
                state: FlumusicViewState.empty,
                initialTab: LibraryTab.playlists,
                onImportPlaylist: () {},
              ),
            ),
          ),
        );
        expect(
          find.byKey(const ValueKey<String>('library_import_url_button')),
          findsOneWidget,
        );
        expect(find.text('Importar por URL'), findsOneWidget);

        // AppShell wires LibraryScreen -> ImportPlaylistUrlDialog -> refreshLibrary.
        final int initialListCalls = gateway.listPlaylistsCalls;
        await tester.pumpWidget(
          _wrapWithApp(
            AppShell(
              initialTab: AppTab.library,
              controller: controller,
            ),
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(
          find.byKey(const ValueKey<String>('library_import_url_button')),
        );
        await tester.pumpAndSettle();

        await tester.enterText(
          find.byKey(const ValueKey<String>('import_playlist_url_field')),
          'https://www.youtube.com/playlist?list=PL123',
        );
        await tester.tap(
          find.byKey(const ValueKey<String>('import_playlist_submit_button')),
        );
        await tester.pumpAndSettle();

        expect(
          find.descendant(
            of: find.byType(AlertDialog),
            matching: find.text('Desde URL'),
          ),
          findsOneWidget,
        );
        expect(gateway.listPlaylistsCalls, greaterThan(initialListCalls));

        await tester.tap(
          find.byKey(const ValueKey<String>('import_playlist_done_button')),
        );
        await tester.pumpAndSettle();
        expect(find.text('Desde URL'), findsOneWidget);
      },
    );
  });
}
