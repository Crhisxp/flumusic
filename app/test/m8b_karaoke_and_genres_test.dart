import 'dart:async';

import 'package:flumusic/screens/album_screen.dart';
import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

Track _track({
  required String id,
  required String title,
  String artist = 'Artist',
  int durationMs = 200000,
}) =>
    Track(
      id: TrackId(provider: ProviderId.youTube, externalId: id),
      title: title,
      artist: artist,
      durationMs: BigInt.from(durationMs),
      explicit: false,
    );

Widget _wrapApp(Widget child) => MaterialApp(
      theme: FlumusicTheme.dark(),
      home: child,
    );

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

  int listGenresCalls = 0;
  final List<(String, String?)> browseGenreCalls = <(String, String?)>[];
  final List<String> fetchAlbumCalls = <String>[];

  List<MusicGenreCategory> remoteGenres = const <MusicGenreCategory>[
    MusicGenreCategory(title: 'Rock', params: 'ggMPOg1uX0V6c2hQ'),
  ];

  GenreBrowseResult? nextBrowseResult;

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
  Future<List<MusicGenreCategory>> listMusicGenres() async {
    listGenresCalls++;
    return remoteGenres;
  }

  @override
  Future<GenreBrowseResult> browseMusicGenre({
    required String genreLabel,
    String? params,
  }) async {
    browseGenreCalls.add((genreLabel, params));
    return nextBrowseResult ??
        GenreBrowseResult(
          title: genreLabel,
          playlists: const <GenrePlaylistItem>[],
          albums: const <AlbumSearchItem>[],
          songs: const <Track>[],
          usedFallbackSearch: false,
        );
  }

  @override
  Future<AlbumDetail> fetchAlbumDetail({required String browseId}) async {
    fetchAlbumCalls.add(browseId);
    return AlbumDetail(
      browseId: browseId,
      title: 'Rock Essentials',
      artist: 'YouTube Music',
      tracks: <Track>[_track(id: 'pl-t1', title: 'Track One')],
    );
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
  Stream<PlaybackState> subscribePlaybackState() => _playbackController.stream;
}

void main() {
  group('M8-B Bloque 2: Karaoke ShaderMask sweep, gaps & backing vocals', () {
    test('computeEnhancedLineProgress interpolates monotonically and aligns with offsets',
        () {
      const List<ParsedLyricWord> words = <ParsedLyricWord>[
        ParsedLyricWord(startMs: 1000, endMs: 2000, text: 'Hello '), // 6 chars
        ParsedLyricWord(startMs: 2000, endMs: 3000, text: 'world '), // 6 chars
        ParsedLyricWord(startMs: 3000, endMs: 4000, text: 'tonight'), // 7 chars
      ];
      // Total = 19 chars.
      expect(computeEnhancedLineProgress(const <ParsedLyricWord>[], 1000), 0.0);
      expect(computeEnhancedLineProgress(words, 500), 0.0);
      expect(computeEnhancedLineProgress(words, 1000), 0.0);
      expect(computeEnhancedLineProgress(words, 1500), closeTo(3.0 / 19.0, 1e-6));
      expect(computeEnhancedLineProgress(words, 2000), closeTo(6.0 / 19.0, 1e-6));
      expect(computeEnhancedLineProgress(words, 2500), closeTo(9.0 / 19.0, 1e-6));
      expect(
        computeEnhancedLineProgress(words, 3500),
        closeTo(15.5 / 19.0, 1e-6),
      );
      expect(computeEnhancedLineProgress(words, 4000), 1.0);
      expect(computeEnhancedLineProgress(words, 5000), 1.0);

      double prev = 0.0;
      for (int ms = 1000; ms <= 4000; ms += 100) {
        final double next = computeEnhancedLineProgress(words, ms);
        expect(next, greaterThanOrEqualTo(prev));
        prev = next;
      }

      // Offset alignment check: raw 1400ms + 600ms offset == 2000ms (end of 'Hello ').
      expect(
        computeEnhancedLineProgress(words, 1400 + 600),
        closeTo(6.0 / 19.0, 1e-6),
      );
    });

    test('isBackingVocalLine matches parenthetical TTML x-bg convention', () {
      expect(isBackingVocalLine('(Ooh, yeah)'), isTrue);
      expect(isBackingVocalLine('  (a)  '), isTrue);
      expect(isBackingVocalLine('()'), isFalse);
      expect(isBackingVocalLine('Normal lyric line'), isFalse);
      expect(isBackingVocalLine('(Unclosed backing vocal'), isFalse);
    });

    testWidgets(
      'enhanced karaoke uses RepaintBoundary + ShaderMask sweep with zero ImageFiltered and supports wrapped lines',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(360, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.reset);

        final ValueNotifier<int> pos = ValueNotifier<int>(1500);
        addTearDown(pos.dispose);

        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            endMs: BigInt.from(6000),
            text:
                'This is a long wrapped enhanced lyric line that sweeps smoothly across rows',
            words: <LyricsWord>[
              LyricsWord(
                startMs: BigInt.from(1000),
                endMs: BigInt.from(2500),
                text: 'This is a long wrapped ',
              ),
              LyricsWord(
                startMs: BigInt.from(2500),
                endMs: BigInt.from(4500),
                text: 'enhanced lyric line that ',
              ),
              LyricsWord(
                startMs: BigInt.from(4500),
                endMs: BigInt.from(6000),
                text: 'sweeps smoothly across rows',
              ),
            ],
          ),
        ];

        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'k-1', title: 'Sweep Song'),
              lines: lines,
              lyricsKind: LyricsKind.enhanced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        expect(find.byType(ImageFiltered), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_shader_mask_0')),
          findsOneWidget,
        );
        // Wrapped across multiple visual lines -> multiple per-line ShaderMasks.
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_shader_mask_1')),
          findsOneWidget,
        );
        final ShaderMask firstMask = tester.widget<ShaderMask>(
          find.byKey(const ValueKey<String>('lyrics_karaoke_shader_mask_0')),
        );
        expect(firstMask.blendMode, BlendMode.dstIn);

        // Same Text widget instance reused across position updates (zero rebuilds).
        final Text textBefore = tester.widget<Text>(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('lyrics_karaoke_shader_mask_0'),
            ),
            matching: find.byType(Text),
          ),
        );
        pos.value = 3200;
        await tester.pump();
        final Text textAfter = tester.widget<Text>(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('lyrics_karaoke_shader_mask_0'),
            ),
            matching: find.byType(Text),
          ),
        );
        expect(identical(textBefore, textAfter), isTrue);
      },
    );

    testWidgets(
      'intro and >= 4s gap dots collapse to height 0 when inactive, keep activeIndex == -1 during intro, and hold clock on loading/buffering',
      (WidgetTester tester) async {
        expect(kInstrumentalGapThresholdMs, 4000);
        final ValueNotifier<int> pos = ValueNotifier<int>(2000);
        addTearDown(pos.dispose);

        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(4000),
            endMs: BigInt.from(7000),
            text: 'First line after 4s intro',
          ),
          LyricsLine(
            startMs: BigInt.from(11000),
            endMs: BigInt.from(14000),
            text: 'Second line after 4s break',
          ),
        ];

        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'g-1', title: 'Gap Song'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.loading,
              bufferedMs: BigInt.zero,
            ),
          ),
        );

        // During loading at 2000ms (inside intro): intro dots expanded, clock held (does not advance).
        expect(
          tester
              .getSize(find.byKey(const ValueKey<String>('instrumental_dots_0')))
              .height,
          greaterThan(0.0),
        );
        expect(
          tester
              .getSize(find.byKey(const ValueKey<String>('instrumental_dots_1')))
              .height,
          0.0,
        );
        expect(computeActiveLyricIndex(lines, 2000), -1);

        for (int i = 0; i < 30; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }
        // Still holding inside intro after 3s elapsed in loading status.
        final AnimatedOpacity firstLineLoading = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('First line after 4s intro'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(firstLineLoading.opacity, closeTo(0.52, 0.01));

        // Enter buffering status -> still holding inside intro.
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'g-1', title: 'Gap Song'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.buffering,
              bufferedMs: BigInt.from(500),
            ),
          ),
        );
        for (int i = 0; i < 30; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }
        expect(
          tester
              .getSize(find.byKey(const ValueKey<String>('instrumental_dots_0')))
              .height,
          greaterThan(0.0),
        );

        // Move past intro to line 0 (4500ms) with paused explicit seek: intro dots collapse to height 0.0.
        pos.value = 4500;
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'g-1', title: 'Gap Song'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.paused,
              playbackDiscontinuity: 1,
            ),
          ),
        );
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 280));
        final Finder introDotsFinder = find.byKey(
          const ValueKey<String>('instrumental_dots_0'),
          skipOffstage: false,
        );
        expect(tester.getSize(introDotsFinder).height, 0.0);
        expect(
          tester
              .getSize(find.byKey(const ValueKey<String>('instrumental_dots_1')))
              .height,
          0.0,
        );

        // Move inside mid-song 4s break (8000ms): second dots expand (> 0.0).
        pos.value = 8000;
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 280));
        expect(
          tester
              .getSize(find.byKey(const ValueKey<String>('instrumental_dots_1')))
              .height,
          greaterThan(0.0),
        );
      },
    );

    testWidgets(
      'backing vocal lines render smaller, italic, and slightly softer than lead vocals',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            endMs: BigInt.from(4000),
            text: 'Lead vocal line',
          ),
          LyricsLine(
            startMs: BigInt.from(4000),
            endMs: BigInt.from(7000),
            text: '(Ooh, yeah)',
          ),
        ];

        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'bv-1', title: 'Harmony'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(1500),
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        final Text leadText = tester.widget<Text>(find.text('Lead vocal line'));
        final Text bgText = tester.widget<Text>(find.text('(Ooh, yeah)'));

        expect(bgText.style?.fontStyle, FontStyle.italic);
        expect(
          bgText.style!.fontSize!,
          lessThan(leadText.style!.fontSize!),
        );

        final AnimatedOpacity bgOpacity = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('(Ooh, yeah)'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(bgOpacity.opacity, closeTo(0.42, 0.01));

        // Now activate the backing vocal line directly (pos = 4500ms).
        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(id: 'bv-1', title: 'Harmony'),
              lines: lines,
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.from(4500),
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );
        final AnimatedOpacity activeBgOpacity = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('(Ooh, yeah)'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(activeBgOpacity.opacity, closeTo(0.86, 0.01));
      },
    );
  });

  group('M8-B Bloque 3: Real YouTube Music genre browse flow', () {
    testWidgets(
      'tapping genre loads curated playlists/songs/albums, playlist tap opens AlbumScreen, back button returns to grid',
      (WidgetTester tester) async {
        final _FakeGateway gateway = _FakeGateway();
        final _FakeBridge bridge = _FakeBridge();
        gateway.nextBrowseResult = GenreBrowseResult(
          title: 'Rock',
          playlists: const <GenrePlaylistItem>[
            GenrePlaylistItem(
              browseId: 'VL_rock_essentials',
              title: 'Rock Essentials',
              subtitle: 'YouTube Music',
            ),
          ],
          songs: <Track>[
            _track(id: 'r-s1', title: 'Bohemian Track', artist: 'Queen'),
          ],
          albums: const <AlbumSearchItem>[
            AlbumSearchItem(
              browseId: 'MPREb_rock_alb',
              title: 'Classic Rock LP',
              artist: 'Legend Band',
              year: '1975',
              isSingle: false,
            ),
          ],
          usedFallbackSearch: false,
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
        await tester.pumpWidget(
          _wrapApp(AppShell(initialTab: AppTab.search, controller: controller)),
        );
        await tester.pumpAndSettle();

        expect(gateway.listGenresCalls, 1);
        expect(controller.musicGenres.single.title, 'Rock');

        // Tap Rock genre card -> calls browseMusicGenre with matched remote params.
        await tester.ensureVisible(find.text('Rock'));
        await tester.tap(find.text('Rock'));
        await tester.pumpAndSettle();

        expect(gateway.browseGenreCalls, <(String, String?)>[
          ('Rock', 'ggMPOg1uX0V6c2hQ'),
        ]);
        expect(find.text('Playlists y mixes'), findsOneWidget);
        expect(find.text('Rock Essentials'), findsOneWidget);
        expect(find.text('Canciones destacadas'), findsOneWidget);
        expect(find.text('Bohemian Track'), findsOneWidget);
        expect(find.text('Álbumes'), findsOneWidget);
        expect(find.text('Classic Rock LP'), findsOneWidget);

        // Tap curated playlist -> opens AlbumScreen via _openWiredAlbum.
        await tester.tap(find.text('Rock Essentials'));
        await tester.pumpAndSettle();
        expect(find.byType(AlbumScreen), findsOneWidget);
        expect(gateway.fetchAlbumCalls, <String>['VL_rock_essentials']);

        // Pop AlbumScreen back to genre browse view.
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
        expect(find.byType(AlbumScreen), findsNothing);
        expect(find.byType(SearchScreen), findsOneWidget);
        expect(find.text('Playlists y mixes'), findsOneWidget);

        // Tap back button -> returns cleanly to the genre grid.
        await tester.tap(
          find.byKey(const ValueKey<String>('genre_browse_back_button')),
        );
        await tester.pumpAndSettle();
        expect(controller.isBrowsingGenre, isFalse);
        expect(
          find.byKey(const ValueKey<String>('search_genres_grid')),
          findsOneWidget,
        );
      },
    );
  });
}
