import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' show FragmentProgram;

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/glass_surface.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

double _relativeLuminance(Color c) {
  double linearize(double v) =>
      v <= 0.03928 ? v / 12.92 : math.pow((v + 0.055) / 1.055, 2.4).toDouble();
  return 0.2126 * linearize(c.r) +
      0.7152 * linearize(c.g) +
      0.0722 * linearize(c.b);
}

double _contrastRatio(Color a, Color b) {
  final double l1 = _relativeLuminance(a);
  final double l2 = _relativeLuminance(b);
  final double hi = math.max(l1, l2);
  final double lo = math.min(l1, l2);
  return (hi + 0.05) / (lo + 0.05);
}

PlaybackState _samplePlayback() => PlaybackState(
      status: PlaybackStatus.playing,
      currentTrack: Track(
        id: const TrackId(provider: ProviderId.youTube, externalId: 'lg-v2-1'),
        title: 'Liquid Prism',
        artist: 'Optic Wave',
        album: 'Refraction',
        durationMs: BigInt.from(210000),
        explicit: false,
      ),
      positionMs: BigInt.from(45000),
      bufferedMs: BigInt.from(210000),
      durationMs: BigInt.from(210000),
      queueIndex: BigInt.zero,
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      audioFocusDucked: false,
      outputLatencyMs: 0,
      activeCodec: AudioCodec.opus,
      activeQuality: AudioQuality.high,
    );

void main() {
  tearDown(LiquidGlassShaderSupport.debugReset);

  group('FlumusicGlassPresets & theme saturation matrix (Fase 07)', () {
    test('resolves dark, amoled, light, and system modes accurately', () {
      expect(
        FlumusicGlassPresets.resolve(
          themeMode: AppThemeMode.dark,
          brightness: Brightness.dark,
        ),
        FlumusicGlassPresets.dark,
      );
      expect(
        FlumusicGlassPresets.resolve(
          themeMode: AppThemeMode.amoled,
          brightness: Brightness.dark,
        ),
        FlumusicGlassPresets.amoled,
      );
      expect(
        FlumusicGlassPresets.resolve(
          themeMode: AppThemeMode.light,
          brightness: Brightness.light,
        ),
        FlumusicGlassPresets.light,
      );
      expect(
        FlumusicGlassPresets.resolve(
          themeMode: AppThemeMode.system,
          brightness: Brightness.light,
        ),
        FlumusicGlassPresets.light,
      );
      expect(
        FlumusicGlassPresets.resolve(
          themeMode: AppThemeMode.system,
          brightness: Brightness.dark,
        ),
        FlumusicGlassPresets.dark,
      );
    });

    test(
      'blurSigma and tintAlpha grow monotonically with tintLevel while refractDp and chromaDp soften',
      () {
        for (final LiquidGlassThemePreset preset in const <LiquidGlassThemePreset>[
          FlumusicGlassPresets.dark,
          FlumusicGlassPresets.amoled,
          FlumusicGlassPresets.light,
        ]) {
          expect(preset.blurSigmaFor(0.0), lessThan(preset.blurSigmaFor(0.5)));
          expect(preset.blurSigmaFor(0.5), lessThan(preset.blurSigmaFor(1.0)));

          expect(preset.tintAlphaFor(0.0), lessThan(preset.tintAlphaFor(0.5)));
          expect(preset.tintAlphaFor(0.5), lessThan(preset.tintAlphaFor(1.0)));

          expect(preset.refractDpFor(0.0), greaterThan(preset.refractDpFor(0.5)));
          expect(preset.refractDpFor(0.5), greaterThan(preset.refractDpFor(1.0)));

          expect(preset.chromaDpFor(0.0), greaterThan(preset.chromaDpFor(0.5)));
          expect(preset.chromaDpFor(0.5), greaterThan(preset.chromaDpFor(1.0)));

          // WCAG AA contrast floor for primary text on each theme's tint surface.
          expect(
            _contrastRatio(preset.foregroundPrimaryColor, preset.tintColor),
            greaterThanOrEqualTo(4.5),
            reason: 'Expected >= 4.5:1 contrast for ${preset.name}',
          );
        }
      },
    );

    test(
      'buildThemeSaturationMatrix preserves Rec.709 neutral luminance with zero additive gray offset',
      () {
        for (final LiquidGlassThemePreset preset in const <LiquidGlassThemePreset>[
          FlumusicGlassPresets.dark,
          FlumusicGlassPresets.amoled,
          FlumusicGlassPresets.light,
        ]) {
          final List<double> m = buildThemeSaturationMatrix(preset);
          expect(m.length, 20);
          expect(m[0] + m[1] + m[2], closeTo(1.0, 1e-6));
          expect(m[5] + m[6] + m[7], closeTo(1.0, 1e-6));
          expect(m[10] + m[11] + m[12], closeTo(1.0, 1e-6));
          // Zero additive offset keeps AMOLED #000000 pure black.
          expect(m[4], 0.0);
          expect(m[9], 0.0);
          expect(m[14], 0.0);
        }
      },
    );
  });

  group('buildLiquidGlassUniforms (slots 0..21)', () {
    test('packs 22 finite DPR-scaled floats and clamps FlumusicRadius.full safely', () {
      final List<double> darkUniforms = buildLiquidGlassUniforms(
        preset: FlumusicGlassPresets.dark,
        tintLevel: 0.45,
        borderRadius: FlumusicRadius.full,
        devicePixelRatio: 2.5,
        surfaceSize: const Size(360.0, 68.0),
        surfaceOrigin: const Offset(16.0, 620.0),
      );

      expect(darkUniforms.length, kLiquidGlassUniformCount);
      expect(kLiquidGlassUniformCount, 22);
      for (final double v in darkUniforms) {
        expect(v.isFinite, isTrue);
      }

      expect(darkUniforms[kLiquidGlassUniformWidgetWidthPx], closeTo(900.0, 1e-3));
      expect(darkUniforms[kLiquidGlassUniformWidgetHeightPx], closeTo(170.0, 1e-3));
      expect(darkUniforms[kLiquidGlassUniformOriginX], closeTo(40.0, 1e-3));
      expect(darkUniforms[kLiquidGlassUniformOriginY], closeTo(1550.0, 1e-3));
      // Clamped to half height (34 dp) * 2.5 dpr = 85 px.
      expect(darkUniforms[kLiquidGlassUniformRadiusPx], closeTo(85.0, 1e-3));
      expect(darkUniforms[kLiquidGlassUniformDpr], closeTo(2.5, 1e-6));
      expect(
        darkUniforms[kLiquidGlassUniformBevelWidthDp],
        closeTo(FlumusicGlassPresets.dark.bevelWidthDp, 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformRefractDp],
        closeTo(FlumusicGlassPresets.dark.refractDpFor(0.45), 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformChromaDp],
        closeTo(FlumusicGlassPresets.dark.chromaDpFor(0.45), 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformSaturation],
        closeTo(FlumusicGlassPresets.dark.saturation, 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformVibrance],
        closeTo(FlumusicGlassPresets.dark.vibrance, 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformRimIntensity],
        closeTo(FlumusicGlassPresets.dark.rimIntensity, 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformMagnification],
        closeTo(FlumusicGlassPresets.dark.magnification, 1e-6),
      );
      expect(
        darkUniforms[kLiquidGlassUniformMirrorReflectivity],
        closeTo(FlumusicGlassPresets.dark.mirrorReflectivity, 1e-6),
      );
      expect(darkUniforms[kLiquidGlassUniformIsLightTheme], 0.0);

      final List<double> lightUniforms = buildLiquidGlassUniforms(
        preset: FlumusicGlassPresets.light,
        tintLevel: 0.45,
        borderRadius: 30.0,
        devicePixelRatio: 3.0,
        surfaceSize: const Size(60.0, 60.0),
        overrides: const LiquidGlassTuneOverrides(
          refractDp: 16.0,
          magnification: 0.065,
          mirrorReflectivity: 1.15,
          chromaDp: 1.5,
          saturation: 1.55,
          rimIntensity: 0.9,
          tintAlpha: 0.14,
        ),
      );

      expect(lightUniforms[kLiquidGlassUniformIsLightTheme], 1.0);
      expect(lightUniforms[kLiquidGlassUniformRefractDp], 16.0);
      expect(lightUniforms[kLiquidGlassUniformMagnification], 0.065);
      expect(lightUniforms[kLiquidGlassUniformMirrorReflectivity], 1.15);
      expect(lightUniforms[kLiquidGlassUniformChromaDp], 1.5);
      expect(lightUniforms[kLiquidGlassUniformSaturation], 1.55);
      expect(lightUniforms[kLiquidGlassUniformRimIntensity], 0.9);
      expect(lightUniforms[kLiquidGlassUniformTintAlpha], 0.14);
    });
  });

  group('Accessibility & capability gates (highContrast + reactive shader support)', () {
    test('highContrast disables shader and degrades liquidGlass to normal', () {
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: false,
          highContrast: true,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.regular,
        ),
        isFalse,
      );
      expect(
        resolveEffectiveVisualStyle(
          FlumusicVisualStyle.liquidGlass,
          isPowerSaveMode: false,
          disableAnimations: false,
          highContrast: true,
        ),
        FlumusicVisualStyle.normal,
      );
    });

    testWidgets(
      'LiquidGlassShaderSupport notifies revision on deferred loader completion and emits deduplicated diagnostics',
      (WidgetTester tester) async {
        final Completer<FragmentProgram> completer =
            Completer<FragmentProgram>();
        final List<String> diagLines = <String>[];

        LiquidGlassShaderSupport.debugAndroidSdkIntOverride = 33;
        LiquidGlassShaderSupport.debugIsShaderFilterSupportedOverride = true;
        LiquidGlassShaderSupport.debugProgramLoader = (_) => completer.future;
        LiquidGlassShaderSupport.debugDiagnosticSink = diagLines.add;

        await tester.pumpWidget(
          const MediaQuery(
            data: MediaQueryData(devicePixelRatio: 2.0),
            child: Directionality(
              textDirection: TextDirection.ltr,
              child: FlumusicVisualStyleScope(
                style: FlumusicVisualStyle.liquidGlass,
                glassTintLevel: 0.45,
                themeMode: AppThemeMode.amoled,
                child: Center(
                  child: SizedBox(
                    width: 300,
                    height: 60,
                    child: GlassSurface(
                      key: ValueKey<String>('app_shell_floating_nav_pill'),
                      useBlur: false,
                      variant: GlassSurfaceVariant.regular,
                      showOuterShadow: true,
                      borderRadius: 32.0,
                      child: Text('Dock'),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );

        expect(LiquidGlassShaderSupport.loadAttempted, isTrue);
        expect(diagLines.length, 1);
        expect(diagLines.first, contains('target=nav_pill'));
        expect(diagLines.first, contains('route=FALLBACK_BACKDROP'));
        expect(diagLines.first, contains('sdk=33'));
        expect(diagLines.first, contains('shaderFilterSupported=true'));
        expect(diagLines.first, contains('size=300.0x60.0'));
        expect(diagLines.first, contains('dpr=2.00'));
        expect(diagLines.first, contains('theme=amoled'));

        final int revBefore = LiquidGlassShaderSupport.revision.value;
        completer.completeError(StateError('Shader compile failed on test GPU'));
        // First pump flushes the async error microtask (which notifies revision);
        // second pump executes the reactive rebuild scheduled by ValueListenableBuilder.
        await tester.pump();
        await tester.pump();

        expect(LiquidGlassShaderSupport.revision.value, greaterThan(revBefore));
        expect(LiquidGlassShaderSupport.lastLoadError, contains('Shader compile failed'));
        expect(tester.takeException(), isNull);
        expect(find.byType(BackdropFilter), findsOneWidget);
        // State signature changed because loadError changed -> logs updated line once.
        expect(diagLines.length, 2);
        expect(diagLines.last, contains('loadError=Bad state: Shader compile failed'));

        // Re-pumping with identical state must not spam diagnostics.
        await tester.pump();
        expect(diagLines.length, 2);
      },
    );
  });

  group('AppShell + MiniPlayer bounded shader targets & theme-aware scroll fade', () {
    testWidgets(
      'MiniPlayer, dock pill, and Search button all receive positive bounded dimensions and emit diagnostics',
      (WidgetTester tester) async {
        final List<String> diagLines = <String>[];
        LiquidGlassShaderSupport.debugAndroidSdkIntOverride = 33;
        LiquidGlassShaderSupport.debugIsShaderFilterSupportedOverride = false;
        LiquidGlassShaderSupport.debugDiagnosticSink = diagLines.add;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: AppShell(
                playbackState: _samplePlayback(),
                onPlayPause: () {},
                homeBuilder: (BuildContext context, EdgeInsets padding) =>
                    const SizedBox.expand(),
              ),
            ),
          ),
        );
        await tester.pump();

        final GlassSurface miniGlass = tester.widget<GlassSurface>(
          find.byKey(const ValueKey<String>('mini_player_glass_surface')),
        );
        final GlassSurface navGlass = tester.widget<GlassSurface>(
          find.byKey(const ValueKey<String>('app_shell_floating_nav_pill')),
        );
        final GlassSurface searchGlass = tester.widget<GlassSurface>(
          find.byKey(const ValueKey<String>('app_shell_floating_search_button')),
        );

        expect(miniGlass.isShaderPrototypeTarget, isTrue);
        expect(navGlass.isShaderPrototypeTarget, isTrue);
        expect(searchGlass.isShaderPrototypeTarget, isTrue);

        // Confirm all 3 floating targets have positive bounded width AND height (never 0.0x0.0).
        expect(
          diagLines.any((String l) => l.contains('target=mini_player')),
          isTrue,
        );
        expect(
          diagLines.any((String l) => l.contains('target=nav_pill')),
          isTrue,
        );
        expect(
          diagLines.any((String l) => l.contains('target=search_button')),
          isTrue,
        );
        for (final String line in diagLines) {
          expect(line, isNot(contains('size=0.0x0.0')));
        }
      },
    );

    testWidgets(
      'app_shell_scroll_edge_fade adapts to Light, AMOLED, and Dark themes with alpha <= 0.45',
      (WidgetTester tester) async {
        Future<LinearGradient> pumpAndReadFade(ThemeData theme) async {
          await tester.pumpWidget(
            MaterialApp(
              theme: theme,
              home: AppShell(
                homeBuilder: (BuildContext context, EdgeInsets padding) =>
                    const SizedBox.expand(),
              ),
            ),
          );
          await tester.pumpAndSettle();
          final DecoratedBox box = tester.widget<DecoratedBox>(
            find.byKey(const ValueKey<String>('app_shell_scroll_edge_fade')),
          );
          return (box.decoration as BoxDecoration).gradient! as LinearGradient;
        }

        final LinearGradient lightGrad = await pumpAndReadFade(FlumusicTheme.light());
        expect(
          lightGrad.colors.last.toARGB32() & 0x00FFFFFF,
          FlumusicLightColors.surface.toARGB32() & 0x00FFFFFF,
        );
        expect(lightGrad.colors.last.a, lessThanOrEqualTo(0.45));

        final LinearGradient amoledGrad = await pumpAndReadFade(FlumusicTheme.amoled());
        expect(
          amoledGrad.colors.last.toARGB32() & 0x00FFFFFF,
          FlumusicAmoledColors.surface.toARGB32() & 0x00FFFFFF,
        );
        expect(amoledGrad.colors.last.a, lessThanOrEqualTo(0.45));

        final LinearGradient darkGrad = await pumpAndReadFade(FlumusicTheme.dark());
        expect(
          darkGrad.colors.last.toARGB32() & 0x00FFFFFF,
          FlumusicColors.obsidian.toARGB32() & 0x00FFFFFF,
        );
        expect(darkGrad.colors.last.a, lessThanOrEqualTo(0.45));
      },
    );
  });
}
