import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/mini_player.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack() {
  return Track(
    id: const TrackId(provider: ProviderId.youTube, externalId: 'vid-fase02'),
    title: 'Solar Drift',
    artist: 'Luna Wave',
    album: 'Night Skies',
    durationMs: BigInt.from(210000),
    artworkUrl: null,
    explicit: false,
  );
}

PlaybackState _samplePlaybackState({
  PlaybackStatus status = PlaybackStatus.playing,
}) {
  return PlaybackState(
    status: status,
    currentTrack: _sampleTrack(),
    positionMs: BigInt.from(45000),
    bufferedMs: BigInt.from(180000),
    durationMs: BigInt.from(210000),
    queueIndex: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );
}

void main() {
  group('MiniPlayer gestures (Fase 02)', () {
    testWidgets(
      'swipe left/right skips tracks and swipe up or tap opens NowPlaying',
      (WidgetTester tester) async {
        int nextCalls = 0;
        int prevCalls = 0;
        int tapCalls = 0;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: Scaffold(
              body: Align(
                alignment: Alignment.bottomCenter,
                child: Padding(
                  padding: const EdgeInsets.all(16.0),
                  child: MiniPlayer(
                    playbackState: _samplePlaybackState(),
                    onPlayPause: () {},
                    onTap: () => tapCalls++,
                    onNextTrack: () => nextCalls++,
                    onPreviousTrack: () => prevCalls++,
                    isPowerSaveMode: true,
                  ),
                ),
              ),
            ),
          ),
        );

        final Finder surface = find.byKey(
          const ValueKey<String>('mini_player_gesture_surface'),
        );

        await tester.drag(surface, const Offset(-120.0, 0.0));
        await tester.pumpAndSettle();
        expect(nextCalls, 1);
        expect(prevCalls, 0);

        await tester.drag(surface, const Offset(120.0, 0.0));
        await tester.pumpAndSettle();
        expect(prevCalls, 1);

        await tester.drag(surface, const Offset(0.0, -80.0));
        await tester.pumpAndSettle();
        expect(tapCalls, 1);

        await tester.tap(find.text('Solar Drift'));
        await tester.pumpAndSettle();
        expect(tapCalls, 2);
      },
    );
  });

  group('NowPlayingScreen gestures & Sleep Timer (Fase 02)', () {
    testWidgets(
      'swipe down minimizes NowPlayingScreen and horizontal swipe on artwork changes track',
      (WidgetTester tester) async {
        int closeCalls = 0;
        int nextCalls = 0;
        int prevCalls = 0;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: NowPlayingScreen(
              playbackState: _samplePlaybackState(),
              isPowerSaveMode: true,
              onClose: () => closeCalls++,
              onNextTrack: () => nextCalls++,
              onPreviousTrack: () => prevCalls++,
            ),
          ),
        );

        final Finder artwork = find.byKey(
          const ValueKey<String>('now_playing_artwork_swipe_surface'),
        );
        await tester.drag(artwork, const Offset(-120.0, 0.0));
        await tester.pumpAndSettle();
        expect(nextCalls, 1);

        await tester.drag(artwork, const Offset(120.0, 0.0));
        await tester.pumpAndSettle();
        expect(prevCalls, 1);

        final Finder dismiss = find.byKey(
          const ValueKey<String>('now_playing_dismiss_gesture_surface'),
        );
        await tester.drag(dismiss, const Offset(0.0, 140.0));
        await tester.pumpAndSettle();
        expect(closeCalls, 1);
      },
    );

    testWidgets(
      'Sleep Timer presets, end-of-track, and cancel update top bar pill',
      (WidgetTester tester) async {
        final ValueNotifier<String?> timerLabel = ValueNotifier<String?>(null);
        addTearDown(timerLabel.dispose);

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: NowPlayingScreen(
              playbackState: _samplePlaybackState(),
              isPowerSaveMode: true,
              sleepTimerLabelListenable: timerLabel,
              onSetSleepTimerMinutes: (int m) {
                timerLabel.value = '${m.toString().padLeft(2, '0')}:00';
              },
              onSetSleepTimerEndOfTrack: () {
                timerLabel.value = 'Fin de pista';
              },
              onCancelSleepTimer: () {
                timerLabel.value = null;
              },
            ),
          ),
        );

        // Initially hidden
        expect(
          find.byKey(const ValueKey<String>('now_playing_sleep_timer_pill')),
          findsNothing,
        );

        // Open TrackActionsSheet -> Temporizador -> 30 min
        await tester.tap(
          find.byKey(const ValueKey<String>('now_playing_more_button')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('track_action_sleep_timer')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('sleep_timer_preset_30')),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('now_playing_sleep_timer_pill')),
          findsOneWidget,
        );
        expect(find.text('30:00'), findsOneWidget);

        // Switch to Al terminar esta canción
        await tester.tap(
          find.byKey(const ValueKey<String>('now_playing_more_button')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('track_action_sleep_timer')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('sleep_timer_end_of_track')),
        );
        await tester.pumpAndSettle();

        expect(find.text('Fin de pista'), findsOneWidget);

        // Cancel hides the pill
        await tester.tap(
          find.byKey(const ValueKey<String>('now_playing_more_button')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('track_action_sleep_timer')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('sleep_timer_cancel')),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('now_playing_sleep_timer_pill')),
          findsNothing,
        );
      },
    );
  });
}
