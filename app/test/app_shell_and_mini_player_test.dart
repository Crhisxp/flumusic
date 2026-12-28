import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/player_controls.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack({String? artworkUrl}) {
  return Track(
    id: const TrackId(provider: ProviderId.localFile, externalId: 'track-1'),
    title: 'Midnight Echoes',
    artist: 'Nocturne Collective',
    album: 'After Hours',
    durationMs: BigInt.from(200000),
    artworkUrl: artworkUrl,
    explicit: false,
  );
}

PlaybackState _sampleState({
  Track? currentTrack,
  PlaybackStatus status = PlaybackStatus.playing,
  int positionMs = 50000,
  int durationMs = 200000,
}) {
  return PlaybackState(
    status: status,
    currentTrack: currentTrack,
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(durationMs),
    durationMs: BigInt.from(durationMs),
    queueIndex: currentTrack == null ? null : BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );
}

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: Scaffold(body: child),
  );
}

void main() {
  group('MiniPlayer', () {
    testWidgets('hides when currentTrack is null', (tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          MiniPlayer(
            playbackState: _sampleState(
              currentTrack: null,
              status: PlaybackStatus.idle,
            ),
            onPlayPause: () {},
          ),
        ),
      );

      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.byType(IconButton), findsNothing);
    });

    testWidgets(
      'displays title, artist, play/pause callback, and 2px determinate progress bar',
      (tester) async {
        var playPauseTapped = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            MiniPlayer(
              playbackState: _sampleState(
                currentTrack: _sampleTrack(),
                status: PlaybackStatus.playing,
                positionMs: 50000,
                durationMs: 200000,
              ),
              onPlayPause: () => playPauseTapped++,
            ),
          ),
        );

        expect(find.text('Midnight Echoes'), findsOneWidget);
        expect(find.text('Nocturne Collective'), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.pause), findsOneWidget);

        await tester.tap(find.byType(IconButton));
        await tester.pump();
        expect(playPauseTapped, 1);

        final progressBar = tester.widget<LinearProgressIndicator>(
          find.byType(LinearProgressIndicator),
        );
        expect(progressBar.minHeight, 2);
        expect(progressBar.value, closeTo(0.25, 0.001));
      },
    );

    testWidgets(
      'displays buffering indicator and indeterminate progress bar when buffering',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            MiniPlayer(
              playbackState: _sampleState(
                currentTrack: _sampleTrack(),
                status: PlaybackStatus.buffering,
              ),
              onPlayPause: () {},
            ),
          ),
        );

        expect(find.byType(CircularProgressIndicator), findsOneWidget);
        expect(find.bySemanticsLabel('Buffering'), findsOneWidget);

        final progressBar = tester.widget<LinearProgressIndicator>(
          find.byType(LinearProgressIndicator),
        );
        expect(progressBar.minHeight, 2);
        expect(progressBar.value, isNull);
      },
    );
  });

  group('AppShell', () {
    testWidgets('switches cleanly between Home, Search, and Library tabs',
        (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: AppShell(
            homeBuilder: (context, padding) => const Text('Home Content'),
            searchBuilder: (context, padding) => const Text('Search Content'),
            libraryBuilder: (context, padding) => const Text('Library Content'),
          ),
        ),
      );

      expect(find.text('Home Content'), findsOneWidget);

      await tester.tap(find.byTooltip('Search'));
      await tester.pump();
      expect(find.text('Search Content'), findsOneWidget);

      await tester.tap(find.text('Library'));
      await tester.pump();
      expect(find.text('Library Content'), findsOneWidget);

      await tester.tap(find.text('Home'));
      await tester.pump();
      expect(find.text('Home Content'), findsOneWidget);
    });

    testWidgets(
      'reserves larger bottom contentPadding when MiniPlayer is visible vs hidden',
      (tester) async {
        EdgeInsets? paddingWithoutMiniPlayer;
        EdgeInsets? paddingWithMiniPlayer;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(
              homeBuilder: (context, padding) {
                paddingWithoutMiniPlayer = padding;
                return const SizedBox.expand();
              },
            ),
          ),
        );

        expect(paddingWithoutMiniPlayer, isNotNull);
        expect(
          paddingWithoutMiniPlayer!.bottom,
          greaterThanOrEqualTo(
            FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer,
          ),
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(
              playbackState: _sampleState(
                currentTrack: _sampleTrack(),
                status: PlaybackStatus.playing,
              ),
              onPlayPause: () {},
              homeBuilder: (context, padding) {
                paddingWithMiniPlayer = padding;
                return const SizedBox.expand();
              },
            ),
          ),
        );

        expect(paddingWithMiniPlayer, isNotNull);
        expect(
          paddingWithMiniPlayer!.bottom,
          greaterThanOrEqualTo(FlumusicLayout.bottomOverlayInsetWithMiniPlayer),
        );
        expect(
          paddingWithMiniPlayer!.bottom,
          greaterThan(paddingWithoutMiniPlayer!.bottom),
        );
      },
    );
  });
}
