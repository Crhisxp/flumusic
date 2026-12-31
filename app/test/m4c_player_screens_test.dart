import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/screens/up_next_queue_sheet.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/state_views.dart';
import 'package:flumusic/widgets/track_actions_sheet.dart';
// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack({
  String id = 'track-1',
  String title = 'Midnight Echoes',
  String artist = 'Nocturne Collective',
  String? album = 'After Hours',
  int durationMs = 240000,
  String? artworkUrl,
}) {
  return Track(
    id: TrackId(provider: ProviderId.localFile, externalId: id),
    title: title,
    artist: artist,
    album: album,
    durationMs: BigInt.from(durationMs),
    artworkUrl: artworkUrl,
    explicit: false,
  );
}

PlaybackState _samplePlaybackState({
  Track? currentTrack,
  PlaybackStatus status = PlaybackStatus.playing,
  int positionMs = 102000,
  int durationMs = 240000,
  RepeatMode repeatMode = RepeatMode.off,
  bool shuffleEnabled = false,
  AudioCodec? activeCodec = AudioCodec.opus,
  AudioQuality? activeQuality = AudioQuality.high,
}) {
  return PlaybackState(
    status: status,
    currentTrack: currentTrack,
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(durationMs),
    durationMs: BigInt.from(durationMs),
    queueIndex: currentTrack == null ? null : BigInt.zero,
    repeatMode: repeatMode,
    shuffleEnabled: shuffleEnabled,
    audioFocusDucked: false,
    outputLatencyMs: 0,
    activeCodec: activeCodec,
    activeQuality: activeQuality,
  );
}

AudioQueue _sampleQueue({
  List<Track>? items,
  int? currentIndex = 0,
  RepeatMode repeatMode = RepeatMode.off,
  bool shuffleEnabled = false,
}) {
  final List<Track> queueItems = items ??
      <Track>[
        _sampleTrack(
          id: 't1',
          title: 'Midnight Echoes',
          artist: 'Nocturne Collective',
          durationMs: 240000,
        ),
        _sampleTrack(
          id: 't2',
          title: 'Amber Horizon',
          artist: 'Glass Drift',
          durationMs: 185000,
        ),
        _sampleTrack(
          id: 't3',
          title: 'Neon Rain',
          artist: 'Subwave',
          durationMs: 210000,
        ),
      ];
  return AudioQueue(
    items: queueItems,
    currentIndex: currentIndex == null ? null : BigInt.from(currentIndex),
    repeatMode: repeatMode,
    shuffleEnabled: shuffleEnabled,
    shuffleOrder: Uint64List(0),
  );
}

List<LyricsLine> _sampleLyrics() {
  return <LyricsLine>[
    LyricsLine(
      startMs: BigInt.from(0),
      endMs: BigInt.from(10000),
      text: 'City lights dissolve in rain',
    ),
    LyricsLine(
      startMs: BigInt.from(10000),
      endMs: BigInt.from(20000),
      text: 'Echoes calling out your name',
    ),
    LyricsLine(
      startMs: BigInt.from(20000),
      endMs: BigInt.from(30000),
      text: 'Dancing through the quiet dark',
    ),
  ];
}

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
  );
}

void main() {
  group('NowPlayingScreen (SCR-04)', () {
    testWidgets(
      'loading state renders placeholder and indeterminate LinearProgressIndicator',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const NowPlayingScreen(state: FlumusicViewState.loading),
          ),
        );

        final Finder indicatorFinder = find.byType(LinearProgressIndicator);
        expect(indicatorFinder, findsOneWidget);
        final LinearProgressIndicator indicator =
            tester.widget<LinearProgressIndicator>(indicatorFinder);
        expect(indicator.value, isNull);
        expect(find.text('Midnight Echoes'), findsNothing);
      },
    );

    testWidgets('empty state renders Nothing playing',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const NowPlayingScreen(state: FlumusicViewState.empty),
        ),
      );

      expect(find.byType(FlumusicEmptyState), findsOneWidget);
      expect(find.text('Nothing playing'), findsOneWidget);
    });

    testWidgets(
      'error state renders FlumusicErrorCard with error code, Retry, and Next Track callbacks',
      (WidgetTester tester) async {
        int retryCount = 0;
        int nextCount = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            NowPlayingScreen(
              state: FlumusicViewState.error,
              errorTitle: 'Stream unavailable',
              errorMessage: 'Failed to decode audio stream.',
              errorCode: 'ERR_DECODE_42',
              onRetry: () => retryCount++,
              onNextTrack: () => nextCount++,
            ),
          ),
        );

        expect(find.byType(FlumusicErrorCard), findsOneWidget);
        expect(find.text('ERR_DECODE_42'), findsOneWidget);
        expect(find.text('Retry'), findsOneWidget);
        expect(find.text('Next Track'), findsOneWidget);

        await tester.tap(find.text('Retry'));
        await tester.pump();
        expect(retryCount, 1);

        await tester.tap(find.text('Next Track'));
        await tester.pump();
        expect(nextCount, 1);
      },
    );

    testWidgets(
      'active state renders metadata, tabular timestamps, Opus · High pill, favorite, and transport callbacks',
      (WidgetTester tester) async {
        int favoriteTaps = 0;
        int shuffleTaps = 0;
        int previousTaps = 0;
        int playPauseTaps = 0;
        int nextTaps = 0;
        int repeatTaps = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            NowPlayingScreen(
              state: FlumusicViewState.active,
              playbackState: _samplePlaybackState(
                currentTrack: _sampleTrack(),
                positionMs: 102000,
                durationMs: 240000,
                activeCodec: AudioCodec.opus,
                activeQuality: AudioQuality.high,
              ),
              isFavorite: true,
              onToggleFavorite: () => favoriteTaps++,
              onToggleShuffle: () => shuffleTaps++,
              onPreviousTrack: () => previousTaps++,
              onPlayPause: () => playPauseTaps++,
              onNextTrack: () => nextTaps++,
              onCycleRepeat: () => repeatTaps++,
            ),
          ),
        );

        expect(find.text('Midnight Echoes'), findsOneWidget);
        expect(find.text('Nocturne Collective'), findsOneWidget);
        expect(find.text('Opus · High'), findsOneWidget);

        final Text elapsedText = tester.widget<Text>(find.text('1:42'));
        final Text remainingText = tester.widget<Text>(find.text('-2:18'));
        expect(
          elapsedText.style?.fontFeatures,
          contains(const FontFeature.tabularFigures()),
        );
        expect(
          remainingText.style?.fontFeatures,
          contains(const FontFeature.tabularFigures()),
        );

        expect(find.byIcon(CupertinoIcons.heart_fill), findsOneWidget);
        await tester.tap(find.byTooltip('Favorite'));
        await tester.tap(find.byTooltip('Shuffle'));
        await tester.tap(find.byTooltip('Previous'));
        await tester.tap(find.byTooltip('Pause'));
        await tester.tap(find.byTooltip('Next'));
        await tester.tap(find.byTooltip('Repeat'));
        await tester.pump();

        expect(favoriteTaps, 1);
        expect(shuffleTaps, 1);
        expect(previousTaps, 1);
        expect(playPauseTaps, 1);
        expect(nextTaps, 1);
        expect(repeatTaps, 1);
      },
    );

    testWidgets(
      'active state renders flexible FLAC · 24-bit / 96 kHz quality badge',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            NowPlayingScreen(
              state: FlumusicViewState.active,
              playbackState: _samplePlaybackState(
                currentTrack: _sampleTrack(),
                activeCodec: AudioCodec.flac,
                activeQuality: AudioQuality.lossless,
              ),
              qualityBadgeOverride: 'FLAC · 24-bit / 96 kHz',
            ),
          ),
        );

        expect(find.text('FLAC · 24-bit / 96 kHz'), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );
  });

  group('TrackActionsSheet from NowPlayingScreen', () {
    testWidgets(
      'tapping more button opens sheet with all 5 actions and invokes callback on tap',
      (WidgetTester tester) async {
        int addToQueueCount = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            NowPlayingScreen(
              state: FlumusicViewState.active,
              playbackState: _samplePlaybackState(
                currentTrack: _sampleTrack(),
              ),
              onAddToQueue: () => addToQueueCount++,
            ),
          ),
        );

        await tester.tap(find.byIcon(CupertinoIcons.ellipsis));
        await tester.pumpAndSettle();

        expect(find.byType(TrackActionsSheet), findsOneWidget);
        expect(find.text('Play Next'), findsOneWidget);
        expect(find.text('Add to Queue'), findsOneWidget);
        expect(find.text('Add to Playlist'), findsOneWidget);
        expect(find.text('Go to Artist'), findsOneWidget);
        expect(find.text('Share'), findsOneWidget);

        await tester.tap(find.text('Add to Queue'));
        await tester.pumpAndSettle();

        expect(addToQueueCount, 1);
        expect(find.byType(TrackActionsSheet), findsNothing);
      },
    );
  });

  group('SyncedLyricsScreen (SCR-05)', () {
    testWidgets('loading state renders FlumusicSkeletonList',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const SyncedLyricsScreen(state: FlumusicViewState.loading),
        ),
      );

      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets('empty state renders No synced lyrics available',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const SyncedLyricsScreen(state: FlumusicViewState.empty),
        ),
      );

      expect(find.text('No synced lyrics available'), findsOneWidget);
    });

    testWidgets('error state renders FlumusicErrorCard and triggers Retry',
        (WidgetTester tester) async {
      int retryCount = 0;

      await tester.pumpWidget(
        _wrapWithApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.error,
            errorCode: 'ERR_LYRICS_503',
            onRetry: () => retryCount++,
          ),
        ),
      );

      expect(find.byType(FlumusicErrorCard), findsOneWidget);
      expect(find.text('ERR_LYRICS_503'), findsOneWidget);

      await tester.tap(find.text('Retry'));
      await tester.pump();
      expect(retryCount, 1);
    });

    testWidgets(
      'active state highlights active line, invokes onLineTap, and shows LRCLIB attribution',
      (WidgetTester tester) async {
        LyricsLine? tappedLine;
        final List<LyricsLine> lines = _sampleLyrics();

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              source: LyricsSource.lrclib,
              positionMs: BigInt.from(12000),
              onLineTap: (LyricsLine line) => tappedLine = line,
            ),
          ),
        );

        expect(find.text('City lights dissolve in rain'), findsOneWidget);
        expect(find.text('Echoes calling out your name'), findsOneWidget);
        expect(find.text('Dancing through the quiet dark'), findsOneWidget);
        expect(find.text('Letras · LRCLIB'), findsOneWidget);

        // Active line (index 1) has displayLgMobile style; no ImageFiltered blur is used.
        final Text activeText =
            tester.widget<Text>(find.text('Echoes calling out your name'));
        expect(
          activeText.style?.fontSize,
          FlumusicTypography.displayLgMobile.fontSize,
        );
        // GPU-friendly ShaderMask replaces expensive ImageFiltered blur.
        expect(find.byType(ImageFiltered), findsNothing);
        expect(find.byType(ShaderMask), findsOneWidget);

        await tester.tap(find.text('Dancing through the quiet dark'));
        await tester.pump();
        expect(tappedLine, lines[2]);
      },
    );

    testWidgets(
      'active state displays Embedded lyrics for LyricsSource.embedded',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: _sampleLyrics(),
              source: LyricsSource.embedded,
              positionMs: BigInt.from(5000),
            ),
          ),
        );

        expect(find.text('Letras · Integradas'), findsOneWidget);
        expect(find.text('Letras · LRCLIB'), findsNothing);
      },
    );

    testWidgets('active state omits attribution for LyricsSource.none',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          SyncedLyricsScreen(
            state: FlumusicViewState.active,
            track: _sampleTrack(),
            lines: _sampleLyrics(),
            source: LyricsSource.none,
            positionMs: BigInt.from(5000),
          ),
        ),
      );

      expect(find.text('Letras · LRCLIB'), findsNothing);
      expect(find.text('Letras · Integradas'), findsNothing);
    });

    testWidgets(
      'FPS protection omits ImageFiltered when isPowerSaveMode is true',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: _sampleLyrics(),
              source: LyricsSource.lrclib,
              positionMs: BigInt.from(12000),
              isPowerSaveMode: true,
            ),
          ),
        );

        expect(find.byType(ImageFiltered), findsNothing);
      },
    );

    testWidgets(
      'FPS protection omits ImageFiltered when MediaQuery disableAnimations is true',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            MediaQuery(
              data: const MediaQueryData(disableAnimations: true),
              child: SyncedLyricsScreen(
                state: FlumusicViewState.active,
                track: _sampleTrack(),
                lines: _sampleLyrics(),
                source: LyricsSource.lrclib,
                positionMs: BigInt.from(12000),
              ),
            ),
          ),
        );

        expect(find.byType(ImageFiltered), findsNothing);
      },
    );
  });

  group('UpNextQueueSheet (SCR-06)', () {
    testWidgets('loading state renders FlumusicSkeletonList',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const Scaffold(
            body: UpNextQueueSheet(state: FlumusicViewState.loading),
          ),
        ),
      );

      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets('empty state renders Your queue is empty',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const Scaffold(
            body: UpNextQueueSheet(state: FlumusicViewState.empty),
          ),
        ),
      );

      expect(find.text('Your queue is empty'), findsOneWidget);
    });

    testWidgets('error state renders FlumusicErrorCard and triggers Retry',
        (WidgetTester tester) async {
      int retryCount = 0;

      await tester.pumpWidget(
        _wrapWithApp(
          Scaffold(
            body: UpNextQueueSheet(
              state: FlumusicViewState.error,
              errorCode: 'ERR_QUEUE_01',
              onRetry: () => retryCount++,
            ),
          ),
        ),
      );

      expect(find.byType(FlumusicErrorCard), findsOneWidget);
      expect(find.text('ERR_QUEUE_01'), findsOneWidget);

      await tester.tap(find.text('Retry'));
      await tester.pump();
      expect(retryCount, 1);
    });

    testWidgets(
      'active state renders current track card, Playing Next controls, and ReorderableListView',
      (WidgetTester tester) async {
        int shuffleTaps = 0;
        int repeatTaps = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            Scaffold(
              body: UpNextQueueSheet(
                state: FlumusicViewState.active,
                queue: _sampleQueue(shuffleEnabled: true),
                isPlaying: true,
                onToggleShuffle: () => shuffleTaps++,
                onCycleRepeat: () => repeatTaps++,
              ),
            ),
          ),
        );

        expect(find.text('Midnight Echoes'), findsOneWidget);
        expect(find.byIcon(CupertinoIcons.waveform), findsOneWidget);
        expect(find.text('Playing Next'), findsOneWidget);
        expect(find.text('Shuffle'), findsOneWidget);
        expect(find.text('Repeat'), findsOneWidget);

        await tester.tap(find.text('Shuffle'));
        await tester.tap(find.text('Repeat'));
        await tester.pump();
        expect(shuffleTaps, 1);
        expect(repeatTaps, 1);

        expect(find.byType(ReorderableListView), findsOneWidget);
        expect(find.text('Amber Horizon'), findsOneWidget);
        expect(find.text('Neon Rain'), findsOneWidget);
        expect(find.byIcon(CupertinoIcons.line_horizontal_3), findsNWidgets(2));

        final Text durationText = tester.widget<Text>(find.text('3:05'));
        expect(
          durationText.style?.fontFeatures,
          contains(const FontFeature.tabularFigures()),
        );
      },
    );
  });

  group('Navigation CMP-01 -> SCR-04', () {
    testWidgets(
      'tapping MiniPlayer inside AppShell pushes NowPlayingScreen with 280ms surfaceEnter transition',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            AppShell(
              playbackState: _samplePlaybackState(
                currentTrack: _sampleTrack(),
              ),
              homeBuilder: (BuildContext context, EdgeInsets padding) =>
                  const Center(child: Text('Home Tab')),
            ),
          ),
        );

        expect(find.byType(MiniPlayer), findsOneWidget);
        expect(find.byType(NowPlayingScreen), findsNothing);

        await tester.tap(find.byType(MiniPlayer));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        // Route transition should use FlumusicMotion.surfaceEnter (280ms).
        final BuildContext nowPlayingContext =
            tester.element(find.byType(NowPlayingScreen));
        final ModalRoute<dynamic>? pushedRoute =
            ModalRoute.of(nowPlayingContext);
        expect(pushedRoute, isA<PageRouteBuilder<void>>());
        final PageRouteBuilder<void> pageRoute =
            pushedRoute! as PageRouteBuilder<void>;
        expect(pageRoute.transitionDuration, FlumusicMotion.surfaceEnter);
        expect(
          pageRoute.transitionDuration,
          const Duration(milliseconds: 280),
        );

        await tester.pumpAndSettle();
        expect(find.byType(NowPlayingScreen), findsOneWidget);
        expect(find.text('Midnight Echoes'), findsWidgets);
        expect(find.text('Nocturne Collective'), findsWidgets);
      },
    );
  });
}
