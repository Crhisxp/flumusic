import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
import 'package:flumusic/screens/album_screen.dart';
import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/artist_screen.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/mini_player.dart';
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
  bool shuffleEnabled = false,
}) =>
    PlaybackState(
      status: track == null ? PlaybackStatus.idle : status,
      currentTrack: track,
      positionMs: BigInt.from(positionMs),
      bufferedMs: BigInt.from(positionMs),
      durationMs: BigInt.from(durationMs),
      repeatMode: RepeatMode.off,
      shuffleEnabled: shuffleEnabled,
      audioFocusDucked: false,
      outputLatencyMs: 0,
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
  final List<String> albumDetailCalls = <String>[];
  final List<(String, String?)> artistDetailCalls = <(String, String?)>[];
  final List<Track> playTrackCalls = <Track>[];
  final List<(List<Track>, int)> playTracksCalls = <(List<Track>, int)>[];
  final List<BigInt> seekCalls = <BigInt>[];
  final List<bool> shuffleCalls = <bool>[];
  final List<(Track, PlaybackMediaMode)> counterpartCalls =
      <(Track, PlaybackMediaMode)>[];

  MusicSearchResult nextMusicResult = const MusicSearchResult(
    songs: <Track>[],
    artists: <ArtistSearchItem>[],
    albums: <AlbumSearchItem>[],
    videos: <Track>[],
  );
  AlbumDetail Function(String browseId)? albumDetailHandler;
  ArtistDetail Function(String artistName, String? browseId)?
      artistDetailHandler;
  Future<TrackCounterpart?> Function(Track track, PlaybackMediaMode targetMode)?
      counterpartHandler;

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
    albumDetailCalls.add(browseId);
    if (albumDetailHandler != null) {
      return albumDetailHandler!(browseId);
    }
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
  }) async {
    counterpartCalls.add((track, targetMode));
    if (counterpartHandler != null) {
      return counterpartHandler!(track, targetMode);
    }
    return null;
  }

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
    artistDetailCalls.add((artistName, browseId));
    if (artistDetailHandler != null) {
      return artistDetailHandler!(artistName, browseId);
    }
    return ArtistDetail(
      name: artistName,
      browseId: browseId,
      avatarUrl: 'https://example.com/artist.jpg',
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
        _track(id: 'art-v1', title: 'Around the World (Official Video)', artist: artistName),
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
    state = _playback(
      track: track,
      positionMs: 0,
      durationMs: track.durationMs.toInt(),
      shuffleEnabled: state.shuffleEnabled,
    );
    _playbackController.add(state);
    return state;
  }

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    playTracksCalls.add((tracks, startIndex));
    queue = AudioQueue(
      items: tracks,
      currentIndex: BigInt.from(startIndex),
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: Uint64List(0),
    );
    final Track selected = tracks[startIndex];
    state = _playback(
      track: selected,
      durationMs: selected.durationMs.toInt(),
      shuffleEnabled: state.shuffleEnabled,
    );
    _playbackController.add(state);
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
  Future<PlaybackState> seek({required BigInt positionMs}) async {
    seekCalls.add(positionMs);
    state = PlaybackState(
      status: state.status,
      currentTrack: state.currentTrack,
      positionMs: positionMs,
      bufferedMs: positionMs,
      durationMs: state.durationMs,
      queueIndex: state.queueIndex,
      repeatMode: state.repeatMode,
      shuffleEnabled: state.shuffleEnabled,
      audioFocusDucked: state.audioFocusDucked,
      outputLatencyMs: state.outputLatencyMs,
    );
    _playbackController.add(state);
    return state;
  }

  @override
  Future<PlaybackState> setRepeatMode({required RepeatMode mode}) async =>
      state;

  @override
  Future<PlaybackState> setShuffle({required bool enabled}) async {
    shuffleCalls.add(enabled);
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
    );
    return state;
  }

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
  group('M7-E Bloque 1: SearchScreen musical', () {
    testWidgets(
        'renders 5 Spanish chips, Resultado principal, circular artist avatar, and dispatches all taps',
        (WidgetTester tester) async {
      final Track song = _track(id: 'song-1', title: 'Instant Crush');
      final Track video = _track(
        id: 'vid-1',
        title: 'Instant Crush (Official Video)',
        durationMs: 340000,
      );
      const ArtistSearchItem artist = ArtistSearchItem(
        name: 'Daft Punk',
        browseId: 'UC-daft',
        subscribers: '10M suscriptores',
      );
      const AlbumSearchItem album = AlbumSearchItem(
        browseId: 'MPREb_ram',
        title: 'Random Access Memories',
        artist: 'Daft Punk',
        year: '2013',
        isSingle: false,
      );

      ArtistSearchItem? tappedArtist;
      AlbumSearchItem? tappedAlbum;
      Track? tappedSong;
      Track? tappedVideo;

      await tester.pumpWidget(
        _wrapApp(
          Scaffold(
            body: SearchScreen(
              state: FlumusicViewState.active,
              musicSearchResult: MusicSearchResult(
                topResult: const TopSearchResult(
                  kind: MusicSearchItemKind.artist,
                  title: 'Daft Punk',
                  subtitle: 'Artista · 10M suscriptores',
                  artist: artist,
                ),
                songs: <Track>[song],
                artists: const <ArtistSearchItem>[artist],
                albums: const <AlbumSearchItem>[album],
                videos: <Track>[video],
              ),
              onArtistItemTap: (ArtistSearchItem a) => tappedArtist = a,
              onAlbumTap: (AlbumSearchItem a) => tappedAlbum = a,
              onTrackTap: (Track t) => tappedSong = t,
              onVideoTap: (Track v) => tappedVideo = v,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 5 filter chips.
      expect(find.text('Todo'), findsOneWidget);
      expect(find.text('Canciones'), findsAtLeastNWidgets(1));
      expect(find.text('Artistas'), findsAtLeastNWidgets(1));
      expect(find.text('Álbumes'), findsAtLeastNWidgets(1));
      expect(find.text('Videos'), findsAtLeastNWidgets(1));

      // Top result card & circular avatar (ClipOval).
      expect(find.text('Resultado principal'), findsOneWidget);
      expect(
        find.byKey(const ValueKey<String>('search_top_result_card')),
        findsOneWidget,
      );
      expect(find.byType(ClipOval), findsAtLeastNWidgets(2));

      // Tap top result (artist).
      await tester.tap(
        find.byKey(const ValueKey<String>('search_top_result_card')),
      );
      await tester.pump();
      expect(tappedArtist?.browseId, 'UC-daft');

      // Tap song.
      await tester.ensureVisible(find.text('Instant Crush'));
      await tester.tap(find.text('Instant Crush'));
      await tester.pump();
      expect(tappedSong?.id.externalId, 'song-1');

      // Tap album.
      await tester.ensureVisible(find.text('Random Access Memories'));
      await tester.tap(find.text('Random Access Memories'));
      await tester.pump();
      expect(tappedAlbum?.browseId, 'MPREb_ram');

      // Tap video.
      await tester.ensureVisible(find.text('Instant Crush (Official Video)'));
      await tester.tap(find.text('Instant Crush (Official Video)'));
      await tester.pump();
      expect(tappedVideo?.id.externalId, 'vid-1');
    });

    test(
        'FlumusicController.setSearchFilter triggers immediate searchMusic with mapped filter',
        () async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      gateway.nextMusicResult = MusicSearchResult(
        songs: <Track>[_track(id: 's1', title: 'Lose Yourself to Dance')],
        artists: const <ArtistSearchItem>[
          ArtistSearchItem(name: 'Daft Punk', browseId: 'UC-daft'),
        ],
        albums: const <AlbumSearchItem>[],
        videos: const <Track>[],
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
      controller.onSearchQueryChanged('Daft Punk');
      await Future<void>.delayed(Duration.zero);

      expect(gateway.searchMusicCalls.last, ('Daft Punk', MusicSearchFilter.all));

      controller.setSearchFilter(SearchFilter.videos);
      await Future<void>.delayed(Duration.zero);
      expect(
        gateway.searchMusicCalls.last,
        ('Daft Punk', MusicSearchFilter.videos),
      );

      // Fetching artist detail caches avatar and enriches subsequent searches.
      await controller.fetchArtistDetail('Daft Punk', browseId: 'UC-daft');
      controller.setSearchFilter(SearchFilter.artists);
      await Future<void>.delayed(Duration.zero);
      expect(
        controller.musicSearchResult?.artists.single.avatarUrl,
        'https://example.com/artist.jpg',
      );
    });
  });

  group('M7-E Bloque 2: AlbumScreen y navegación', () {
    testWidgets(
        'renders album header, tappable artist, Play All, Shuffle, numbered tracks, and error retry',
        (WidgetTester tester) async {
      int fetchCount = 0;
      List<Track>? playedAll;
      List<Track>? shuffled;
      (List<Track>, int)? tappedRow;
      (String, String?)? tappedArtist;

      final AlbumDetail detail = AlbumDetail(
        browseId: 'MPREb_discovery',
        title: 'Discovery',
        artist: 'Daft Punk',
        artistBrowseId: 'UC-daft',
        year: '2001',
        tracks: <Track>[
          _track(id: 't1', title: 'One More Time', durationMs: 320000),
          _track(id: 't2', title: 'Aerodynamic', durationMs: 212000),
        ],
      );

      await tester.pumpWidget(
        _wrapApp(
          AlbumScreen(
            browseId: 'MPREb_discovery',
            initialTitle: 'Discovery',
            fetchAlbumDetail: (String id) async {
              fetchCount++;
              if (fetchCount == 1) {
                throw Exception('boom');
              }
              return detail;
            },
            onPlayAll: (List<Track> tracks) => playedAll = tracks,
            onShufflePlay: (List<Track> tracks) => shuffled = tracks,
            onTrackTap: (List<Track> tracks, int index) =>
                tappedRow = (tracks, index),
            onArtistTap: (String name, String? browseId) =>
                tappedArtist = (name, browseId),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // First fetch fails -> FlumusicErrorCard + retry.
      expect(find.byType(FlumusicErrorCard), findsOneWidget);
      await tester.tap(find.text('Retry'));
      await tester.pumpAndSettle();

      expect(fetchCount, 2);
      expect(find.text('Discovery'), findsOneWidget);
      expect(find.text('2001 · 2 canciones'), findsOneWidget);
      expect(find.text('1'), findsOneWidget);
      expect(find.text('2'), findsOneWidget);
      expect(find.text('5:20'), findsOneWidget);
      expect(find.text('3:32'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey<String>('album_artist_link')));
      await tester.pump();
      expect(tappedArtist, ('Daft Punk', 'UC-daft'));

      await tester.tap(
        find.byKey(const ValueKey<String>('album_play_all_button')),
      );
      await tester.pump();
      expect(playedAll?.length, 2);

      await tester.tap(
        find.byKey(const ValueKey<String>('album_shuffle_button')),
      );
      await tester.pump();
      expect(shuffled?.length, 2);

      await tester.ensureVisible(find.text('Aerodynamic'));
      await tester.tap(find.text('Aerodynamic'));
      await tester.pump();
      expect(tappedRow?.$2, 1);
    });

    testWidgets(
        'opens AlbumScreen from SearchScreen and from ArtistScreen in AppShell',
        (WidgetTester tester) async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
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
      expect(gateway.albumDetailCalls.last, 'MPREb_discovery');

      // Tap artist inside AlbumScreen -> opens ArtistScreen.
      await tester.tap(find.byKey(const ValueKey<String>('album_artist_link')));
      await tester.pumpAndSettle();
      expect(find.byType(ArtistScreen), findsOneWidget);

      // Tap album card inside ArtistScreen -> opens AlbumScreen again.
      // Scroll above the persistent bottom navigation bar overlay.
      await tester.drag(find.byType(CustomScrollView), const Offset(0, -200));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Discovery'));
      await tester.pumpAndSettle();
      expect(find.byType(AlbumScreen), findsOneWidget);
      expect(gateway.albumDetailCalls.length, 2);
    });
  });

  group('M7-E Bloque 3: Canción | Video en NowPlayingScreen y controlador', () {
    test(
        'switchMediaMode swaps to verified counterpart keeping positionMs and handles missing counterpart without cutting audio',
        () async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final Track song = _track(id: 'song-1', title: 'Starboy', artist: 'The Weeknd');
      final Track video = _track(
        id: 'video-1',
        title: 'Starboy (Official Video)',
        artist: 'The Weeknd',
        artworkUrl: 'https://example.com/thumb16x9.jpg',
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
      await controller.playTrack(song);
      gateway.emitPlayback(_playback(track: song, positionMs: 42500));

      // Missing counterpart -> does not cut audio, sets notice, returns false.
      gateway.counterpartHandler = (_, __) async => null;
      final bool failedSwitch =
          await controller.switchMediaMode(PlaybackMediaMode.video);
      expect(failedSwitch, isFalse);
      expect(controller.activeMediaMode, PlaybackMediaMode.song);
      expect(controller.playbackState.currentTrack?.id, song.id);
      expect(controller.mediaModeNotice, isNotNull);
      expect(gateway.playTrackCalls.length, 1);

      // Verified counterpart -> switches to video, keeps positionMs, caches reverse.
      gateway.counterpartHandler = (Track track, PlaybackMediaMode mode) async {
        if (mode == PlaybackMediaMode.video) {
          return TrackCounterpart(
            mode: PlaybackMediaMode.video,
            track: video,
            videoThumbnailUrl: 'https://example.com/video-hq.jpg',
          );
        }
        return null;
      };

      final bool okToVideo =
          await controller.switchMediaMode(PlaybackMediaMode.video);
      expect(okToVideo, isTrue);
      expect(controller.activeMediaMode, PlaybackMediaMode.video);
      expect(
        controller.videoPreviewThumbnailUrl,
        'https://example.com/video-hq.jpg',
      );
      expect(controller.mediaModeNotice, isNull);
      expect(controller.playbackState.currentTrack?.id, video.id);
      expect(gateway.seekCalls.last, BigInt.from(42500));

      // Toggling back to song uses cached reverse counterpart (no extra gateway call).
      final int callsBefore = gateway.counterpartCalls.length;
      final bool okToSong =
          await controller.switchMediaMode(PlaybackMediaMode.song);
      expect(okToSong, isTrue);
      expect(controller.activeMediaMode, PlaybackMediaMode.song);
      expect(controller.playbackState.currentTrack?.id, song.id);
      expect(gateway.counterpartCalls.length, callsBefore);
    });

    testWidgets(
        'NowPlayingScreen shows Canción | Video toggle, switches aspect ratio 1:1 <-> 16:9, and renders notice',
        (WidgetTester tester) async {
      final _FakeGateway gateway = _FakeGateway();
      final _FakeBridge bridge = _FakeBridge();
      final Track song = _track(id: 'np-s1', title: 'Get Lucky');
      final Track video = _track(id: 'np-v1', title: 'Get Lucky (Video)');
      gateway.counterpartHandler = (_, PlaybackMediaMode mode) async =>
          mode == PlaybackMediaMode.video
              ? TrackCounterpart(
                  mode: PlaybackMediaMode.video,
                  track: video,
                  videoThumbnailUrl: 'https://example.com/video.jpg',
                )
              : null;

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
      await controller.playTrack(song);

      await tester.pumpWidget(
        _wrapApp(AppShell(initialTab: AppTab.home, controller: controller)),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byType(MiniPlayer));
      await tester.pumpAndSettle();

      expect(find.byType(NowPlayingScreen), findsOneWidget);
      expect(
        find.byKey(const ValueKey<String>('now_playing_media_mode_toggle')),
        findsOneWidget,
      );

      // Default mode is Canción (1:1).
      AspectRatio ratio = tester.widget<AspectRatio>(find.byType(AspectRatio));
      expect(ratio.aspectRatio, 1.0);

      // Tap Video -> switches to 16:9 and shows Video badge.
      await tester.tap(find.text('Video'));
      await tester.pumpAndSettle();
      ratio = tester.widget<AspectRatio>(find.byType(AspectRatio));
      expect(ratio.aspectRatio, closeTo(16.0 / 9.0, 0.001));
      expect(find.byIcon(CupertinoIcons.videocam_fill), findsOneWidget);

      // Render standalone notice state in a fresh root widget.
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpWidget(
        _wrapApp(
          NowPlayingScreen(
            key: const ValueKey<String>('standalone_notice_np'),
            playbackState: _playback(track: song),
            mediaMode: PlaybackMediaMode.song,
            mediaModeNotice:
                'No hay versión de video verificada para esta pista',
            onSwitchMediaMode: (_) {},
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey<String>('now_playing_media_mode_notice')),
        findsOneWidget,
      );
      expect(
        find.text('No hay versión de video verificada para esta pista'),
        findsOneWidget,
      );
    });
  });
}
