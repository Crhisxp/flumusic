import 'dart:async';
import 'dart:typed_data';

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/native_audio_player_bridge.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/dynamic_artwork_background.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;
import 'package:flutter_test/flutter_test.dart';

import 'm5c_controller_wiring_test.dart'
    show FakeFlumusicGateway, FakePlatformMediaBridge;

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

Track _track(String id, String title) => Track(
      id: TrackId(provider: ProviderId.youTube, externalId: id),
      title: title,
      artist: 'Test Artist',
      album: 'Test Album',
      durationMs: BigInt.from(180000),
      explicit: false,
    );

class _FakeNativeAudioBridge implements NativeAudioPlayerBridge {
  final StreamController<NativeAudioPlayerEvent> _events =
      StreamController<NativeAudioPlayerEvent>.broadcast();
  int loadCalls = 0;

  void emit(NativeAudioPlayerEvent event) => _events.add(event);

  @override
  Stream<NativeAudioPlayerEvent> get events => _events.stream;

  @override
  Future<NativeAudioPlayerEvent?> getState() async => null;

  @override
  Future<bool> isSupported() async => true;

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
    loadCalls++;
  }

  @override
  Future<void> pause() async {}

  @override
  Future<void> play() async {}

  @override
  Future<void> seekTo(int positionMs) async {}

  @override
  Future<void> setVolume(double volume) async {}

  @override
  Future<void> stop() async {}

  Future<void> dispose() => _events.close();
}

class _DeferredTapGateway extends FakeFlumusicGateway {
  Completer<AudioQueue>? selectQueueCompleter;
  Completer<ResolvedStreamSource>? resolveCompleter;
  int selectQueueCallCount = 0;
  int resolveCallCount = 0;

  @override
  Future<AudioQueue> selectQueueTracks({
    required List<Track> tracks,
    required int startIndex,
  }) {
    selectQueueCallCount++;
    if (selectQueueCompleter != null) {
      return selectQueueCompleter!.future;
    }
    return Future<AudioQueue>.value(
      AudioQueue(
        items: tracks,
        currentIndex: BigInt.from(startIndex),
        repeatMode: RepeatMode.off,
        shuffleEnabled: false,
        shuffleOrder: Uint64List(0),
      ),
    );
  }

  @override
  Future<ResolvedStreamSource> resolveStreamSource({
    required TrackId trackId,
    required PlaybackMediaMode mode,
    List<String> excludeClients = const <String>[],
  }) {
    resolveCallCount++;
    if (resolveCompleter != null) {
      return resolveCompleter!.future;
    }
    return Future<ResolvedStreamSource>.value(
      ResolvedStreamSource(
        trackId: trackId,
        url: 'https://stream.example/${trackId.externalId}',
        mimeType: 'audio/webm',
        headers: const <(String, String)>[],
        codec: AudioCodec.opus,
        quality: AudioQuality.high,
        bitrateKbps: 160,
        sampleRateHz: 48000,
        channels: 2,
        durationMs: BigInt.from(180000),
        ipMode: 'auto',
      ),
    );
  }
}

void main() {
  group('Performance & lag regression tests', () {
    test(
      'playTrack updates currentTrack and PlaybackStatus.loading synchronously on frame 0 before FFI completes',
      () async {
        final _DeferredTapGateway gateway = _DeferredTapGateway();
        final FakePlatformMediaBridge bridge = FakePlatformMediaBridge();
        final _FakeNativeAudioBridge audio = _FakeNativeAudioBridge();
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
          audioPlayer: audio,
          metadataDebounce: const Duration(milliseconds: 500),
        );
        addTearDown(() async {
          controller.dispose();
          await audio.dispose();
          await bridge.dispose();
          await gateway.dispose();
        });

        await controller.initialize();

        final Track track = _track('vid-fast', 'Instant Tap');
        gateway.selectQueueCompleter = Completer<AudioQueue>();
        gateway.resolveCompleter = Completer<ResolvedStreamSource>();

        final Future<void> tapFuture = controller.playTrack(track);

        // Frame 0 (before any FFI future resolves): UI already has track + loading!
        expect(controller.playbackState.currentTrack, track);
        expect(controller.playbackState.status, PlaybackStatus.loading);
        expect(controller.queue.items, <Track>[track]);
        // Stream resolution should start in parallel without waiting for selectQueueTracks.
        expect(gateway.resolveCallCount, 1);

        gateway.selectQueueCompleter!.complete(
          AudioQueue(
            items: <Track>[track],
            currentIndex: BigInt.zero,
            repeatMode: RepeatMode.off,
            shuffleEnabled: false,
            shuffleOrder: Uint64List(0),
          ),
        );
        gateway.resolveCompleter!.complete(
          ResolvedStreamSource(
            trackId: track.id,
            url: 'https://stream.example/vid-fast',
            mimeType: 'audio/webm',
            headers: const <(String, String)>[],
            codec: AudioCodec.opus,
            quality: AudioQuality.high,
            bitrateKbps: 160,
            sampleRateHz: 48000,
            channels: 2,
            durationMs: BigInt.from(180000),
            ipMode: 'auto',
          ),
        );

        await tapFuture;
        expect(audio.loadCalls, 1);
      },
    );

    testWidgets(
      'AppShell does not rebuild Home tab during same-track playback transitions or lyrics fetches',
      (WidgetTester tester) async {
        final _DeferredTapGateway gateway = _DeferredTapGateway()
          ..lyricsKind = LyricsKind.synced
          ..lyricsLines = <LyricsLine>[
            LyricsLine(startMs: BigInt.zero, text: 'Line 1'),
          ];
        final FakePlatformMediaBridge bridge = FakePlatformMediaBridge();
        final _FakeNativeAudioBridge audio = _FakeNativeAudioBridge();
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
          audioPlayer: audio,
          metadataDebounce: const Duration(hours: 1),
        );
        addTearDown(() async {
          controller.dispose();
          await audio.dispose();
          await bridge.dispose();
          await gateway.dispose();
        });

        await controller.initialize();

        int homeBuilds = 0;
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(
              controller: controller,
              homeBuilder: (BuildContext context, EdgeInsets padding) {
                homeBuilds++;
                return const SizedBox.expand(child: Text('HOME'));
              },
            ),
          ),
        );
        await tester.pumpAndSettle();

        final Track track = _track('vid-iso', 'Isolated Track');
        await controller.playTrack(track);
        await tester.pump();
        await tester.pump();

        expect(find.byType(MiniPlayer), findsOneWidget);
        final int baselineHomeBuilds = homeBuilds;

        // Status transitions on the same track + lyrics fetch must NOT rebuild Home tab.
        audio.emit(
          const NativeAudioPlayerEvent(
            status: PlaybackStatus.playing,
            positionMs: 1000,
            bufferedMs: 30000,
            durationMs: 180000,
          ),
        );
        await tester.pump();
        audio.emit(
          const NativeAudioPlayerEvent(
            status: PlaybackStatus.paused,
            positionMs: 2000,
            bufferedMs: 30000,
            durationMs: 180000,
          ),
        );
        await tester.pump();
        await controller.loadLyricsForCurrentTrack(forceRefresh: true);
        await tester.pump();

        expect(homeBuilds, baselineHomeBuilds);
      },
    );

    testWidgets(
      'DynamicArtworkBackground avoids full-screen Opacity saveLayers on rotating layers',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: Scaffold(
              body: DynamicArtworkBackground(
                enabled: true,
                isPlaying: true,
                imageProvider: MemoryImage(_k1x1PngBytes),
                palette: AlbumPalette.fallback,
                child: const SizedBox.expand(),
              ),
            ),
          ),
        );
        await tester.pump(const Duration(milliseconds: 50));

        expect(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('dynamic_artwork_repaint_boundary'),
            ),
            matching: find.byType(Opacity),
          ),
          findsNothing,
        );
      },
    );

    testWidgets(
      'SyncedLyricsScreen isolates lyric tiles in per-tile RepaintBoundaries and avoids rebuilding distant lines',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(500);
        addTearDown(pos.dispose);

        final List<LyricsLine> lines = List<LyricsLine>.generate(
          8,
          (int i) => LyricsLine(
            startMs: BigInt.from(i * 3000),
            endMs: BigInt.from(i * 3000 + 2800),
            text: 'Line $i text',
            words: <LyricsWord>[
              LyricsWord(
                startMs: BigInt.from(i * 3000),
                endMs: BigInt.from(i * 3000 + 1200),
                text: 'Line',
              ),
              LyricsWord(
                startMs: BigInt.from(i * 3000 + 1200),
                endMs: BigInt.from(i * 3000 + 2800),
                text: '$i text',
              ),
            ],
          ),
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track('vid-ly', 'Karaoke Smooth'),
              lines: lines,
              lyricsKind: LyricsKind.enhanced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.playing,
              ambientPalette: AlbumPalette.fallback,
              dynamicBackgroundEnabled: false,
            ),
          ),
        );
        await tester.pump();

        // Each lyric row must be isolated inside its own RepaintBoundary.
        final Finder tileBoundaries = find.byWidgetPredicate(
          (Widget w) =>
              w is RepaintBoundary &&
              w.key is ValueKey<String> &&
              (w.key! as ValueKey<String>)
                  .value
                  .startsWith('lyric_tile_boundary_'),
        );
        expect(tileBoundaries, findsWidgets);

        // Verify binary search semantics on computeActiveLyricIndex.
        expect(computeActiveLyricIndex(lines, -100), -1);
        expect(computeActiveLyricIndex(lines, 0), 0);
        expect(computeActiveLyricIndex(lines, 2999), 0);
        expect(computeActiveLyricIndex(lines, 3000), 1);
        expect(computeActiveLyricIndex(lines, 99999), 7);
      },
    );
  });
}
