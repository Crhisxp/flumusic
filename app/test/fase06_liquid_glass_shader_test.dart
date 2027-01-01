import 'dart:ui' show FragmentProgram;

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/widgets/glass_surface.dart';

void main() {
  tearDown(LiquidGlassShaderSupport.debugReset);

  group('shouldUseLiquidGlassShader', () {
    test('returns true only when all capability and style gates pass', () {
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 33,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: false,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.regular,
        ),
        isTrue,
      );
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 35,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: false,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.regular,
        ),
        isTrue,
      );
    });

    test('returns false on Android 10-12 or unknown SDK', () {
      for (final int? sdk in <int?>[null, 29, 30, 31, 32]) {
        expect(
          shouldUseLiquidGlassShader(
            androidSdkInt: sdk,
            isShaderFilterSupported: true,
            isPowerSaveMode: false,
            disableAnimations: false,
            style: FlumusicVisualStyle.liquidGlass,
            variant: GlassSurfaceVariant.regular,
          ),
          isFalse,
          reason: 'Expected false for SDK=$sdk',
        );
      }
    });

    test('returns false when shader filter unsupported, power save, reduced motion, normal style, or non-regular variant', () {
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: false,
          isPowerSaveMode: false,
          disableAnimations: false,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.regular,
        ),
        isFalse,
      );
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: true,
          isPowerSaveMode: true,
          disableAnimations: false,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.regular,
        ),
        isFalse,
      );
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: true,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.regular,
        ),
        isFalse,
      );
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: false,
          style: FlumusicVisualStyle.normal,
          variant: GlassSurfaceVariant.regular,
        ),
        isFalse,
      );
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: false,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.clear,
        ),
        isFalse,
      );
      expect(
        shouldUseLiquidGlassShader(
          androidSdkInt: 34,
          isShaderFilterSupported: true,
          isPowerSaveMode: false,
          disableAnimations: false,
          style: FlumusicVisualStyle.liquidGlass,
          variant: GlassSurfaceVariant.none,
        ),
        isFalse,
      );
    });
  });

  group('LiquidGlassShaderSupport', () {
    test('ensureProgramLoaded swallows loader errors and falls back to null', () async {
      LiquidGlassShaderSupport.debugProgramLoader = (String asset) async {
        expect(asset, LiquidGlassShaderSupport.shaderAsset);
        throw StateError('Simulated shader compile failure');
      };

      final FragmentProgram? program =
          await LiquidGlassShaderSupport.ensureProgramLoaded();
      expect(program, isNull);
      expect(LiquidGlassShaderSupport.loadAttempted, isTrue);
      expect(LiquidGlassShaderSupport.loadedProgram, isNull);
    });
  });

  group('GlassSurface.isShaderPrototypeTarget', () {
    test('targets only dock pill, search button, and MiniPlayer-style chrome', () {
      const GlassSurface navPill = GlassSurface(
        key: ValueKey<String>('app_shell_floating_nav_pill'),
        useBlur: false,
        variant: GlassSurfaceVariant.regular,
        child: SizedBox.shrink(),
      );
      const GlassSurface searchBtn = GlassSurface(
        key: ValueKey<String>('app_shell_floating_search_button'),
        useBlur: false,
        variant: GlassSurfaceVariant.regular,
        child: SizedBox.shrink(),
      );
      const GlassSurface miniPlayer = GlassSurface(
        useBlur: false,
        variant: GlassSurfaceVariant.regular,
        showOuterShadow: true,
        borderRadius: 26.0,
        child: SizedBox.shrink(),
      );
      const GlassSurface modalSheet = GlassSurface(
        useBlur: false,
        variant: GlassSurfaceVariant.regular,
        showOuterShadow: true,
        borderRadius: 22.0,
        child: SizedBox.shrink(),
      );
      const GlassSurface contentCard = GlassSurface(
        useBlur: false,
        variant: GlassSurfaceVariant.none,
        child: SizedBox.shrink(),
      );

      expect(navPill.isShaderPrototypeTarget, isTrue);
      expect(searchBtn.isShaderPrototypeTarget, isTrue);
      expect(miniPlayer.isShaderPrototypeTarget, isTrue);
      expect(modalSheet.isShaderPrototypeTarget, isFalse);
      expect(contentCard.isShaderPrototypeTarget, isFalse);
    });
  });

  group('GlassSurface shader fallback rendering', () {
    testWidgets(
      'degrades silently to BackdropFilter when shader load throws on Android 13+',
      (WidgetTester tester) async {
        LiquidGlassShaderSupport.debugAndroidSdkIntOverride = 33;
        LiquidGlassShaderSupport.debugIsShaderFilterSupportedOverride = true;
        LiquidGlassShaderSupport.debugProgramLoader = (_) async {
          throw Exception('GPU does not support fragment shader');
        };

        await tester.pumpWidget(
          const Directionality(
            textDirection: TextDirection.ltr,
            child: FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              glassTintLevel: 0.5,
              child: SizedBox(
                width: 240,
                height: 64,
                child: GlassSurface(
                  key: ValueKey<String>('app_shell_floating_nav_pill'),
                  useBlur: false,
                  variant: GlassSurfaceVariant.regular,
                  showOuterShadow: true,
                  borderRadius: 30.0,
                  child: Text('Dock'),
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        expect(tester.takeException(), isNull);
        expect(find.byType(BackdropFilter), findsOneWidget);
        expect(find.text('Dock'), findsOneWidget);
        expect(LiquidGlassShaderSupport.loadAttempted, isTrue);
        expect(LiquidGlassShaderSupport.loadedProgram, isNull);
      },
    );
  });
}
