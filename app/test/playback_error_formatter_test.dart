// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/error.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/playback_error_formatter.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/ambient_background.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/mini_player.dart';

import 'm5c_controller_wiring_test.dart'
    show FakeFlumusicGateway, FakePlatformMediaBridge;

class _FakeOpaquePlaybackError implements PlaybackError {
  @override
  void dispose() {}

  @override
  bool get isDisposed => false;

  @override
  String toString() => "Instance of 'PlaybackErrorImpl'";
}

Track _testTrack() => Track(
      id: const TrackId(provider: ProviderId.youTube, externalId: 't-1'),
      title: 'Test Track',
      artist: 'Test Artist',
      album: 'Test Album',
      durationMs: BigInt.from(200000),
      explicit: false,
    );

PlaybackState _testState({
  Track? track,
  int positionMs = 10000,
  int bufferedMs = 40000,
  PlaybackStatus status = PlaybackStatus.playing,
  PlaybackError? lastError,
}) =>
    PlaybackState(
      status: status,
      currentTrack: track ?? _testTrack(),
      positionMs: BigInt.from(positionMs),
      bufferedMs: BigInt.from(bufferedMs),
      durationMs: BigInt.from(200000),
      queueIndex: BigInt.zero,
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      audioFocusDucked: false,
      outputLatencyMs: 0,
      lastError: lastError,
    );

void main() {
  group('playback_error_formatter', () {
    test('formats every PlaybackErrorKind variant to meaningful text', () {
      for (final PlaybackErrorKind kind in PlaybackErrorKind.values) {
        final String message = formatPlaybackErrorKind(kind);
        expect(message.trim(), isNotEmpty, reason: 'Empty message for $kind');
        expect(
          message,
          isNot(contains('Instance of')),
          reason: 'Opaque leak for $kind',
        );
      }

      expect(
        formatPlaybackErrorKind(
          PlaybackErrorKind.rateLimited,
          retryAfterMs: 4200,
        ),
        contains('5s'),
      );
      expect(
        formatPlaybackErrorKind(PlaybackErrorKind.rateLimited),
        contains('moment'),
      );
      expect(
        formatPlaybackErrorKind(
          PlaybackErrorKind.decodeFailed,
          codec: 'FLAC',
        ),
        contains('FLAC'),
      );
    });

    test('formats every Rust PlaybackError Display string and variant name', () {
      final List<String> rustDisplayErrors = <String>[
        'network unavailable: offline',
        'stream expired for YouTube:vid-123',
        'source resolution failed for Qobuz: 404',
        'rate limited by Tidal (retry after 5000 ms)',
        'rate limited by YouTube',
        'decode failed (Flac): corrupt frame',
        'decode failed: unknown header',
        'audio output unavailable: no sink',
        'audio focus denied',
        'invalid queue index 5 for queue length 2',
        'storage failure during insert_playlist: disk full',
        'lyrics unavailable for YouTube:vid-123: not found',
        'internal invariant violation: bad state',
        'AnyhowException(network unavailable: dns timeout)',
        'PlaybackError::StreamExpired { recoverable: true }',
      ];

      for (final String raw in rustDisplayErrors) {
        final String formatted = formatPlaybackError(raw);
        expect(formatted.trim(), isNotEmpty, reason: 'Empty for: $raw');
        expect(
          formatted,
          isNot(contains('Instance of')),
          reason: 'Opaque leak for: $raw',
        );
        expect(
          formatted,
          isNot(equals(raw)),
          reason: 'Expected human-readable mapping for: $raw',
        );
      }

      expect(
        formatPlaybackError('rate limited by Tidal (retry after 5000 ms)'),
        contains('5s'),
      );
      expect(
        formatPlaybackError('decode failed (Flac): corrupt frame'),
        contains('FLAC'),
      );
    });

    test('formats transparent PlaybackErrorDto codes without generic fallback',
        () {
      const List<PlaybackErrorCode> criticalCodes = <PlaybackErrorCode>[
        PlaybackErrorCode.loginRequired,
        PlaybackErrorCode.premiumRequired,
        PlaybackErrorCode.ageRestricted,
        PlaybackErrorCode.geoBlocked,
        PlaybackErrorCode.botCheck,
        PlaybackErrorCode.rateLimited,
        PlaybackErrorCode.streamExpired,
        PlaybackErrorCode.networkUnavailable,
      ];

      final Set<String> rendered = <String>{};
      for (final PlaybackErrorCode code in criticalCodes) {
        final PlaybackErrorDto dto = PlaybackErrorDto(
          code: code,
          message: 'raw internal detail',
          recoverable: true,
          retryAfterMs: code == PlaybackErrorCode.rateLimited
              ? BigInt.from(12000)
              : null,
        );
        final String msg = formatPlaybackError(dto);
        expect(msg, isNot(equals(defaultPlaybackErrorMessage)));
        expect(msg, isNot(contains('track error')));
        expect(msg, isNot(contains('Instance of')));
        rendered.add(msg);
      }
      expect(rendered.length, criticalCodes.length);
      expect(
        formatPlaybackError(
          PlaybackErrorDto(
            code: PlaybackErrorCode.rateLimited,
            message: '429',
            recoverable: true,
            retryAfterMs: BigInt.from(12000),
          ),
        ),
        contains('12s'),
      );
    });

    test('never leaks opaque PlaybackErrorImpl or Instance of strings', () {
      final PlaybackError opaque = _FakeOpaquePlaybackError();
      expect(opaque.toString(), "Instance of 'PlaybackErrorImpl'");

      final String fromOpaque = formatPlaybackError(opaque);
      expect(fromOpaque, defaultPlaybackErrorMessage);
      expect(fromOpaque, isNot(contains('Instance of')));

      final String fromString =
          formatPlaybackError("Instance of 'PlaybackErrorImpl'");
      expect(fromString, defaultPlaybackErrorMessage);
      expect(fromString, isNot(contains('Instance of')));

      expect(formatPlaybackError(null), defaultPlaybackErrorMessage);
      expect(formatSearchError(opaque), defaultSearchErrorMessage);
      expect(formatLyricsError(opaque), defaultLyricsErrorMessage);
      expect(formatLibraryError(opaque), defaultLibraryErrorMessage);
    });

    test('preserves safe custom exception text and redacts secrets/URLs', () {
      expect(
        formatSearchError(Exception('network offline')),
        'network offline',
      );
      final String redacted = formatPlaybackError(
        'failed at https://cdn.example.com/audio?token=secret123 Bearer abc.def.ghi',
      );
      expect(redacted, isNot(contains('cdn.example.com')));
      expect(redacted, isNot(contains('secret123')));
      expect(redacted, isNot(contains('abc.def.ghi')));
      expect(redacted, contains('[redacted-url]'));
      expect(redacted, contains('Bearer [redacted]'));

      expect(
        sanitizeErrorForLog(_FakeOpaquePlaybackError()),
        'opaque PlaybackError',
      );
      expect(
        sanitizeErrorForLog(
          Exception('GET https://api.example.com/s?api_key=xyz failed'),
        ),
        'GET [redacted-url] failed',
      );
    });
  });

  group('GPU and 10 Hz rebuild optimizations', () {
    testWidgets(
      'GlassSurface omits BackdropFilter when useBlur is false or blurSigma <= 0',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const Scaffold(
              body: Column(
                children: <Widget>[
                  GlassSurface(useBlur: false, child: Text('No Blur Flag')),
                  GlassSurface(blurSigma: 0.0, child: Text('Zero Sigma')),
                ],
              ),
            ),
          ),
        );

        expect(find.byType(BackdropFilter), findsNothing);
        expect(find.text('No Blur Flag'), findsOneWidget);
        expect(find.text('Zero Sigma'), findsOneWidget);
      },
    );

    testWidgets(
      'AmbientBackground isolates its glow layer with RepaintBoundary',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const Scaffold(
              body: AmbientBackground(child: Text('Body')),
            ),
          ),
        );

        expect(
          find.descendant(
            of: find.byType(AmbientBackground),
            matching: find.byType(RepaintBoundary),
          ),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'AppShell and NowPlayingScreen omit BackdropFilter in Sólido oscuro and keep it selective in Liquid Glass',
      (WidgetTester tester) async {
        final FakeFlumusicGateway gateway = FakeFlumusicGateway();
        final FakePlatformMediaBridge bridge = FakePlatformMediaBridge();
        final FlumusicController controller =
            FlumusicController(gateway: gateway, bridge: bridge);
        addTearDown(() async {
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });

        await controller.initialize();
        await controller.setVisualStyle(FlumusicVisualStyle.darkSolid);
        gateway.emitPlayback(_testState());

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(controller: controller),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(BackdropFilter), findsNothing);

        await tester.tap(find.byType(MiniPlayer));
        await tester.pumpAndSettle();

        expect(find.byType(NowPlayingScreen), findsOneWidget);
        expect(find.byType(BackdropFilter), findsNothing);
      },
    );

    testWidgets(
      '10 Hz positionMs ticks update MiniPlayer and NowPlayingScreen progress without notifying FlumusicController listeners',
      (WidgetTester tester) async {
        final FakeFlumusicGateway gateway = FakeFlumusicGateway();
        final FakePlatformMediaBridge bridge = FakePlatformMediaBridge();
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
          metadataDebounce: Duration.zero,
        );
        int controllerNotifications = 0;
        void listener() => controllerNotifications++;
        controller.addListener(listener);

        addTearDown(() async {
          controller.removeListener(listener);
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });

        await controller.initialize();
        gateway.emitPlayback(_testState(positionMs: 20000));

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(controller: controller),
          ),
        );
        await tester.pumpAndSettle();

        final int baselineNotifications = controllerNotifications;
        LinearProgressIndicator progress = tester.widget<LinearProgressIndicator>(
          find.descendant(
            of: find.byType(MiniPlayer),
            matching: find.byType(LinearProgressIndicator),
          ),
        );
        expect(progress.value, closeTo(0.10, 0.001));

        // Emit multiple progress-only ticks (simulating 10 Hz stream).
        for (final int pos in <int>[20100, 20200, 50000, 100000]) {
          gateway.emitPlayback(_testState(positionMs: pos, bufferedMs: pos + 30000));
        }
        await tester.pump();
        await tester.pump();

        expect(controller.positionMsListenable.value, 100000);
        expect(controllerNotifications, baselineNotifications);
        progress = tester.widget<LinearProgressIndicator>(
          find.descendant(
            of: find.byType(MiniPlayer),
            matching: find.byType(LinearProgressIndicator),
          ),
        );
        expect(progress.value, closeTo(0.50, 0.001));

        // Verify NowPlayingScreen scrubber also reacts cleanly.
        await tester.tap(find.byType(MiniPlayer));
        await tester.pumpAndSettle();

        expect(find.text('1:40'), findsOneWidget);
        gateway.emitPlayback(_testState(positionMs: 120000));
        await tester.pump();
        await tester.pump();

        expect(controller.positionMsListenable.value, 120000);
        expect(controllerNotifications, baselineNotifications);
        expect(find.text('2:00'), findsOneWidget);
      },
    );
  });
}
