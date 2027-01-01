import 'dart:io';

import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack() {
  return Track(
    id: const TrackId(provider: ProviderId.youTube, externalId: 'vid-fase03'),
    title: 'Neon Horizon',
    artist: 'Prism Synth',
    album: 'Aurora',
    durationMs: BigInt.from(195000),
    artworkUrl: null,
    explicit: false,
  );
}

PlaybackState _samplePlaybackState() {
  return PlaybackState(
    status: PlaybackStatus.playing,
    currentTrack: _sampleTrack(),
    positionMs: BigInt.from(30000),
    bufferedMs: BigInt.from(120000),
    durationMs: BigInt.from(195000),
    queueIndex: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );
}

void main() {
  group('VisualPreferencesService theme & accent persistence (Fase 03)', () {
    test('persists and restores AppThemeMode, accent swatch, and dynamic flag',
        () async {
      final Directory tempDir =
          await Directory.systemTemp.createTemp('flumusic_fase03_prefs_');
      addTearDown(() async {
        if (tempDir.existsSync()) {
          await tempDir.delete(recursive: true);
        }
      });

      final VisualPreferencesService writer =
          VisualPreferencesService(storageDirectory: tempDir);
      await writer.setThemeMode(AppThemeMode.amoled);
      await writer.setAccentColorArgb(0xFF1ED760);
      await writer.setDynamicAccentFromArtwork(true);
      writer.dispose();

      final VisualPreferencesService reader =
          VisualPreferencesService(storageDirectory: tempDir);
      await reader.initialize();

      expect(reader.themeMode, AppThemeMode.amoled);
      expect(reader.accentColorArgb, 0xFF1ED760);
      expect(reader.dynamicAccentFromArtwork, isTrue);
      reader.dispose();
    });
  });

  group('Theme modes & ForceDarkContent (Fase 03)', () {
    testWidgets('AMOLED uses pure #000000 scaffold background on SettingsScreen',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.amoled(),
          home: const SettingsScreen(isPowerSaveMode: true),
        ),
      );

      final Scaffold scaffold = tester.widget<Scaffold>(find.byType(Scaffold));
      expect(scaffold.backgroundColor, const Color(0xFF000000));
    });

    testWidgets('Light theme applies Brightness.light on SettingsScreen',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.light(),
          home: const SettingsScreen(isPowerSaveMode: true),
        ),
      );

      final BuildContext ctx = tester.element(find.byType(Scaffold));
      expect(Theme.of(ctx).brightness, Brightness.light);
    });

    testWidgets(
      'NowPlayingScreen and SyncedLyricsScreen stay dark under AppThemeMode.light',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: NowPlayingScreen(
              playbackState: _samplePlaybackState(),
              isPowerSaveMode: true,
            ),
          ),
        );

        final BuildContext npCtx =
            tester.element(find.byKey(const ValueKey<String>(
          'now_playing_close_button',
        )));
        expect(Theme.of(npCtx).brightness, Brightness.dark);

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: SyncedLyricsScreen(
              track: _sampleTrack(),
              lines: const <LyricsLine>[],
              positionMs: BigInt.from(1000),
              playbackStatus: PlaybackStatus.playing,
              isPowerSaveMode: true,
            ),
          ),
        );

        final BuildContext lyricsCtx = tester.element(find.byType(Scaffold));
        expect(Theme.of(lyricsCtx).brightness, Brightness.dark);
      },
    );

    testWidgets(
      'SettingsScreen updates theme mode, curated accent swatch, and dynamic accent',
      (WidgetTester tester) async {
        AppThemeMode? selectedMode;
        int? selectedAccent;
        bool? dynamicEnabled;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: SettingsScreen(
              isPowerSaveMode: true,
              onThemeModeChanged: (AppThemeMode m) => selectedMode = m,
              onAccentColorChanged: (int argb) => selectedAccent = argb,
              onDynamicAccentChanged: (bool enabled) => dynamicEnabled = enabled,
            ),
          ),
        );

        final Finder themeRow =
            find.byKey(const ValueKey<String>('settings_theme_mode_row'));
        await tester.scrollUntilVisible(themeRow, 200.0);
        await tester.tap(themeRow);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('settings_theme_mode_amoled')),
        );
        await tester.pumpAndSettle();
        expect(selectedMode, AppThemeMode.amoled);

        final Finder accentRow =
            find.byKey(const ValueKey<String>('settings_accent_color_row'));
        await tester.ensureVisible(accentRow);
        await tester.tap(accentRow);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('settings_accent_swatch_blue')),
        );
        await tester.pumpAndSettle();
        expect(selectedAccent, 0xFF3B82F6);

        await tester.tap(accentRow);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const ValueKey<String>('settings_accent_dynamic_switch')),
        );
        await tester.pumpAndSettle();
        expect(dynamicEnabled, isTrue);
      },
    );
  });
}
