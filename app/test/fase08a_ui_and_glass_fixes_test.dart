import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/liquid_glass_tuner.dart';
// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack() => Track(
      id: const TrackId(provider: ProviderId.youTube, externalId: 'vid-8a'),
      title: 'Crystal Glass',
      artist: 'Prism',
      album: 'Optics',
      durationMs: BigInt.from(200000),
      explicit: false,
    );

void main() {
  tearDown(() {
    LiquidGlassDebugTuner.debugReset();
    LiquidGlassShaderSupport.debugReset();
  });

  group('Fase 8A — Crystalline Liquid Glass presets & origin uniforms', () {
    test(
      'presets use minimal optical blurSigma & tintAlpha with convex lens magnification and mirror reflectivity across Dark, AMOLED, and Light',
      () {
        // Crystalline iOS 26 Liquid Glass tintAlpha: 0.14..0.24 Dark, 0.18..0.28 AMOLED, 0.24..0.38 Light.
        expect(FlumusicGlassPresets.dark.tintAlphaFor(0.0), closeTo(0.14, 1e-4));
        expect(FlumusicGlassPresets.dark.tintAlphaFor(1.0), closeTo(0.24, 1e-4));
        expect(FlumusicGlassPresets.amoled.tintAlphaFor(0.0), closeTo(0.18, 1e-4));
        expect(FlumusicGlassPresets.amoled.tintAlphaFor(1.0), closeTo(0.28, 1e-4));
        expect(FlumusicGlassPresets.light.tintAlphaFor(0.0), closeTo(0.24, 1e-4));
        expect(FlumusicGlassPresets.light.tintAlphaFor(1.0), closeTo(0.38, 1e-4));
        expect(FlumusicGlassPresets.light.ambientShadowAlpha, lessThanOrEqualTo(0.08));
        expect(FlumusicGlassPresets.light.contactShadowAlpha, lessThanOrEqualTo(0.05));

        for (final LiquidGlassThemePreset preset in const <LiquidGlassThemePreset>[
          FlumusicGlassPresets.dark,
          FlumusicGlassPresets.amoled,
          FlumusicGlassPresets.light,
        ]) {
          expect(preset.blurSigmaFor(0.0), closeTo(5.0, 1e-4));
          expect(preset.blurSigmaFor(0.45), inInclusiveRange(6.5, 7.2));
          expect(preset.blurSigmaFor(1.0), closeTo(9.0, 1e-4));
          expect(preset.bevelWidthDp, greaterThanOrEqualTo(18.0));
          expect(preset.refractDpFor(0.45), greaterThanOrEqualTo(10.0));
          expect(preset.magnification, greaterThan(0.0));
          expect(preset.mirrorReflectivity, greaterThanOrEqualTo(0.75));
        }

        final List<double> noOrigin = buildLiquidGlassUniforms(
          preset: FlumusicGlassPresets.dark,
          tintLevel: 0.45,
          borderRadius: 30.0,
          devicePixelRatio: 2.0,
          surfaceSize: const Size(60.0, 60.0),
        );
        expect(noOrigin[kLiquidGlassUniformOriginX], -1.0);
        expect(noOrigin[kLiquidGlassUniformOriginY], -1.0);

        final List<double> withOrigin = buildLiquidGlassUniforms(
          preset: FlumusicGlassPresets.dark,
          tintLevel: 0.45,
          borderRadius: 30.0,
          devicePixelRatio: 2.0,
          surfaceSize: const Size(60.0, 60.0),
          surfaceOrigin: const Offset(320.0, 740.0),
        );
        expect(withOrigin[kLiquidGlassUniformOriginX], closeTo(640.0, 1e-3));
        expect(withOrigin[kLiquidGlassUniformOriginY], closeTo(1480.0, 1e-3));
      },
    );

    testWidgets(
      'AppShell Search icon, dock items, and MiniPlayer text/icons keep full contrast and legibility shadows over clear glass',
      (WidgetTester tester) async {
        final PlaybackState playback = PlaybackState(
          status: PlaybackStatus.playing,
          currentTrack: _sampleTrack(),
          positionMs: BigInt.from(15000),
          bufferedMs: BigInt.from(200000),
          durationMs: BigInt.from(200000),
          queueIndex: BigInt.zero,
          repeatMode: RepeatMode.off,
          shuffleEnabled: false,
          audioFocusDucked: false,
          outputLatencyMs: 0,
          activeCodec: AudioCodec.opus,
          activeQuality: AudioQuality.high,
        );

        for (final (ThemeData theme, Color expectedInk) in <(ThemeData, Color)>[
          (FlumusicTheme.dark(), FlumusicColors.onSurface),
          (FlumusicTheme.light(), FlumusicLightColors.onSurface),
        ]) {
          await tester.pumpWidget(
            MaterialApp(
              theme: theme,
              home: FlumusicVisualStyleScope(
                style: FlumusicVisualStyle.liquidGlass,
                child: AppShell(
                  playbackState: playback,
                  onPlayPause: () {},
                  homeBuilder: (BuildContext context, EdgeInsets padding) =>
                      const SizedBox.expand(),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final Icon searchIcon = tester.widget<Icon>(
            find.descendant(
              of: find.byKey(
                const ValueKey<String>('app_shell_floating_search_button'),
              ),
              matching: find.byIcon(CupertinoIcons.search),
            ),
          );
          expect(searchIcon.color, expectedInk);
          expect(searchIcon.color!.a, closeTo(1.0, 1e-6));
          expect(searchIcon.shadows, isNotEmpty);

          final Icon homeIcon = tester.widget<Icon>(
            find.descendant(
              of: find.byKey(
                const ValueKey<String>('app_shell_floating_nav_pill'),
              ),
              matching: find.byIcon(CupertinoIcons.house_fill),
            ),
          );
          expect(homeIcon.shadows, isNotEmpty);

          final Text homeLabel = tester.widget<Text>(
            find.descendant(
              of: find.byKey(
                const ValueKey<String>('app_shell_floating_nav_pill'),
              ),
              matching: find.text('Home'),
            ),
          );
          expect(homeLabel.style?.shadows, isNotEmpty);

          final Text miniArtist = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const ValueKey<String>('mini_player_glass_surface')),
              matching: find.text('Prism'),
            ),
          );
          expect(miniArtist.style?.shadows, isNotEmpty);
        }
      },
    );
  });

  group('Fase 8A — Live Debug Tuner (strictly gated)', () {
    testWidgets(
      'hidden when tuner is disabled (release behavior) and exposes optical sliders + reset when enabled',
      (WidgetTester tester) async {
        // 1. Disabled (release simulation)
        LiquidGlassDebugTuner.debugIsEnabledOverride = false;
        LiquidGlassDebugTuner.showPanel();
        expect(LiquidGlassDebugTuner.panelVisible.value, isFalse);

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const SettingsScreen(
              initialVisualStyle: FlumusicVisualStyle.liquidGlass,
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const ValueKey<String>('settings_liquid_glass_tuner_row')),
          findsNothing,
        );

        // 2. Enabled (debug mode)
        LiquidGlassDebugTuner.debugIsEnabledOverride = true;
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(
              homeBuilder: (BuildContext context, EdgeInsets padding) =>
                  const SizedBox.expand(),
            ),
          ),
        );
        await tester.pumpAndSettle();

        LiquidGlassDebugTuner.showPanel();
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('liquid_glass_debug_tuner_panel')),
          findsOneWidget,
        );
        for (final String sliderKey in const <String>[
          'tuner_slider_blur_sigma',
          'tuner_slider_refraction',
          'tuner_slider_magnification',
          'tuner_slider_mirror_reflectivity',
          'tuner_slider_tint_alpha',
          'tuner_slider_rim_width',
          'tuner_slider_rim_intensity',
          'tuner_slider_saturation',
          'tuner_slider_chroma',
        ]) {
          expect(find.byKey(ValueKey<String>(sliderKey)), findsOneWidget);
        }

        // Apply override and verify snippet + reset clears it cleanly
        LiquidGlassDebugTuner.update(
          const LiquidGlassTuneOverrides(
            tintAlpha: 0.05,
            blurSigma: 0.8,
            magnification: 0.055,
            mirrorReflectivity: 1.05,
          ),
        );
        await tester.pump();
        expect(LiquidGlassDebugTuner.overrides.value?.tintAlpha, 0.05);
        expect(LiquidGlassDebugTuner.overrides.value?.magnification, 0.055);
        expect(LiquidGlassDebugTuner.overrides.value?.mirrorReflectivity, 1.05);

        final String snippet = LiquidGlassDebugTuner.formatPresetSnippet(
          preset: FlumusicGlassPresets.dark,
          tintLevel: 0.45,
          current: LiquidGlassDebugTuner.overrides.value,
        );
        expect(snippet, contains('tintAlpha: 0.050'));
        expect(snippet, contains('blurSigma: 0.80'));
        expect(snippet, contains('magnification: 0.055'));
        expect(snippet, contains('mirrorReflectivity: 1.05'));
        expect(snippet, contains('bevelWidthDp:'));

        await tester.tap(
          find.byKey(const ValueKey<String>('liquid_glass_tuner_reset_button')),
        );
        await tester.pump();
        expect(LiquidGlassDebugTuner.overrides.value, isNull);
      },
    );
  });

  group('Fase 8A — SearchScreen SafeArea & SyncedLyricsScreen swapped icons', () {
    testWidgets(
      'SearchScreen wraps top header in SafeArea(bottom: false) and clears Android status bar inset',
      (WidgetTester tester) async {
        const double statusBarHeight = 36.0;
        await tester.pumpWidget(
          const MediaQuery(
            data: MediaQueryData(
              size: Size(390.0, 844.0),
              padding: EdgeInsets.only(top: statusBarHeight),
            ),
            child: MaterialApp(
              home: Scaffold(
                body: SearchScreen(),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final SafeArea headerSafeArea = tester.widget<SafeArea>(
          find.byKey(const ValueKey<String>('search_header_safe_area')),
        );
        expect(headerSafeArea.top, isTrue);
        expect(headerSafeArea.bottom, isFalse);

        final double searchInputTop =
            tester.getTopLeft(find.byType(TextField)).dy;
        expect(
          searchInputTop,
          greaterThanOrEqualTo(statusBarHeight + FlumusicSpacing.md),
        );
      },
    );

    testWidgets(
      'SyncedLyricsScreen uses textformat_abc for Romanizar and globe for Traducir',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: SyncedLyricsScreen(
              track: _sampleTrack(),
              lines: <LyricsLine>[
                LyricsLine(startMs: BigInt.from(1000), text: 'こんにちは'),
              ],
              positionMs: BigInt.from(1200),
              playbackStatus: PlaybackStatus.playing,
              isPowerSaveMode: true,
              onToggleRomanize: () {},
              onToggleTranslate: () {},
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('lyrics_toggle_romanize_button'),
            ),
            matching: find.byIcon(CupertinoIcons.textformat_abc),
          ),
          findsOneWidget,
        );
        expect(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('lyrics_toggle_translate_button'),
            ),
            matching: find.byIcon(CupertinoIcons.globe),
          ),
          findsOneWidget,
        );
      },
    );
  });
}
