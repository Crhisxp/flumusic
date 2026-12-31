// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/ambient_background.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/state_views.dart';

void main() {
  group('Flumusic design tokens and theme', () {
    test('color tokens match Stitch hex values', () {
      expect(FlumusicColors.obsidian, const Color(0xFF0B0B0F));
      expect(FlumusicColors.surface, const Color(0xFF0B0B0F));
      expect(FlumusicColors.surfaceContainerLow, const Color(0xFF14141A));
      expect(FlumusicColors.surfaceContainer, const Color(0xFF1C1C24));
      expect(FlumusicColors.onSurface, const Color(0xFFFFFFFF));
      expect(FlumusicColors.onSurfaceVariant, const Color(0xFFB3B3BE));
      expect(FlumusicColors.muted, const Color(0xFF83838F));
      expect(FlumusicColors.primary, const Color(0xFFFFFFFF));
      expect(FlumusicColors.onPrimary, const Color(0xFF0B0B0F));
      expect(FlumusicColors.secondary, const Color(0xFFB3B3BE));
      expect(FlumusicColors.onSecondary, const Color(0xFF0B0B0F));
      expect(FlumusicColors.accent, const Color(0xFFFF375F));
      expect(FlumusicColors.onAccent, const Color(0xFF222222));
      expect(FlumusicColors.success, const Color(0xFF30D158));
      expect(FlumusicColors.warning, const Color(0xFFFFD60A));
      expect(FlumusicColors.error, const Color(0xFFFF453A));
      expect(FlumusicColors.glassBorder, const Color(0x1AFFFFFF));
    });

    test('radius, spacing, motion, and layout tokens match spec', () {
      expect(FlumusicRadius.sm, 8.0);
      expect(FlumusicRadius.base, 14.0);
      expect(FlumusicRadius.md, 16.0);
      expect(FlumusicRadius.lg, 18.0);
      expect(FlumusicRadius.xl, 22.0);
      expect(FlumusicRadius.full, 9999.0);

      expect(FlumusicSpacing.xs, 4.0);
      expect(FlumusicSpacing.sm, 8.0);
      expect(FlumusicSpacing.smMd, 12.0);
      expect(FlumusicSpacing.md, 16.0);
      expect(FlumusicSpacing.mdLg, 20.0);
      expect(FlumusicSpacing.lg, 24.0);
      expect(FlumusicSpacing.xl, 32.0);
      expect(FlumusicSpacing.xxl, 40.0);
      expect(FlumusicSpacing.section, 48.0);
      expect(FlumusicSpacing.pageMargin, 24.0);

      expect(FlumusicMotion.stateChange, const Duration(milliseconds: 120));
      expect(FlumusicMotion.surfaceEnter, const Duration(milliseconds: 280));
      expect(FlumusicMotion.surfaceExit, const Duration(milliseconds: 180));
      expect(FlumusicMotion.ambient, const Duration(milliseconds: 1200));

      expect(FlumusicLayout.miniPlayerHeight, 68.0);
      expect(FlumusicLayout.miniPlayerBottomGap, 8.0);
      expect(FlumusicLayout.bottomNavHeight, 64.0);
      expect(FlumusicLayout.bottomOverlayInsetWithMiniPlayer, 156.0);
      expect(FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer, 80.0);
    });

    test('FlumusicTheme.dark() uses Stitch fonts and tabular figures', () {
      final ThemeData theme = FlumusicTheme.dark();

      expect(theme.brightness, Brightness.dark);
      expect(theme.scaffoldBackgroundColor, FlumusicColors.obsidian);
      expect(theme.textTheme.displayLarge?.fontFamily, 'Red Hat Text');
      expect(theme.textTheme.headlineLarge?.fontFamily, 'Red Hat Text');
      expect(theme.textTheme.titleMedium?.fontFamily, 'Instrument Sans');
      expect(theme.textTheme.bodyMedium?.fontFamily, 'Instrument Sans');
      expect(theme.textTheme.labelSmall?.fontFamily, 'Instrument Sans');

      final TextStyle tabular = FlumusicTypography.tabular(
        FlumusicTypography.labelSm,
      );
      expect(
        tabular.fontFeatures,
        contains(const FontFeature.tabularFigures()),
      );
    });
  });

  group('GlassSurface', () {
    testWidgets('renders BackdropFilter in normal mode', (
      WidgetTester tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const Scaffold(
            body: GlassSurface(
              child: Text('Blurred'),
            ),
          ),
        ),
      );

      expect(find.byType(BackdropFilter), findsOneWidget);
      expect(find.text('Blurred'), findsOneWidget);
    });

    testWidgets('omits BackdropFilter in power-save mode', (
      WidgetTester tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const Scaffold(
            body: GlassSurface(
              isPowerSaveMode: true,
              child: Text('Power Save'),
            ),
          ),
        ),
      );

      expect(find.byType(BackdropFilter), findsNothing);
      expect(find.text('Power Save'), findsOneWidget);
    });

    testWidgets('omits BackdropFilter when disableAnimations is true', (
      WidgetTester tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const MediaQuery(
            data: MediaQueryData(disableAnimations: true),
            child: Scaffold(
              body: GlassSurface(
                child: Text('Reduced Motion'),
              ),
            ),
          ),
        ),
      );

      expect(find.byType(BackdropFilter), findsNothing);
      expect(find.text('Reduced Motion'), findsOneWidget);
    });
  });

  group('AmbientBackground', () {
    testWidgets('renders obsidian base and child in normal and power-save modes',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const Scaffold(
            body: AmbientBackground(
              accentColor: Color(0xFF4A90E2),
              child: Center(child: Text('Ambient Normal')),
            ),
          ),
        ),
      );

      expect(find.text('Ambient Normal'), findsOneWidget);
      final ColoredBox baseBox = tester.widget<ColoredBox>(
        find.descendant(
          of: find.byType(AmbientBackground),
          matching: find.byType(ColoredBox),
        ).first,
      );
      expect(baseBox.color, FlumusicColors.obsidian);

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const Scaffold(
            body: AmbientBackground(
              isPowerSaveMode: true,
              child: Center(child: Text('Ambient Power Save')),
            ),
          ),
        ),
      );

      expect(find.text('Ambient Power Save'), findsOneWidget);
      expect(find.byType(AnimatedContainer), findsNothing);
    });
  });

  group('State views', () {
    testWidgets('FlumusicSkeletonList renders items in normal and power-save modes',
        (WidgetTester tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const Scaffold(
            body: FlumusicSkeletonList(itemCount: 4),
          ),
        ),
      );

      await tester.pump(const Duration(milliseconds: 200));
      expect(find.byType(FlumusicSkeletonList), findsOneWidget);

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: const Scaffold(
            body: FlumusicSkeletonList(
              itemCount: 3,
              isPowerSaveMode: true,
            ),
          ),
        ),
      );

      await tester.pump();
      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets(
        'FlumusicEmptyState and FlumusicEmptyState.favorites render copy and trigger action',
        (WidgetTester tester) async {
      bool tapped = false;

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: Scaffold(
            body: FlumusicEmptyState.favorites(
              actionLabel: 'Browse Library',
              onAction: () => tapped = true,
            ),
          ),
        ),
      );

      expect(find.byIcon(CupertinoIcons.heart), findsOneWidget);
      expect(find.text('No favorites yet'), findsOneWidget);
      expect(find.textContaining('for quick access'), findsOneWidget);
      expect(find.textContaining('offline listening'), findsNothing);

      await tester.tap(find.text('Browse Library'));
      await tester.pump();
      expect(tapped, isTrue);
    });

    testWidgets('FlumusicErrorCard renders error details and triggers callbacks',
        (WidgetTester tester) async {
      bool retried = false;
      bool skipped = false;

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: Scaffold(
            body: FlumusicErrorCard(
              title: 'Playback failed',
              message: 'Could not decode stream.',
              errorCode: 'ERR_DECODE_42',
              onRetry: () => retried = true,
              onNextTrack: () => skipped = true,
            ),
          ),
        ),
      );

      expect(find.text('Playback failed'), findsOneWidget);
      expect(find.text('Could not decode stream.'), findsOneWidget);
      expect(find.text('ERR_DECODE_42'), findsOneWidget);

      await tester.tap(find.text('Retry'));
      await tester.pump();
      expect(retried, isTrue);

      await tester.tap(find.text('Next Track'));
      await tester.pump();
      expect(skipped, isTrue);
    });
  });
}
