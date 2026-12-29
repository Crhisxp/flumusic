import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/home_screen.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _track() => Track(
      id: const TrackId(provider: ProviderId.youTube, externalId: 'lg-1'),
      title: 'Liquid Horizon',
      artist: 'Prism Synth',
      album: 'Glassworks',
      durationMs: BigInt.from(210000),
      explicit: false,
    );

Playlist _playlist() => Playlist(
      id: 'pl-1',
      name: 'Night Drive',
      trackIds: <TrackId>[_track().id],
      createdAtEpochMs: BigInt.from(1700000000000),
      updatedAtEpochMs: BigInt.from(1700000000000),
    );

PlaybackState _playback() => PlaybackState(
      status: PlaybackStatus.playing,
      currentTrack: _track(),
      positionMs: BigInt.from(30000),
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

Widget _wrapApp(Widget child, {bool withScaffold = true}) => MaterialApp(
      theme: FlumusicTheme.dark(),
      home: withScaffold ? Scaffold(body: child) : child,
    );

void main() {
  group('3-tier Liquid Glass in GlassSurface (ultra / standard / darkSolid)', () {
    test('FlumusicVisualStyle.fromStorageKey migra liquid_glass a ultra y resuelve los 3 modos', () {
      expect(
        FlumusicVisualStyle.fromStorageKey('liquid_glass'),
        FlumusicVisualStyle.ultra,
      );
      expect(
        FlumusicVisualStyle.fromStorageKey('ultra'),
        FlumusicVisualStyle.ultra,
      );
      expect(
        FlumusicVisualStyle.fromStorageKey('standard'),
        FlumusicVisualStyle.standard,
      );
      expect(
        FlumusicVisualStyle.fromStorageKey('dark_solid'),
        FlumusicVisualStyle.darkSolid,
      );
      expect(
        FlumusicVisualStyle.fromStorageKey(null),
        FlumusicVisualStyle.ultra,
      );
    });

    testWidgets(
      'Ultra aplica BackdropFilter + bisel 45° + sombra recortada en regular y clear, pero NO en none',
      (WidgetTester tester) async {
        // 1. regular
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.ultra,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.regular,
                showOuterShadow: true,
                child: Text('Ultra Regular'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsOneWidget);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_clipped_shadow')),
          findsOneWidget,
        );

        // 2. clear
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.ultra,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.clear,
                showOuterShadow: true,
                child: Text('Ultra Clear'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsOneWidget);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_clipped_shadow')),
          findsOneWidget,
        );

        // 3. none (content layer): zero BackdropFilter and zero optical rim
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.ultra,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.none,
                child: Text('Content Layer'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsNothing,
        );
      },
    );

    test(
      'kLiquidGlassSaturationMatrix preserva luminancia neutra (s ~1.60) y computeGlassUpperSheenAlpha escala Clear <-> Tinted',
      () {
        // Row sums of RGB saturation matrix must equal 1.0 so neutral whites/grays stay neutral.
        final double rowR = kLiquidGlassSaturationMatrix[0] +
            kLiquidGlassSaturationMatrix[1] +
            kLiquidGlassSaturationMatrix[2];
        final double rowG = kLiquidGlassSaturationMatrix[5] +
            kLiquidGlassSaturationMatrix[6] +
            kLiquidGlassSaturationMatrix[7];
        final double rowB = kLiquidGlassSaturationMatrix[10] +
            kLiquidGlassSaturationMatrix[11] +
            kLiquidGlassSaturationMatrix[12];
        expect(rowR, closeTo(1.0, 1e-5));
        expect(rowG, closeTo(1.0, 1e-5));
        expect(rowB, closeTo(1.0, 1e-5));
        // Diagonal - off-diagonal = saturation factor (1.60).
        expect(
          kLiquidGlassSaturationMatrix[0] - kLiquidGlassSaturationMatrix[5],
          closeTo(1.60, 1e-4),
        );

        expect(computeGlassUpperSheenAlpha(0.0), closeTo(0.08, 1e-5));
        expect(computeGlassUpperSheenAlpha(1.0), closeTo(0.048, 1e-5));
        expect(
          computeGlassUpperSheenAlpha(0.0),
          greaterThan(computeGlassUpperSheenAlpha(0.5)),
        );
        expect(
          computeGlassUpperSheenAlpha(0.5),
          greaterThan(computeGlassUpperSheenAlpha(1.0)),
        );
      },
    );

    testWidgets(
      'Estándar aplica BackdropFilter ligero solo en regular y pinta bisel direccional en regular y clear',
      (WidgetTester tester) async {
        // regular -> BackdropFilter yes, directional optical rim yes
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.standard,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.regular,
                child: Text('Standard Regular'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsOneWidget);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsOneWidget,
        );

        // clear -> zero BackdropFilter, directional optical rim yes
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.standard,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.clear,
                child: Text('Standard Clear'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsOneWidget,
        );

        // none -> zero BackdropFilter, zero optical rim
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.standard,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.none,
                child: Text('Standard Content'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsNothing,
        );
      },
    );

    testWidgets(
      'darkSolid, isPowerSaveMode y disableAnimations degradan automáticamente a standard / darkSolid',
      (WidgetTester tester) async {
        // 1. darkSolid -> zero BackdropFilter, zero optical rim
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.darkSolid,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.regular,
                showOuterShadow: true,
                child: Text('Dark Solid'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsNothing,
        );

        // 2. isPowerSaveMode -> always degrades to darkSolid
        await tester.pumpWidget(
          _wrapApp(
            const FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.ultra,
              child: GlassSurface(
                useBlur: false,
                variant: GlassSurfaceVariant.regular,
                isPowerSaveMode: true,
                child: Text('Power Save'),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsNothing,
        );

        // 3. disableAnimations: ultra degrades to standard (clear drops BackdropFilter, keeps lightweight optical rim)
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const MediaQuery(
              data: MediaQueryData(disableAnimations: true),
              child: Scaffold(
                body: FlumusicVisualStyleScope(
                  style: FlumusicVisualStyle.ultra,
                  child: Column(
                    children: <Widget>[
                      GlassSurface(
                        useBlur: false,
                        variant: GlassSurfaceVariant.clear,
                        child: Text('Degraded Clear'),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
        expect(
          find.byKey(const ValueKey<String>('liquid_glass_optical_rim')),
          findsOneWidget,
        );

        // 4. disableAnimations: standard degrades to darkSolid (zero BackdropFilter even on regular)
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const MediaQuery(
              data: MediaQueryData(disableAnimations: true),
              child: Scaffold(
                body: FlumusicVisualStyleScope(
                  style: FlumusicVisualStyle.standard,
                  child: GlassSurface(
                    useBlur: false,
                    variant: GlassSurfaceVariant.regular,
                    child: Text('Degraded Standard'),
                  ),
                ),
              ),
            ),
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);
      },
    );
  });

  group('Anti-efecto caja en Home, scroll edge fade en AppShell y selector 3 modos en Ajustes', () {
    testWidgets(
      'MiniPlayer y dock usan regular, NowPlayingScreen usa clear, HomeScreen elimina cajas de cristal y AppShell incluye scroll edge fade',
      (WidgetTester tester) async {
        // 1. MiniPlayer -> regular + outer shadow
        await tester.pumpWidget(
          _wrapApp(
            MiniPlayer(
              playbackState: _playback(),
              ambientPalette: AlbumPalette.fallback,
              onPlayPause: () {},
            ),
          ),
        );
        final GlassSurface miniGlass = tester.widget<GlassSurface>(
          find.byType(GlassSurface).first,
        );
        expect(miniGlass.resolvedVariant, GlassSurfaceVariant.regular);
        expect(miniGlass.showOuterShadow, isTrue);
        expect(miniGlass.borderRadius, 26.0);
        expect(find.byType(BackdropFilter), findsOneWidget);

        // 2. AppShell -> floating pill bottom dock (radius 28, margin) + scroll edge fade
        await tester.pumpWidget(
          _wrapApp(
            const AppShell(),
            withScaffold: false,
          ),
        );
        expect(
          find.byKey(const ValueKey<String>('app_shell_scroll_edge_fade')),
          findsOneWidget,
        );
        final GlassSurface navPill = tester.widget<GlassSurface>(
          find.byKey(const ValueKey<String>('app_shell_floating_nav_pill')),
        );
        expect(navPill.resolvedVariant, GlassSurfaceVariant.regular);
        expect(navPill.borderRadius, 32.0);
        expect(navPill.showOuterShadow, isTrue);

        final GlassSurface searchBtn = tester.widget<GlassSurface>(
          find.byKey(const ValueKey<String>('app_shell_floating_search_button')),
        );
        expect(searchBtn.resolvedVariant, GlassSurfaceVariant.regular);
        expect(searchBtn.useLiquidBackdrop, isTrue);
        expect(searchBtn.borderRadius, 30.0);
        expect(searchBtn.showOuterShadow, isTrue);
        expect(
          find.byKey(const ValueKey<String>('app_shell_active_nav_glass_drop')),
          findsOneWidget,
        );

        // 3. NowPlayingScreen -> clear pills with useLiquidBackdrop: true (BackdropFilter in Ultra, omitted in Standard)
        //    and Play/Pause + Previous/Next remain clean circle-free glyphs with soft shadows.
        await tester.pumpWidget(
          _wrapApp(
            FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.ultra,
              child: NowPlayingScreen(
                playbackState: _playback(),
                ambientPalette: AlbumPalette.fallback,
                onSwitchMediaMode: (_) {},
                onPlayPause: () {},
              ),
            ),
            withScaffold: false,
          ),
        );
        for (final String keyName in const <String>[
          'now_playing_close_glass_button',
          'now_playing_media_mode_toggle',
          'now_playing_quality_badge',
          'now_playing_more_glass_button',
          'now_playing_lyrics_glass_surface',
          'now_playing_queue_glass_surface',
        ]) {
          final GlassSurface pill = tester.widget<GlassSurface>(
            find.byKey(ValueKey<String>(keyName)),
          );
          expect(pill.resolvedVariant, GlassSurfaceVariant.clear, reason: keyName);
          expect(pill.useLiquidBackdrop, isTrue, reason: keyName);
        }
        expect(
          find.descendant(
            of: find.byKey(const ValueKey<String>('now_playing_play_pause_button')),
            matching: find.byType(GlassSurface),
          ),
          findsNothing,
        );
        final Icon prevIcon = tester.widget<Icon>(
          find.descendant(
            of: find.byTooltip('Previous'),
            matching: find.byType(Icon),
          ),
        );
        final Icon nextIcon = tester.widget<Icon>(
          find.descendant(
            of: find.byTooltip('Next'),
            matching: find.byType(Icon),
          ),
        );
        expect(prevIcon.shadows, isNotEmpty);
        expect(nextIcon.shadows, isNotEmpty);
        expect(find.byType(BackdropFilter), findsWidgets);

        await tester.pumpWidget(
          _wrapApp(
            FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.standard,
              child: NowPlayingScreen(
                playbackState: _playback(),
                ambientPalette: AlbumPalette.fallback,
                onSwitchMediaMode: (_) {},
                onPlayPause: () {},
              ),
            ),
            withScaffold: false,
          ),
        );
        expect(find.byType(BackdropFilter), findsNothing);

        // 4. HomeScreen -> ZERO GlassSurface and ZERO BackdropFilter (anti-efecto caja)
        await tester.pumpWidget(
          _wrapApp(
            HomeScreen(
              state: FlumusicViewState.active,
              quickResumeTrack: _track(),
              recentlyPlayed: <Track>[_track()],
              playlists: <Playlist>[_playlist()],
            ),
          ),
        );
        expect(find.byType(GlassSurface), findsNothing);
        expect(find.byType(BackdropFilter), findsNothing);
      },
    );

    testWidgets(
      'SettingsScreen expone los 3 modos de Estilo visual y las atribuciones de diseño y Liquid Glass',
      (WidgetTester tester) async {
        final List<FlumusicVisualStyle> changes = <FlumusicVisualStyle>[];

        await tester.pumpWidget(
          _wrapApp(
            SettingsScreen(
              state: FlumusicViewState.active,
              initialVisualStyle: FlumusicVisualStyle.ultra,
              onVisualStyleChanged: changes.add,
            ),
            withScaffold: false,
          ),
        );

        final Finder ultraBtn = find.byKey(
          const ValueKey<String>('settings_visual_style_ultra'),
        );
        final Finder standardBtn = find.byKey(
          const ValueKey<String>('settings_visual_style_standard'),
        );
        final Finder darkSolidBtn = find.byKey(
          const ValueKey<String>('settings_visual_style_dark_solid'),
        );
        await tester.scrollUntilVisible(darkSolidBtn, 200.0);
        await tester.ensureVisible(darkSolidBtn);
        await tester.pumpAndSettle();

        expect(find.text('Ultra · Liquid Glass'), findsOneWidget);
        expect(find.text('Estándar · Blur ligero'), findsOneWidget);
        expect(find.text('Sólido oscuro · Bajo consumo'), findsOneWidget);

        await tester.ensureVisible(standardBtn);
        await tester.pumpAndSettle();
        await tester.tap(standardBtn);
        await tester.pumpAndSettle();

        await tester.ensureVisible(darkSolidBtn);
        await tester.pumpAndSettle();
        await tester.tap(darkSolidBtn);
        await tester.pumpAndSettle();

        await tester.ensureVisible(ultraBtn);
        await tester.pumpAndSettle();
        await tester.tap(ultraBtn);
        await tester.pumpAndSettle();

        expect(changes, <FlumusicVisualStyle>[
          FlumusicVisualStyle.standard,
          FlumusicVisualStyle.darkSolid,
          FlumusicVisualStyle.ultra,
        ]);

        for (final String credit in const <String>[
          'dickwu/apple-design-skill (MIT)',
          'Kyant0/AndroidLiquidGlass (Apache-2.0)',
          'Clash-Projects/LastWave-Native (GPL-3.0)',
          'ybouane/liquidglass (MIT)',
        ]) {
          final Finder creditFinder = find.text(credit);
          await tester.scrollUntilVisible(creditFinder, 200.0);
          expect(creditFinder, findsOneWidget);
        }
      },
    );
  });
}
