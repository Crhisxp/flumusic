import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/artist_screen.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/state_views.dart';
import 'package:flutter/foundation.dart' show Uint8List;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

Track _track({
  required String id,
  required String title,
  String artist = 'Daft Punk',
  String? album,
  String? artworkUrl,
  int durationMs = 200000,
}) {
  return Track(
    id: TrackId(provider: ProviderId.youTube, externalId: id),
    title: title,
    artist: artist,
    album: album,
    durationMs: BigInt.from(durationMs),
    artworkUrl: artworkUrl,
    explicit: false,
  );
}

PlaybackState _playback({
  Track? track,
  PlaybackStatus status = PlaybackStatus.playing,
  int positionMs = 0,
}) {
  return PlaybackState(
    status: status,
    currentTrack: track,
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(positionMs + 5000),
    durationMs: track?.durationMs ?? BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );
}

class _FakeBridge implements PlatformMediaBridge {
  final StreamController<PlatformMediaEvent> _events =
      StreamController<PlatformMediaEvent>.broadcast();

  Future<void> dispose() => _events.close();

  @override
  Future<String?> getAppDataDir() async => null;

  @override
  Future<String> getAppIcon() async => 'vinyl';

  @override
  Future<bool> setAppIcon(String iconKey) async => true;

  @override
  Future<PickedFontFile?> pickFontFile() async => null;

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
  Stream<PlatformMediaEvent> get events => _events.stream;
}

class _CountingPaletteService extends AlbumPaletteService {
  _CountingPaletteService()
      : super(pixelLoader: (_) async => Uint8List(0));

  final List<String> extractedUrls = <String>[];
  final Map<String, AlbumPalette> seeded = <String, AlbumPalette>{};

  @override
  AlbumPalette? getCached(String key) => seeded[key];

  @override
  Future<AlbumPalette> extractForUrl(String url, {String? cacheKey}) async {
    extractedUrls.add(url);
    final AlbumPalette palette = seeded[url] ??
        const AlbumPalette(
          primary: Color(0xFF2E5C8A),
          secondary: Color(0xFF1E3E62),
          accentMuted: Color(0xFF182C42),
        );
    seeded[url] = palette;
    return palette;
  }
}

class _FakeGateway implements FlumusicGateway {
  final StreamController<PlaybackState> _playbackController =
      StreamController<PlaybackState>.broadcast();

  final List<String> fetchLyricsTrackIds = <String>[];
  final List<String> resolveArtworkTrackIds = <String>[];
  final List<(String, String?)> artistDetailCalls = <(String, String?)>[];
  final List<(List<Track>, int)> playTracksCalls = <(List<Track>, int)>[];
  final List<Track> playTrackCalls = <Track>[];

  Future<LyricsPayload> Function(String trackId)? lyricsHandler;
  Future<String?> Function(Track track)? artworkHandler;
  Future<ArtistDetail> Function(String artistName, String? browseId)?
      artistDetailHandler;
  SearchResult nextSearchResult = SearchResult(
    tracks: const <Track>[],
    artists: const <String>[],
    albums: const <String>[],
  );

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
  Future<SearchResult> search({required String query}) async =>
      nextSearchResult;

  @override
  Future<MusicSearchResult> searchMusic({
    required String query,
    required MusicSearchFilter filter,
  }) async =>
      MusicSearchResult(
        songs: nextSearchResult.tracks,
        artists: nextSearchResult.artists
            .map((String name) => ArtistSearchItem(name: name))
            .toList(growable: false),
        albums: nextSearchResult.albums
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
  }) async {
    fetchLyricsTrackIds.add(trackId);
    if (lyricsHandler != null) {
      return lyricsHandler!(trackId);
    }
    return LyricsPayload(
      kind: LyricsKind.synced,
      source: LyricsSource.lrclib,
      lines: <LyricsLine>[
        LyricsLine(startMs: BigInt.zero, text: 'Lyric for $trackId'),
      ],
    );
  }

  @override
  Future<int> getLyricsOffsetMs() async => 0;

  @override
  Future<int> setLyricsOffsetMs({required int offsetMs}) async =>
      offsetMs.clamp(-1500, 1500);

  @override
  Future<String?> resolveTrackArtwork({required Track track}) async {
    resolveArtworkTrackIds.add(track.id.externalId);
    if (artworkHandler != null) {
      return artworkHandler!(track);
    }
    return null;
  }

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
    artistDetailCalls.add((artistName, browseId));
    if (artistDetailHandler != null) {
      return artistDetailHandler!(artistName, browseId);
    }
    return ArtistDetail(
      name: artistName,
      browseId: browseId,
      topTracks: <Track>[
        _track(id: 'art-1', title: 'Around the World', artist: artistName),
        _track(id: 'art-2', title: 'One More Time', artist: artistName),
      ],
      albums: const <ArtistAlbum>[
        ArtistAlbum(
          id: 'alb-1',
          title: 'Discovery',
          year: '2001',
          isSingle: false,
        ),
      ],
      videos: <Track>[
        _track(id: 'vid-1', title: 'Harder Better Video', artist: artistName),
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
    state = _playback(track: track);
    queue = AudioQueue(
      items: <Track>[track],
      currentIndex: BigInt.zero,
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      shuffleOrder: Uint64List(0),
    );
    return state;
  }

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    playTracksCalls.add((tracks, startIndex));
    state = _playback(track: tracks[startIndex]);
    queue = AudioQueue(
      items: tracks,
      currentIndex: BigInt.from(startIndex),
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      shuffleOrder: Uint64List(0),
    );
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

Widget _wrapApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
  );
}

void main() {
  group('M7-D Bloque 2: deferred metadata debounce, stale discard, palette cache',
      () {
    test('rapid track switches cancel intermediate fetchLyrics and resolveTrackArtwork',
        () async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final _CountingPaletteService paletteService = _CountingPaletteService();
      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        paletteService: paletteService,
        metadataDebounce: const Duration(milliseconds: 350),
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });
      await controller.initialize();

      final Track tA = _track(id: 'a', title: 'Track A');
      final Track tB = _track(id: 'b', title: 'Track B');
      final Track tC = _track(id: 'c', title: 'Track C');

      gateway.emitPlayback(_playback(track: tA));
      await Future<void>.delayed(const Duration(milliseconds: 10));
      gateway.emitPlayback(_playback(track: tB));
      await Future<void>.delayed(const Duration(milliseconds: 10));
      gateway.emitPlayback(_playback(track: tC));
      await Future<void>.delayed(const Duration(milliseconds: 10));

      // Before debounce expires, no network lookups should have fired.
      expect(gateway.fetchLyricsTrackIds, isEmpty);
      expect(gateway.resolveArtworkTrackIds, isEmpty);

      await Future<void>.delayed(const Duration(milliseconds: 420));

      expect(gateway.fetchLyricsTrackIds, <String>['c']);
      expect(gateway.resolveArtworkTrackIds, <String>['c']);
      expect(controller.lyricsLines.single.text, 'Lyric for c');
    });

    test('stale lyrics and artwork responses are discarded after track switch',
        () async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final _CountingPaletteService paletteService = _CountingPaletteService();
      final Completer<LyricsPayload> staleLyrics = Completer<LyricsPayload>();
      final Completer<String?> staleArtwork = Completer<String?>();

      gateway.lyricsHandler = (String trackId) {
        if (trackId == 'a') return staleLyrics.future;
        return Future<LyricsPayload>.value(
          LyricsPayload(
            kind: LyricsKind.synced,
            source: LyricsSource.lrclib,
            lines: <LyricsLine>[
              LyricsLine(startMs: BigInt.zero, text: 'Fresh lyric B'),
            ],
          ),
        );
      };
      gateway.artworkHandler = (Track track) {
        if (track.id.externalId == 'a') return staleArtwork.future;
        return Future<String?>.value('https://example.com/b.jpg');
      };

      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        paletteService: paletteService,
        metadataDebounce: const Duration(milliseconds: 20),
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });
      await controller.initialize();

      final Track tA = _track(id: 'a', title: 'Track A');
      final Track tB = _track(id: 'b', title: 'Track B');

      gateway.emitPlayback(_playback(track: tA));
      await Future<void>.delayed(const Duration(milliseconds: 45));
      expect(gateway.fetchLyricsTrackIds, <String>['a']);
      expect(gateway.resolveArtworkTrackIds, <String>['a']);

      // Switch to B while A's network responses are still in flight.
      gateway.emitPlayback(_playback(track: tB));
      await Future<void>.delayed(const Duration(milliseconds: 45));
      expect(controller.lyricsLines.single.text, 'Fresh lyric B');
      expect(
        controller.currentTrackWithArtwork?.artworkUrl,
        'https://example.com/b.jpg',
      );

      // Now complete A's stale responses; B must remain untouched.
      staleLyrics.complete(
        LyricsPayload(
          kind: LyricsKind.synced,
          source: LyricsSource.lrclib,
          lines: <LyricsLine>[
            LyricsLine(startMs: BigInt.zero, text: 'STALE A'),
          ],
        ),
      );
      staleArtwork.complete('https://example.com/stale-a.jpg');
      await Future<void>.delayed(const Duration(milliseconds: 20));

      expect(controller.lyricsLines.single.text, 'Fresh lyric B');
      expect(
        controller.currentTrackWithArtwork?.artworkUrl,
        'https://example.com/b.jpg',
      );
      expect(controller.resolvedArtworkUrlFor(tA), isNull);
    });

    test('cached lyrics/palette apply synchronously and ticks do not recalculate palette',
        () async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final _CountingPaletteService paletteService = _CountingPaletteService();
      const AlbumPalette paletteA = AlbumPalette(
        primary: Color(0xFF1F6F8B),
        secondary: Color(0xFF16425B),
        accentMuted: Color(0xFF122C3C),
      );
      paletteService.seeded['https://example.com/a.jpg'] = paletteA;

      final FlumusicController controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        paletteService: paletteService,
        metadataDebounce: const Duration(milliseconds: 40),
      );
      addTearDown(() async {
        controller.dispose();
        await gateway.dispose();
        await bridge.dispose();
      });
      await controller.initialize();

      final Track tA = _track(
        id: 'a',
        title: 'Track A',
        artworkUrl: 'https://example.com/a.jpg',
      );
      final Track tB = _track(
        id: 'b',
        title: 'Track B',
        artworkUrl: 'https://example.com/uncached-b.jpg',
      );

      gateway.emitPlayback(_playback(track: tA));
      await Future<void>.delayed(Duration.zero);
      // Palette hit is synchronous (0 ms).
      expect(controller.currentPalette, paletteA);
      expect(paletteService.extractedUrls, isEmpty);

      // Progress ticks never recalculate palette.
      for (int pos = 1000; pos <= 5000; pos += 1000) {
        gateway.emitPlayback(_playback(track: tA, positionMs: pos));
      }
      await Future<void>.delayed(const Duration(milliseconds: 70));
      expect(paletteService.extractedUrls, isEmpty);
      expect(controller.lyricsLines.single.text, 'Lyric for a');

      // Switch to B (triggers extraction once), then back to A (cached sync).
      gateway.emitPlayback(_playback(track: tB));
      await Future<void>.delayed(const Duration(milliseconds: 70));
      expect(paletteService.extractedUrls, <String>[
        'https://example.com/uncached-b.jpg',
      ]);

      final int lyricsCallsBeforeReturn = gateway.fetchLyricsTrackIds.length;
      gateway.emitPlayback(_playback(track: tA));
      await Future<void>.delayed(Duration.zero);
      // Lyrics & palette from A are restored immediately without new requests.
      expect(controller.lyricsLines.single.text, 'Lyric for a');
      expect(controller.currentPalette, paletteA);
      await Future<void>.delayed(const Duration(milliseconds: 70));
      expect(gateway.fetchLyricsTrackIds.length, lyricsCallsBeforeReturn);
      expect(paletteService.extractedUrls.length, 1);
    });
  });

  group('M7-D Bloque 3: ArtistScreen and navigation wiring', () {
    testWidgets('shows loading, error with retry, and full content actions',
        (WidgetTester tester) async {
      int attempts = 0;
      final Completer<ArtistDetail> firstCompleter = Completer<ArtistDetail>();
      final Track top1 = _track(id: 'top-1', title: 'Veridis Quo', album: 'Discovery');
      final Track top2 = _track(id: 'top-2', title: 'Digital Love', album: 'Discovery');
      final Track video1 = _track(id: 'vid-1', title: 'Aerodynamic Video');
      final List<Track> playedAll = <Track>[];
      (List<Track>, int)? tappedTrack;
      Track? tappedVideo;

      Future<ArtistDetail> fetcher({
        required String artistName,
        String? browseId,
      }) async {
        attempts++;
        if (attempts == 1) {
          return firstCompleter.future;
        }
        return ArtistDetail(
          name: artistName,
          browseId: browseId,
          topTracks: <Track>[top1, top2],
          albums: const <ArtistAlbum>[
            ArtistAlbum(
              id: 'alb-1',
              title: 'Discovery',
              year: '2001',
              isSingle: false,
            ),
            ArtistAlbum(
              id: 'sin-1',
              title: 'One More Time',
              year: '2000',
              isSingle: true,
            ),
          ],
          videos: <Track>[video1],
        );
      }

      await tester.pumpWidget(
        _wrapApp(
          ArtistScreen(
            artistName: 'Daft Punk',
            fetchArtistDetail: fetcher,
            onPlayAll: playedAll.addAll,
            onTrackTap: (List<Track> tracks, int index) {
              tappedTrack = (tracks, index);
            },
            onVideoTap: (Track video) {
              tappedVideo = video;
            },
          ),
        ),
      );

      // Loading state.
      expect(find.byType(FlumusicSkeletonList), findsOneWidget);

      // Error state.
      firstCompleter.completeError(Exception('offline'));
      await tester.pumpAndSettle();
      expect(find.byType(FlumusicErrorCard), findsOneWidget);

      // Retry loads content.
      await tester.tap(find.text('Retry'));
      await tester.pumpAndSettle();

      expect(find.text('Daft Punk'), findsOneWidget);
      expect(find.text('Top canciones'), findsOneWidget);
      expect(find.text('Álbumes y sencillos'), findsOneWidget);
      expect(find.text('Álbum'), findsOneWidget);
      expect(find.text('Sencillo'), findsOneWidget);
      expect(find.text('2001'), findsOneWidget);
      expect(find.text('2000'), findsOneWidget);

      // Play all button.
      await tester.tap(find.byKey(const ValueKey<String>('artist_play_all_button')));
      await tester.pump();
      expect(playedAll, <Track>[top1, top2]);

      // Tap second top track.
      await tester.tap(find.text('Digital Love'));
      await tester.pump();
      expect(tappedTrack?.$1, <Track>[top1, top2]);
      expect(tappedTrack?.$2, 1);

      // Scroll to Videos section and tap video row.
      await tester.scrollUntilVisible(
        find.text('Videos'),
        150,
        scrollable: find.byType(Scrollable).first,
      );
      expect(find.text('Videos'), findsOneWidget);
      await tester.scrollUntilVisible(
        find.text('Aerodynamic Video'),
        120,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.tap(find.text('Aerodynamic Video'));
      await tester.pump();
      expect(tappedVideo, video1);
    });

    testWidgets('omits empty sections cleanly', (WidgetTester tester) async {
      final ArtistDetail onlyTop = ArtistDetail(
        name: 'Minimal Artist',
        topTracks: <Track>[_track(id: 'm-1', title: 'Only Song', artist: 'Minimal Artist')],
        albums: const <ArtistAlbum>[],
        videos: const <Track>[],
      );

      await tester.pumpWidget(
        _wrapApp(
          ArtistScreen(
            artistName: 'Minimal Artist',
            detail: onlyTop,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Top canciones'), findsOneWidget);
      expect(find.text('Álbumes y sencillos'), findsNothing);
      expect(find.text('Videos'), findsNothing);
    });

    testWidgets('opens ArtistScreen from SearchScreen and NowPlayingScreen in AppShell',
        (WidgetTester tester) async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final Track track = _track(id: 's-1', title: 'Instant Crush', artist: 'Daft Punk');
      gateway.nextSearchResult = SearchResult(
        tracks: <Track>[track],
        artists: const <String>['Daft Punk'],
        albums: const <String>['Random Access Memories'],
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
      gateway.emitPlayback(_playback(track: track));

      await tester.pumpWidget(
        _wrapApp(AppShell(initialTab: AppTab.search, controller: controller)),
      );
      await tester.pumpAndSettle();

      // Search and tap artist row.
      await tester.enterText(find.byType(TextField), 'Daft Punk');
      await tester.pumpAndSettle();
      expect(find.byType(SearchScreen), findsOneWidget);

      await tester.tap(
        find.descendant(
          of: find.byType(SearchScreen),
          matching: find.byIcon(CupertinoIcons.person_fill),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsOneWidget);
      expect(gateway.artistDetailCalls.last.$1, 'Daft Punk');

      // Go back, open NowPlayingScreen, and tap artist link.
      await tester.tap(find.byIcon(CupertinoIcons.chevron_back));
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsNothing);

      await tester.tap(find.byType(MiniPlayer));
      await tester.pumpAndSettle();
      expect(find.byType(NowPlayingScreen), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey<String>('now_playing_artist_link')));
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsOneWidget);
      expect(gateway.artistDetailCalls.length, 2);
    });
  });

  group('M7-D Bloque 4 & 2: SyncedLyricsScreen clean header, swipe-down, enhanced words, RepaintBoundary',
      () {
    testWidgets(
        'has no X close button, closes on artwork tap and header swipe-down, wraps list in RepaintBoundary',
        (WidgetTester tester) async {
      int closeCalls = 0;
      final Track track = _track(id: 'ly-1', title: 'Midnight City');

      await tester.pumpWidget(
        _wrapApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: track,
            lines: <LyricsLine>[
              LyricsLine(startMs: BigInt.zero, text: 'Waiting in a car'),
              LyricsLine(startMs: BigInt.from(3000), text: 'Waiting for a ride'),
            ],
            lyricsKind: LyricsKind.synced,
            positionMs: BigInt.zero,
            onClose: () => closeCalls++,
          ),
        ),
      );
      await tester.pumpAndSettle();

      // No X close button anywhere.
      expect(find.byIcon(CupertinoIcons.xmark), findsNothing);

      // Artwork close control exists with tooltip & semantics.
      final Finder artworkClose =
          find.byKey(const ValueKey<String>('lyrics_header_artwork_close'));
      expect(artworkClose, findsOneWidget);
      expect(find.byTooltip('Volver al reproductor'), findsOneWidget);

      // Tap artwork returns to player.
      await tester.tap(artworkClose);
      await tester.pump();
      expect(closeCalls, 1);

      // Swipe down on header returns to player.
      await tester.fling(
        find.byKey(const ValueKey<String>('lyrics_header_swipe_area')),
        const Offset(0.0, 220.0),
        700.0,
      );
      await tester.pumpAndSettle();
      expect(closeCalls, 2);

      // RepaintBoundary wraps ShaderMask inside SyncedLyricsScreen.
      expect(
        find.ancestor(
          of: find.byType(ShaderMask),
          matching: find.byType(RepaintBoundary),
        ),
        findsWidgets,
      );
    });

    testWidgets('swipe-down at top of lyrics closes without interfering with normal scroll',
        (WidgetTester tester) async {
      int closeCalls = 0;
      final List<LyricsLine> lines = List<LyricsLine>.generate(
        20,
        (int i) => LyricsLine(
          startMs: BigInt.from(i * 3000),
          text: 'Line number $i of the song lyrics',
        ),
      );

      await tester.pumpWidget(
        _wrapApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _track(id: 'ly-scroll', title: 'Long Song'),
            lines: lines,
            lyricsKind: LyricsKind.synced,
            positionMs: BigInt.zero,
            onClose: () => closeCalls++,
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Normal scroll down through lyrics (drag upward) must NOT close.
      await tester.drag(find.byType(ListView), const Offset(0.0, -300.0));
      await tester.pumpAndSettle();
      expect(closeCalls, 0);

      // Scroll back to top.
      await tester.drag(find.byType(ListView), const Offset(0.0, 600.0));
      await tester.pumpAndSettle();
      expect(closeCalls, 0);

      // Now at top (pixels <= 0): deliberate downward swipe closes.
      await tester.fling(
        find.byType(ListView),
        const Offset(0.0, 260.0),
        700.0,
      );
      await tester.pumpAndSettle();
      expect(closeCalls, 1);
    });

    testWidgets('enhanced lyrics render sung, active, and upcoming words with smooth contrast',
        (WidgetTester tester) async {
      final ValueNotifier<int> pos = ValueNotifier<int>(550);
      addTearDown(pos.dispose);

      await tester.pumpWidget(
        _wrapApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _track(id: 'ly-enh', title: 'Enhanced Song'),
            lines: <LyricsLine>[
              LyricsLine(
                startMs: BigInt.zero,
                endMs: BigInt.from(1500),
                text: 'One Two Three',
                words: <LyricsWord>[
                  LyricsWord(
                    startMs: BigInt.zero,
                    endMs: BigInt.from(400),
                    text: 'One ',
                  ),
                  LyricsWord(
                    startMs: BigInt.from(400),
                    endMs: BigInt.from(900),
                    text: 'Two ',
                  ),
                  LyricsWord(
                    startMs: BigInt.from(900),
                    endMs: BigInt.from(1400),
                    text: 'Three',
                  ),
                ],
              ),
            ],
            lyricsKind: LyricsKind.enhanced,
            positionMsListenable: pos,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
        findsOneWidget,
      );
      final ShaderMask mask = tester.widget<ShaderMask>(
        find.byKey(const ValueKey<String>('lyrics_karaoke_shader_mask_0')),
      );
      expect(mask.blendMode, BlendMode.dstIn);
      expect(find.byType(ImageFiltered), findsNothing);

      final List<ParsedLyricWord> parsedWords = const <ParsedLyricWord>[
        ParsedLyricWord(startMs: 0, endMs: 400, text: 'One '),
        ParsedLyricWord(startMs: 400, endMs: 900, text: 'Two '),
        ParsedLyricWord(startMs: 900, endMs: 1400, text: 'Three'),
      ];
      // At 550ms: 'One ' (4) + (150/500)*4 ('Two ') = 5.2 / 13.
      expect(
        computeEnhancedLineProgress(parsedWords, 550),
        closeTo(5.2 / 13.0, 0.001),
      );
      expect(computeEnhancedLineProgress(parsedWords, 0), 0.0);
      expect(computeEnhancedLineProgress(parsedWords, 1400), 1.0);
    });

    testWidgets('NowPlayingScreen wraps artwork and scrubber in RepaintBoundary',
        (WidgetTester tester) async {
      final Track track = _track(id: 'np-1', title: 'Test Track');
      await tester.pumpWidget(
        _wrapApp(
          NowPlayingScreen(
            playbackState: _playback(track: track, positionMs: 12000),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.ancestor(
          of: find.byType(AspectRatio),
          matching: find.byType(RepaintBoundary),
        ),
        findsWidgets,
      );
      expect(
        find.ancestor(
          of: find.byType(Slider),
          matching: find.byType(RepaintBoundary),
        ),
        findsWidgets,
      );
    });
  });
}
