import 'dart:async';

import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/state/native_audio_player_bridge.dart';
import 'package:flumusic/state/platform_media_bridge.dart';
import 'package:flumusic/state/playback_error_formatter.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

Track _track({
  required String id,
  required String title,
  String artist = 'Artist',
  String? album = 'Album',
  int durationMs = 200000,
  String? artworkUrl = 'https://example.com/art.jpg',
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

ResolvedStreamSource _resolved({
  required TrackId trackId,
  String url = 'https://rr1.googlevideo.com/videoplayback?id=1',
  String mimeType = 'audio/mp4',
  List<(String, String)> headers = const <(String, String)>[
    ('User-Agent', 'Mozilla/5.0 FlumusicTest'),
    ('Referer', 'https://music.youtube.com/'),
  ],
  String? winningClient = 'IOS',
  String ipMode = 'auto',
  int durationMs = 200000,
}) {
  return ResolvedStreamSource(
    trackId: trackId,
    url: url,
    mimeType: mimeType,
    headers: headers,
    codec: AudioCodec.aac,
    quality: AudioQuality.high,
    bitrateKbps: 128,
    sampleRateHz: 44100,
    channels: 2,
    durationMs: BigInt.from(durationMs),
    winningClient: winningClient,
    ipMode: ipMode,
  );
}

class _LoadAndPlayCall {
  const _LoadAndPlayCall({
    required this.url,
    required this.headers,
    required this.startPositionMs,
    required this.metadata,
    this.mimeType,
    this.ipMode = 'auto',
    this.winningClient,
    this.autoPlay = true,
  });

  final String url;
  final Map<String, String> headers;
  final int startPositionMs;
  final Track metadata;
  final String? mimeType;
  final String ipMode;
  final String? winningClient;
  final bool autoPlay;
}

class _FakeNativeAudioPlayerBridge implements NativeAudioPlayerBridge {
  _FakeNativeAudioPlayerBridge({this.supported = true});

  final bool supported;
  final StreamController<NativeAudioPlayerEvent> _events =
      StreamController<NativeAudioPlayerEvent>.broadcast();

  final List<_LoadAndPlayCall> loadCalls = <_LoadAndPlayCall>[];
  final List<int> seekCalls = <int>[];
  final List<double> volumeCalls = <double>[];
  int playCalls = 0;
  int pauseCalls = 0;
  int stopCalls = 0;
  int getStateCalls = 0;
  NativeAudioPlayerEvent? currentNativeState;

  void emit(NativeAudioPlayerEvent event) => _events.add(event);

  Future<void> dispose() => _events.close();

  @override
  Future<bool> isSupported() async => supported;

  @override
  Future<NativeAudioPlayerEvent?> getState() async {
    getStateCalls++;
    return currentNativeState;
  }

  @override
  Future<void> loadAndPlay({
    required String url,
    required Map<String, String> headers,
    required int startPositionMs,
    required Track metadata,
    String? mimeType,
    String ipMode = 'auto',
    String? winningClient,
    bool autoPlay = true,
  }) async {
    loadCalls.add(
      _LoadAndPlayCall(
        url: url,
        headers: Map<String, String>.from(headers),
        startPositionMs: startPositionMs,
        metadata: metadata,
        mimeType: mimeType,
        ipMode: ipMode,
        winningClient: winningClient,
        autoPlay: autoPlay,
      ),
    );
  }

  @override
  Future<void> play() async {
    playCalls++;
  }

  @override
  Future<void> pause() async {
    pauseCalls++;
  }

  @override
  Future<void> stop() async {
    stopCalls++;
    emit(
      const NativeAudioPlayerEvent(
        status: PlaybackStatus.idle,
        positionMs: 0,
        bufferedMs: 0,
        durationMs: 0,
        hasLoadedMedia: false,
      ),
    );
  }

  @override
  Future<void> seekTo(int positionMs) async {
    seekCalls.add(positionMs);
  }

  @override
  Future<void> setVolume(double volume) async {
    volumeCalls.add(volume);
  }

  @override
  Stream<NativeAudioPlayerEvent> get events => _events.stream;
}

class _RecordingBridge implements PlatformMediaBridge {
  final StreamController<PlatformMediaEvent> _events =
      StreamController<PlatformMediaEvent>.broadcast();

  final List<(PlaybackState, bool)> projections = <(PlaybackState, bool)>[];

  void emit(PlatformMediaEvent event) => _events.add(event);

  Future<void> dispose() => _events.close();

  @override
  Future<String?> getAppDataDir() async => null;

  @override
  Future<bool> isPowerSaveMode() async => false;

  @override
  Future<void> updatePlaybackProjection(
    PlaybackState state, {
    bool manageAudioFocus = true,
  }) async {
    projections.add((state, manageAudioFocus));
  }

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

class _ResolveRequest {
  const _ResolveRequest({
    required this.trackId,
    required this.mode,
    required this.excludeClients,
  });

  final TrackId trackId;
  final PlaybackMediaMode mode;
  final List<String> excludeClients;
}

class _FakeGateway implements FlumusicGateway {
  final StreamController<PlaybackState> _playback =
      StreamController<PlaybackState>.broadcast();

  int rustPlayTrackCalls = 0;
  int rustPlayTracksCalls = 0;
  int rustPlayCalls = 0;
  int rustPauseCalls = 0;
  int rustSeekCalls = 0;
  int rustNextCalls = 0;
  int rustPreviousCalls = 0;

  final List<(List<Track>, int)> selectQueueCalls = <(List<Track>, int)>[];
  final List<AudioQueue> loadQueueCalls = <AudioQueue>[];
  final List<_ResolveRequest> resolveCalls = <_ResolveRequest>[];
  final List<Track> recordPlayCalls = <Track>[];
  final List<(Track, BigInt)> listenProgressCalls = <(Track, BigInt)>[];

  Future<ResolvedStreamSource> Function(
    TrackId trackId,
    PlaybackMediaMode mode,
    List<String> excludeClients,
  )? resolveHandler;

  Future<TrackCounterpart?> Function(Track track, PlaybackMediaMode targetMode)?
      counterpartHandler;

  AudioQueue queue = AudioQueue(
    items: const <Track>[],
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    shuffleOrder: Uint64List(0),
  );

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
      throw UnimplementedError();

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
      throw UnimplementedError();

  @override
  Future<TrackCounterpart?> resolveTrackCounterpart({
    required Track track,
    required PlaybackMediaMode targetMode,
  }) async {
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
  }) async {
    recordPlayCalls.add(track);
  }

  @override
  Future<List<Track>> listRecentHistory({required int limit}) async =>
      recordPlayCalls.reversed.take(limit).toList();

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
  }) async {
    listenProgressCalls.add((track, listenedMs));
    return true;
  }

  @override
  Future<PlaybackState> playTrack({required Track track}) async {
    rustPlayTrackCalls++;
    return state;
  }

  @override
  Future<ResolvedStreamSource> resolveStreamSource({
    required TrackId trackId,
    required PlaybackMediaMode mode,
    List<String> excludeClients = const <String>[],
  }) async {
    resolveCalls.add(
      _ResolveRequest(
        trackId: trackId,
        mode: mode,
        excludeClients: List<String>.from(excludeClients),
      ),
    );
    if (resolveHandler != null) {
      return resolveHandler!(trackId, mode, excludeClients);
    }
    return _resolved(trackId: trackId);
  }

  @override
  Future<PlaybackState> playTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    rustPlayTracksCalls++;
    return state;
  }

  @override
  Future<AudioQueue> selectQueueTracks({
    required List<Track> tracks,
    required int startIndex,
  }) async {
    selectQueueCalls.add((List<Track>.from(tracks), startIndex));
    queue = AudioQueue(
      items: List<Track>.from(tracks),
      currentIndex: BigInt.from(startIndex),
      repeatMode: queue.repeatMode,
      shuffleEnabled: queue.shuffleEnabled,
      shuffleOrder: queue.shuffleOrder,
    );
    return queue;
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
  Future<PlaybackState> play() async {
    rustPlayCalls++;
    return state;
  }

  @override
  Future<PlaybackState> pause() async {
    rustPauseCalls++;
    return state;
  }

  @override
  Future<PlaybackState> next() async {
    rustNextCalls++;
    return state;
  }

  @override
  Future<PlaybackState> previous() async {
    rustPreviousCalls++;
    return state;
  }

  @override
  Future<PlaybackState> seek({required BigInt positionMs}) async {
    rustSeekCalls++;
    return state;
  }

  @override
  Future<PlaybackState> setRepeatMode({required RepeatMode mode}) async => state;

  @override
  Future<PlaybackState> setShuffle({required bool enabled}) async => state;

  @override
  Future<PlaybackState> currentPlaybackState() async => state;

  @override
  Future<AudioQueue> currentQueue() async => queue;

  @override
  Future<PlaybackState> loadQueue({required AudioQueue queue}) async {
    loadQueueCalls.add(queue);
    this.queue = queue;
    return state;
  }

  @override
  Stream<PlaybackState> subscribePlaybackState() => _playback.stream;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('parseNativeAudioPlayerEvent', () {
    test('parses all supported statuses and error fields', () {
      final Map<String, PlaybackStatus> expected = <String, PlaybackStatus>{
        'idle': PlaybackStatus.idle,
        'loading': PlaybackStatus.loading,
        'buffering': PlaybackStatus.buffering,
        'playing': PlaybackStatus.playing,
        'paused': PlaybackStatus.paused,
        'ended': PlaybackStatus.ended,
        'error': PlaybackStatus.error,
      };

      for (final MapEntry<String, PlaybackStatus> entry in expected.entries) {
        final NativeAudioPlayerEvent? parsed =
            parseNativeAudioPlayerEvent(<Object?, Object?>{
          'status': entry.key,
          'positionMs': 1234,
          'bufferedMs': 5678,
          'durationMs': 180000,
          'errorMessage': entry.key == 'error' ? 'HTTP 403: Stream access denied' : null,
          'httpStatusCode': entry.key == 'error' ? 403 : null,
        });
        expect(parsed, isNotNull);
        expect(parsed!.status, entry.value);
        expect(parsed.positionMs, 1234);
        expect(parsed.bufferedMs, 5678);
        expect(parsed.durationMs, 180000);
        if (entry.key == 'error') {
          expect(parsed.httpStatusCode, 403);
          expect(parsed.errorMessage, 'HTTP 403: Stream access denied');
        } else {
          expect(parsed.httpStatusCode, isNull);
          expect(parsed.errorMessage, isNull);
        }
      }
    });

    test('returns null on invalid payload or unknown status', () {
      expect(parseNativeAudioPlayerEvent(null), isNull);
      expect(parseNativeAudioPlayerEvent('playing'), isNull);
      expect(
        parseNativeAudioPlayerEvent(<Object?, Object?>{'status': 'unknown'}),
        isNull,
      );
      expect(
        parseNativeAudioPlayerEvent(<Object?, Object?>{'positionMs': 100}),
        isNull,
      );
    });
  });

  group('MethodChannelNativeAudioPlayerBridge & manageAudioFocus', () {
    const MethodChannel audioChannel =
        MethodChannel('com.flumusic.app/audio_engine');
    const MethodChannel mediaChannel =
        MethodChannel('com.flumusic.app/media_control');

    tearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(audioChannel, null);
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(mediaChannel, null);
    });

    test('isSupported returns false when plugin is missing', () async {
      final MethodChannelNativeAudioPlayerBridge bridge =
          MethodChannelNativeAudioPlayerBridge();
      expect(await bridge.isSupported(), isFalse);
    });

    test('sends loadAndPlay payload and manageAudioFocus flag', () async {
      final List<MethodCall> audioCalls = <MethodCall>[];
      final List<MethodCall> mediaCalls = <MethodCall>[];

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(audioChannel, (MethodCall call) async {
        audioCalls.add(call);
        if (call.method == 'isSupported') return true;
        return null;
      });
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(mediaChannel, (MethodCall call) async {
        mediaCalls.add(call);
        return null;
      });

      final MethodChannelNativeAudioPlayerBridge audioBridge =
          MethodChannelNativeAudioPlayerBridge(
        checkPlatformChannelOverride: true,
      );
      final MethodChannelPlatformMediaBridge mediaBridge =
          MethodChannelPlatformMediaBridge();

      expect(await audioBridge.isSupported(), isTrue);
      final Track track = _track(id: 'trk-1', title: 'Solaris');
      await audioBridge.loadAndPlay(
        url: 'https://cdn.example/stream.m4a',
        headers: const <String, String>{'User-Agent': 'Flumusic/1.0'},
        startPositionMs: 4200,
        metadata: track,
        mimeType: 'audio/mp4',
      );
      await mediaBridge.updatePlaybackProjection(
        PlaybackState(
          status: PlaybackStatus.playing,
          currentTrack: track,
          positionMs: BigInt.from(4200),
          bufferedMs: BigInt.from(15000),
          durationMs: track.durationMs,
          repeatMode: RepeatMode.off,
          shuffleEnabled: false,
          audioFocusDucked: false,
          outputLatencyMs: 0,
        ),
        manageAudioFocus: false,
      );

      final MethodCall loadCall =
          audioCalls.firstWhere((MethodCall c) => c.method == 'loadAndPlay');
      final Map<Object?, Object?> args =
          loadCall.arguments as Map<Object?, Object?>;
      expect(args['url'], 'https://cdn.example/stream.m4a');
      expect(args['headers'], <String, String>{'User-Agent': 'Flumusic/1.0'});
      expect(args['startPositionMs'], 4200);
      expect(args['mimeType'], 'audio/mp4');
      expect(args['autoPlay'], isTrue);
      final Map<Object?, Object?> metadata =
          args['metadata'] as Map<Object?, Object?>;
      expect(metadata['title'], 'Solaris');
      expect(metadata['artist'], 'Artist');
      expect(metadata['durationMs'], 200000);

      final Map<Object?, Object?> projArgs =
          mediaCalls.single.arguments as Map<Object?, Object?>;
      expect(projArgs['manageAudioFocus'], isFalse);
    });
  });

  group('FlumusicController hybrid Media3 mode', () {
    late _FakeGateway gateway;
    late _RecordingBridge bridge;
    late _FakeNativeAudioPlayerBridge audioPlayer;
    late FlumusicController controller;

    setUp(() async {
      gateway = _FakeGateway();
      bridge = _RecordingBridge();
      audioPlayer = _FakeNativeAudioPlayerBridge(supported: true);
      controller = FlumusicController(
        gateway: gateway,
        bridge: bridge,
        audioPlayer: audioPlayer,
        metadataDebounce: Duration.zero,
        nativeRetryBaseDelay: Duration.zero,
      );
      await controller.initialize();
    });

    tearDown(() async {
      controller.dispose();
      await audioPlayer.dispose();
      await bridge.dispose();
      await gateway.dispose();
    });

    test(
        'playTrack uses selectQueueTracks + resolveStreamSource + loadAndPlay without invoking Rust audio worker',
        () async {
      final Track track = _track(id: 'song-1', title: 'Midnight');
      gateway.resolveHandler = (id, mode, exclude) async => _resolved(
            trackId: id,
            url: 'https://stream.example/song-1',
            mimeType: 'audio/mp4',
            headers: const <(String, String)>[
              ('User-Agent', 'Mozilla/5.0 CleanUA'),
              ('Origin', 'https://music.youtube.com'),
            ],
            winningClient: 'ANDROID_VR',
          );

      await controller.playTrack(track);

      expect(controller.useNativeAudioPlayer, isTrue);
      expect(gateway.selectQueueCalls.length, 1);
      expect(gateway.selectQueueCalls.single.$1, <Track>[track]);
      expect(gateway.resolveCalls.length, 1);
      expect(gateway.resolveCalls.single.mode, PlaybackMediaMode.song);
      expect(gateway.resolveCalls.single.excludeClients, isEmpty);

      expect(audioPlayer.loadCalls.length, 1);
      final _LoadAndPlayCall load = audioPlayer.loadCalls.single;
      expect(load.url, 'https://stream.example/song-1');
      expect(load.mimeType, 'audio/mp4');
      expect(load.headers['User-Agent'], 'Mozilla/5.0 CleanUA');
      expect(load.headers['Origin'], 'https://music.youtube.com');
      expect(load.startPositionMs, 0);
      expect(load.metadata, track);

      // Rust Symphonia/AAudio worker methods must never be invoked.
      expect(gateway.rustPlayTrackCalls, 0);
      expect(gateway.rustPlayTracksCalls, 0);
      expect(gateway.rustPlayCalls, 0);
      expect(gateway.rustPauseCalls, 0);
      expect(gateway.rustSeekCalls, 0);
      expect(gateway.rustNextCalls, 0);
      expect(gateway.rustPreviousCalls, 0);

      // Projection disables duplicate AudioFocus requests.
      expect(bridge.projections, isNotEmpty);
      expect(bridge.projections.every(((PlaybackState, bool) p) => !p.$2), isTrue);

      // Seeking increments discontinuity and forwards to ExoPlayer only.
      final int beforeDiscontinuity = controller.playbackDiscontinuity;
      await controller.seekTo(BigInt.from(45000));
      expect(controller.playbackDiscontinuity, beforeDiscontinuity + 1);
      expect(audioPlayer.seekCalls, <int>[45000]);
      expect(gateway.rustSeekCalls, 0);

      // ExoPlayer buffering & playing events propagate to controller state.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.buffering,
          positionMs: 45000,
          bufferedMs: 48000,
          durationMs: 0,
        ),
      );
      await pumpEventQueue();
      expect(controller.playbackState.status, PlaybackStatus.buffering);
      expect(controller.playbackState.durationMs, track.durationMs);
      expect(controller.playbackState.bufferedMs, BigInt.from(48000));

      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 120000,
          bufferedMs: 140000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();
      expect(controller.playbackState.status, PlaybackStatus.playing);
      expect(controller.playbackState.positionMs, BigInt.from(120000));
      expect(gateway.listenProgressCalls.length, 1);

      // Native mode lets Media3 handle focus loss & becoming noisy.
      bridge.emit(const PlatformFocusLostEvent());
      bridge.emit(const PlatformBecomingNoisyEvent());
      await pumpEventQueue();
      expect(audioPlayer.pauseCalls, 0);

      // Notification pause/play controls still delegate to Media3.
      bridge.emit(const PlatformPauseEvent());
      await pumpEventQueue();
      expect(audioPlayer.pauseCalls, 1);
      bridge.emit(const PlatformPlayEvent());
      await pumpEventQueue();
      expect(audioPlayer.playCalls, 1);
    });

    test('switchMediaMode resolves counterpart and preserves startPositionMs',
        () async {
      final Track song = _track(id: 'song-1', title: 'Midnight');
      final Track video = _track(id: 'vid-1', title: 'Midnight (Video)');

      gateway.counterpartHandler = (track, targetMode) async {
        if (targetMode == PlaybackMediaMode.video) {
          return TrackCounterpart(
            mode: PlaybackMediaMode.video,
            track: video,
            videoThumbnailUrl: 'https://i.ytimg.com/vi/vid-1/hqdefault.jpg',
          );
        }
        return null;
      };
      gateway.resolveHandler = (id, mode, exclude) async => _resolved(
            trackId: id,
            url: 'https://stream.example/${id.externalId}',
            winningClient: mode == PlaybackMediaMode.video ? 'WEB' : 'IOS',
          );

      await controller.playTrack(song);
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 32500,
          bufferedMs: 60000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();

      final bool switched =
          await controller.switchMediaMode(PlaybackMediaMode.video);

      expect(switched, isTrue);
      expect(controller.activeMediaMode, PlaybackMediaMode.video);
      expect(audioPlayer.loadCalls.length, 2);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/vid-1');
      expect(audioPlayer.loadCalls.last.startPositionMs, 32500);
      expect(gateway.resolveCalls.last.mode, PlaybackMediaMode.video);
      expect(gateway.rustPlayTrackCalls, 0);
      expect(gateway.rustSeekCalls, 0);
    });

    test('stale resolveStreamSource is aborted when user skips track',
        () async {
      final Track trackA = _track(id: 'a', title: 'Track A');
      final Track trackB = _track(id: 'b', title: 'Track B');
      final Completer<ResolvedStreamSource> completerA =
          Completer<ResolvedStreamSource>();

      gateway.resolveHandler = (id, mode, exclude) {
        if (id.externalId == 'a') return completerA.future;
        return Future<ResolvedStreamSource>.value(
          _resolved(trackId: id, url: 'https://stream.example/b'),
        );
      };

      final Future<void> playA = controller.playTrack(trackA);
      await pumpEventQueue();
      await controller.playTrack(trackB);

      completerA.complete(
        _resolved(trackId: trackA.id, url: 'https://stream.example/a'),
      );
      await playA;

      expect(audioPlayer.loadCalls.length, 1);
      expect(audioPlayer.loadCalls.single.url, 'https://stream.example/b');
      expect(controller.playbackState.currentTrack, trackB);
    });

    test(
        'hot-recovers up to 2 times on HTTP 403 calling stop() + re-resolving with accumulated excluded clients, then surfaces error on 3rd failure and resets on Play',
        () async {
      final Track track = _track(id: 'song-403', title: 'Ephemeral');
      int attempt = 0;
      gateway.resolveHandler = (id, mode, exclude) async {
        attempt++;
        if (attempt == 1) {
          return _resolved(
            trackId: id,
            url: 'https://stream.example/old-ios',
            winningClient: 'IOS',
          );
        }
        if (attempt == 2) {
          return _resolved(
            trackId: id,
            url: 'https://stream.example/fresh-android',
            winningClient: 'ANDROID_VR',
          );
        }
        if (attempt == 3) {
          return _resolved(
            trackId: id,
            url: 'https://stream.example/fresh-web',
            winningClient: 'WEB_REMIX',
          );
        }
        return _resolved(
          trackId: id,
          url: 'https://stream.example/manual-play-reset',
          winningClient: 'IOS',
        );
      };

      await controller.playTrack(track);
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 18400,
          bufferedMs: 40000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();

      // 1st 403 (even if player reports positionMs: 0) triggers stop() + retry #1 from 18400ms excluding 'IOS'.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 0,
          bufferedMs: 0,
          durationMs: 200000,
          httpStatusCode: 403,
          errorMessage: 'HTTP 403: Stream access denied',
        ),
      );
      await pumpEventQueue();

      expect(controller.playbackState.status, PlaybackStatus.buffering);
      expect(audioPlayer.stopCalls, 1);
      expect(gateway.resolveCalls.length, 2);
      expect(gateway.resolveCalls.last.excludeClients, <String>['IOS']);
      expect(audioPlayer.loadCalls.length, 2);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/fresh-android');
      expect(audioPlayer.loadCalls.last.startPositionMs, 18400);
      expect(audioPlayer.loadCalls.last.autoPlay, isTrue);

      // 2nd 403 triggers stop() + retry #2 excluding ['IOS', 'ANDROID_VR'].
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 18400,
          bufferedMs: 0,
          durationMs: 200000,
          httpStatusCode: 403,
          errorMessage: 'HTTP 403: Stream access denied',
        ),
      );
      await pumpEventQueue();

      expect(controller.playbackState.status, PlaybackStatus.buffering);
      expect(audioPlayer.stopCalls, 2);
      expect(gateway.resolveCalls.length, 3);
      expect(
        gateway.resolveCalls.last.excludeClients,
        <String>['IOS', 'ANDROID_VR'],
      );
      expect(audioPlayer.loadCalls.length, 3);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/fresh-web');
      expect(audioPlayer.loadCalls.last.startPositionMs, 18400);
      expect(audioPlayer.loadCalls.last.autoPlay, isTrue);

      // 3rd consecutive 403 must NOT retry again; it surfaces PlaybackStatus.error.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 0,
          bufferedMs: 0,
          durationMs: 200000,
          httpStatusCode: 403,
          errorMessage: 'HTTP 403: Stream access denied',
        ),
      );
      await pumpEventQueue();

      expect(gateway.resolveCalls.length, 3);
      expect(audioPlayer.loadCalls.length, 3);
      expect(controller.playbackState.status, PlaybackStatus.error);
      expect(controller.playbackState.positionMs, BigInt.from(18400));
      expect(
        controller.nativeErrorMessage,
        formatPlaybackErrorKind(PlaybackErrorKind.streamExpired),
      );

      // User tapping Play while in error forces a clean stop() + resolve + loadAndPlay(autoPlay: true) from 18400ms.
      await controller.play();
      await pumpEventQueue();

      expect(audioPlayer.stopCalls, 3);
      expect(gateway.resolveCalls.length, 4);
      expect(gateway.resolveCalls.last.excludeClients, isEmpty);
      expect(audioPlayer.loadCalls.length, 4);
      expect(
        audioPlayer.loadCalls.last.url,
        'https://stream.example/manual-play-reset',
      );
      expect(audioPlayer.loadCalls.last.startPositionMs, 18400);
      expect(audioPlayer.loadCalls.last.autoPlay, isTrue);
    });

    test(
        'hot-recovers up to 2 times on HTTP 410 / ExoPlayer IO & decoder errors and preserves autoPlay=false when paused',
        () async {
      final Track track = _track(id: 'song-410', title: 'Expired On Start');
      int attempt = 0;
      gateway.resolveHandler = (id, mode, exclude) async {
        attempt++;
        return _resolved(
          trackId: id,
          url: 'https://stream.example/attempt-$attempt',
          winningClient: attempt == 1 ? 'ANDROID_VR' : 'IOS',
        );
      };

      await controller.playTrack(track);
      expect(audioPlayer.loadCalls.length, 1);

      // 1st failure: HTTP 410 at 0:00 -> stop() + retry #1.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 0,
          bufferedMs: 0,
          durationMs: 200000,
          httpStatusCode: 410,
          errorCode: 'ERROR_CODE_IO_BAD_HTTP_STATUS',
          isRecoverableSourceError: true,
          errorMessage: 'HTTP 410: Stream expired',
        ),
      );
      await pumpEventQueue();

      expect(audioPlayer.stopCalls, 1);
      expect(gateway.resolveCalls.length, 2);
      expect(gateway.resolveCalls.last.excludeClients, <String>['ANDROID_VR']);
      expect(audioPlayer.loadCalls.length, 2);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/attempt-2');
      expect(audioPlayer.loadCalls.last.startPositionMs, 0);
      expect(audioPlayer.loadCalls.last.autoPlay, isTrue);
      expect(controller.playbackState.status, PlaybackStatus.buffering);

      // 2nd failure: IO/connection failure -> stop() + retry #2.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 0,
          bufferedMs: 0,
          durationMs: 200000,
          errorCode: 'ERROR_CODE_IO_NETWORK_CONNECTION_FAILED',
          isRecoverableSourceError: true,
          errorMessage:
              'Audio playback error (ERROR_CODE_IO_NETWORK_CONNECTION_FAILED)',
        ),
      );
      await pumpEventQueue();

      expect(audioPlayer.stopCalls, 2);
      expect(gateway.resolveCalls.length, 3);
      expect(audioPlayer.loadCalls.length, 3);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/attempt-3');
      expect(controller.playbackState.status, PlaybackStatus.buffering);

      // 3rd consecutive failure does NOT loop infinitely.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 0,
          bufferedMs: 0,
          durationMs: 200000,
          errorCode: 'ERROR_CODE_AUDIO_TRACK_WRITE_FAILED',
          isRecoverableSourceError: true,
          errorMessage:
              'Audio playback error (ERROR_CODE_AUDIO_TRACK_WRITE_FAILED)',
        ),
      );
      await pumpEventQueue();

      expect(gateway.resolveCalls.length, 3);
      expect(audioPlayer.loadCalls.length, 3);
      expect(controller.playbackState.status, PlaybackStatus.error);

      // After playing succeeds, retry budget resets; an error while paused reloads with autoPlay: false.
      await controller.play();
      await pumpEventQueue();
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 12000,
          bufferedMs: 30000,
          durationMs: 200000,
        ),
      );
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.paused,
          positionMs: 12000,
          bufferedMs: 30000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();

      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.error,
          positionMs: 12000,
          bufferedMs: 0,
          durationMs: 200000,
          errorCode: 'ERROR_CODE_IO_UNSPECIFIED',
          isRecoverableSourceError: true,
          errorMessage: 'Audio playback error (ERROR_CODE_IO_UNSPECIFIED)',
        ),
      );
      await pumpEventQueue();

      expect(audioPlayer.loadCalls.last.startPositionMs, 12000);
      expect(audioPlayer.loadCalls.last.autoPlay, isFalse);
    });

    test(
        'onAppResumed recovers lost native media automatically when playing and reloads on next play when paused',
        () async {
      final Track track = _track(id: 'song-bg', title: 'Background Resume');
      int attempt = 0;
      gateway.resolveHandler = (id, mode, exclude) async {
        attempt++;
        return _resolved(
          trackId: id,
          url: 'https://stream.example/bg-$attempt',
          winningClient: 'ANDROID_VR',
        );
      };

      await controller.playTrack(track);
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 42000,
          bufferedMs: 80000,
          durationMs: 200000,
          hasLoadedMedia: true,
        ),
      );
      await pumpEventQueue();

      // Bridge lost its loaded media while app was backgrounded and active.
      audioPlayer.currentNativeState = const NativeAudioPlayerEvent(
        status: PlaybackStatus.idle,
        positionMs: 0,
        bufferedMs: 0,
        durationMs: 0,
        hasLoadedMedia: false,
      );

      await controller.onAppResumed();

      expect(gateway.resolveCalls.length, 2);
      expect(audioPlayer.loadCalls.length, 2);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/bg-2');
      expect(audioPlayer.loadCalls.last.startPositionMs, 42000);

      // Now simulate healthy playback, then pause, then background loss.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 55000,
          bufferedMs: 90000,
          durationMs: 200000,
          hasLoadedMedia: true,
        ),
      );
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.paused,
          positionMs: 55000,
          bufferedMs: 90000,
          durationMs: 200000,
          hasLoadedMedia: true,
        ),
      );
      await pumpEventQueue();

      audioPlayer.currentNativeState = const NativeAudioPlayerEvent(
        status: PlaybackStatus.idle,
        positionMs: 0,
        bufferedMs: 0,
        durationMs: 0,
        hasLoadedMedia: false,
      );

      // Resuming while paused must NOT auto-start playback...
      await controller.onAppResumed();
      expect(gateway.resolveCalls.length, 2);
      expect(audioPlayer.loadCalls.length, 2);

      // ...but pressing play() cleanly re-resolves a fresh URL from 55000ms.
      await controller.play();
      expect(gateway.resolveCalls.length, 3);
      expect(audioPlayer.loadCalls.length, 3);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/bg-3');
      expect(audioPlayer.loadCalls.last.startPositionMs, 55000);
      expect(audioPlayer.playCalls, 0);
    });

    test('auto-advances on ended and loops on RepeatMode.one', () async {
      final Track t1 = _track(id: 'q1', title: 'First');
      final Track t2 = _track(id: 'q2', title: 'Second');
      gateway.resolveHandler = (id, mode, exclude) async => _resolved(
            trackId: id,
            url: 'https://stream.example/${id.externalId}',
          );

      await controller.playTracks(<Track>[t1, t2], startIndex: 0);
      expect(audioPlayer.loadCalls.length, 1);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/q1');

      // RepeatMode.off -> auto-advance to q2.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.ended,
          positionMs: 200000,
          bufferedMs: 200000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();

      expect(controller.playbackState.currentTrack, t2);
      expect(audioPlayer.loadCalls.length, 2);
      expect(audioPlayer.loadCalls.last.url, 'https://stream.example/q2');
      expect(gateway.loadQueueCalls.length, 1);
      expect(gateway.loadQueueCalls.last.currentIndex, BigInt.one);

      // Cycle repeat: off -> all -> one.
      await controller.cycleRepeatMode();
      await controller.cycleRepeatMode();
      expect(controller.playbackState.repeatMode, RepeatMode.one);

      // RepeatMode.one -> seek to 0 and play again without advancing.
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 50000,
          bufferedMs: 120000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();

      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.ended,
          positionMs: 200000,
          bufferedMs: 200000,
          durationMs: 200000,
        ),
      );
      await pumpEventQueue();

      expect(controller.playbackState.currentTrack, t2);
      expect(audioPlayer.seekCalls, contains(0));
      expect(audioPlayer.playCalls, 1);
      expect(audioPlayer.loadCalls.length, 2);
    });

    testWidgets(
        'loading/buffering status holds LyricPlaybackClock in SyncedLyricsScreen',
        (WidgetTester tester) async {
      final Track track = _track(id: 'lyr-1', title: 'Clock Hold');
      final List<LyricsLine> lines = <LyricsLine>[
        LyricsLine(startMs: BigInt.from(0), text: 'Line zero'),
        LyricsLine(startMs: BigInt.from(10000), text: 'Line ten'),
      ];

      final LyricPlaybackClock clock = LyricPlaybackClock();
      clock.onReading(
        positionMs: 10000,
        nowMs: 0.0,
        discontinuity: 1,
        isAdvancing: false,
      );
      expect(clock.isHolding, isTrue);
      expect(clock.advanceFrame(500.0), 10000);

      await controller.playTrack(track);
      expect(controller.playbackState.status, PlaybackStatus.loading);
      expect(controller.playbackState.bufferedMs, BigInt.zero);

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: SyncedLyricsScreen(
            track: track,
            lines: lines,
            positionMsListenable: controller.positionMsListenable,
            playbackStatus: controller.playbackState.status,
            bufferedMs: controller.playbackState.bufferedMs,
            playbackDiscontinuity: controller.playbackDiscontinuity,
          ),
        ),
      );
      await tester.pump();
      expect(find.text('Line zero'), findsOneWidget);

      // Even after emitting buffering with position 0, SyncedLyricsScreen
      // holds and does not extrapolate to line ten (10s).
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.buffering,
          positionMs: 0,
          bufferedMs: 0,
          durationMs: 200000,
        ),
      );
      await tester.pump(const Duration(seconds: 2));
      expect(controller.playbackState.status, PlaybackStatus.buffering);
      expect(find.text('Line zero'), findsOneWidget);
    });

    test('patch2 progress-only ticks at 10 Hz do not spam updatePlaybackProjection', () async {
      final Track track = _track(id: 'tick-1', title: 'Smooth Track');
      await controller.playTrack(track);

      // Transition to playing once (meaningful state change -> projection updated).
      audioPlayer.emit(
        const NativeAudioPlayerEvent(
          status: PlaybackStatus.playing,
          positionMs: 100,
          bufferedMs: 30000,
          durationMs: 200000,
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 10));
      final int projectionsAfterPlaying = bridge.projections.length;

      // Emit 10 progress-only ticks (100ms..1100ms) while staying Playing.
      for (int i = 1; i <= 10; i++) {
        audioPlayer.emit(
          NativeAudioPlayerEvent(
            status: PlaybackStatus.playing,
            positionMs: 100 + i * 100,
            bufferedMs: 30000 + i * 500,
            durationMs: 200000,
          ),
        );
      }
      await Future<void>.delayed(const Duration(milliseconds: 20));

      expect(controller.positionMsListenable.value, 1100);
      expect(bridge.projections.length, projectionsAfterPlaying);
    });
  });
}
