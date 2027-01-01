import 'dart:io';

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/home_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

import 'm5c_controller_wiring_test.dart'
    show FakeFlumusicGateway, FakePlatformMediaBridge;

Track _track(String id, String title, {String artist = 'Artist'}) => Track(
      id: TrackId(provider: ProviderId.youTube, externalId: id),
      title: title,
      artist: artist,
      durationMs: BigInt.from(210000),
      explicit: false,
    );

class _Phase8DGateway extends FakeFlumusicGateway {
  final List<String> callLog = <String>[];
  List<MusicGenreCategory> genresToReturn = const <MusicGenreCategory>[
    MusicGenreCategory(title: 'J-Pop', params: 'ggMPOg1uX1jpop'),
    MusicGenreCategory(title: 'Chill', params: 'ggMPOg1uX1chill'),
  ];

  @override
  Future<HomeFeed> fetchHomeFeed({
    String? countryCode,
    bool forceRefresh = false,
  }) async {
    final String code = countryCode ?? 'ZZ';
    callLog.add('fetchHomeFeed:$code:force=$forceRefresh');
    return HomeFeed(
      countryCode: code,
      personalized: false,
      basedOnTracks: <Track>[_track('qp-$code', 'Quick Pick $code')],
      trendingTracks: <Track>[_track('tr-$code', 'Trending $code')],
      recommendedCollections: const <HomePlaylistItem>[],
      userPlaylists: const <HomePlaylistItem>[],
    );
  }

  @override
  Future<List<MusicGenreCategory>> listMusicGenres() async {
    callLog.add('listMusicGenres');
    return genresToReturn;
  }
}

void main() {
  group('Sub-fase 8D — Global Home (ZZ), Region Selector & Real Moods', () {
    test(
      'VisualPreferencesService defaults to Global (ZZ) and normalizes manual regions',
      () async {
        final Directory tempDir = Directory.systemTemp.createTempSync(
          'flumusic_8d_region_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        expect(kDefaultRecommendationCountryCode, 'ZZ');
        expect(kFlumusicRecommendationRegions.first.code, 'ZZ');
        expect(normalizeRecommendationCountryCode(null), 'ZZ');
        expect(normalizeRecommendationCountryCode(''), 'ZZ');
        expect(normalizeRecommendationCountryCode('global'), 'ZZ');
        expect(normalizeRecommendationCountryCode('invalid'), 'ZZ');
        expect(normalizeRecommendationCountryCode('jp'), 'JP');
        expect(normalizeRecommendationCountryCode('kr'), 'KR');

        final VisualPreferencesService service =
            VisualPreferencesService(storageDirectory: tempDir);
        addTearDown(service.dispose);
        await service.initialize();
        expect(service.countryCode, 'ZZ');

        await service.setCountryCode('JP');
        expect(service.countryCode, 'JP');
      },
    );

    test(
      'FlumusicController invalidates SQLite HomeFeed cache before reloading on region change',
      () async {
        final Directory tempDir = Directory.systemTemp.createTempSync(
          'flumusic_8d_ctrl_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final _Phase8DGateway gateway = _Phase8DGateway();
        final VisualPreferencesService visualPrefs =
            VisualPreferencesService(storageDirectory: tempDir);
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: FakePlatformMediaBridge(),
          visualPreferencesService: visualPrefs,
        );
        addTearDown(() {
          controller.dispose();
          visualPrefs.dispose();
        });

        await controller.initialize();
        await Future<void>.delayed(const Duration(milliseconds: 10));
        expect(controller.recommendationCountryCode, 'ZZ');
        expect(controller.homeFeed?.countryCode, 'ZZ');
        expect(
          controller.musicGenres.map((MusicGenreCategory g) => g.title),
          containsAll(<String>['J-Pop', 'Chill']),
        );

        gateway.callLog.clear();
        await controller.setRecommendationCountryCode('JP');

        expect(controller.recommendationCountryCode, 'JP');
        expect(controller.homeFeed?.countryCode, 'JP');
        expect(
          gateway.callLog,
          contains('fetchHomeFeed:JP:force=true'),
        );
      },
    );

    testWidgets(
      'SettingsScreen displays Global by default and lets user select Japan (JP) in Región de contenido',
      (WidgetTester tester) async {
        String? selectedRegion;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: SettingsScreen(
              state: FlumusicViewState.active,
              onCountryCodeChanged: (String code) => selectedRegion = code,
            ),
          ),
        );

        final Finder regionRow = find.byKey(
          const ValueKey<String>('settings_region_section'),
        );
        await tester.scrollUntilVisible(regionRow, 200.0);
        await tester.ensureVisible(regionRow);
        await tester.pumpAndSettle();

        expect(find.text('Región de contenido'), findsOneWidget);
        expect(find.text('Global'), findsOneWidget);

        await tester.tap(regionRow);
        await tester.pumpAndSettle();

        expect(find.text('Global (Predeterminado)'), findsOneWidget);
        expect(find.text('Japón (JP)'), findsOneWidget);
        expect(find.text('Corea del Sur (KR)'), findsOneWidget);

        await tester.tap(
          find.byKey(const ValueKey<String>('settings_region_JP')),
        );
        await tester.pumpAndSettle();

        expect(selectedRegion, 'JP');
      },
    );

    testWidgets(
      'HomeScreen renders real musicGenres chips with params, falls back offline, and renders Charts Globales for ZZ',
      (WidgetTester tester) async {
        String? tappedLabel;
        String? tappedParams;

        final HomeFeed globalFeed = HomeFeed(
          countryCode: 'ZZ',
          personalized: false,
          basedOnTracks: const <Track>[],
          trendingTracks: <Track>[_track('g-1', 'Global Anthem')],
          recommendedCollections: const <HomePlaylistItem>[],
          userPlaylists: const <HomePlaylistItem>[],
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: Scaffold(
              body: HomeScreen(
                state: FlumusicViewState.active,
                homeFeed: globalFeed,
                musicGenres: const <MusicGenreCategory>[
                  MusicGenreCategory(
                    title: 'J-Pop',
                    params: 'ggMPOg1uX1jpop',
                  ),
                  MusicGenreCategory(
                    title: 'K-Pop',
                    params: 'ggMPOg1uX1kpop',
                  ),
                ],
                onGenreTap: (String label, {String? params}) {
                  tappedLabel = label;
                  tappedParams = params;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.text('Charts Globales'), findsOneWidget);
        expect(find.text('J-Pop'), findsOneWidget);
        expect(find.text('K-Pop'), findsOneWidget);

        await tester.tap(find.byKey(const ValueKey<String>('home_mood_chip_J-Pop')));
        await tester.pumpAndSettle();
        expect(tappedLabel, 'J-Pop');
        expect(tappedParams, 'ggMPOg1uX1jpop');

        // Offline fallback when musicGenres is empty -> static kHomeMoodChips
        final HomeFeed jpFeed = HomeFeed(
          countryCode: 'JP',
          personalized: false,
          basedOnTracks: const <Track>[],
          trendingTracks: <Track>[_track('jp-1', 'Shinjidai')],
          recommendedCollections: const <HomePlaylistItem>[],
          userPlaylists: const <HomePlaylistItem>[],
        );
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: Scaffold(
              body: HomeScreen(
                state: FlumusicViewState.active,
                homeFeed: jpFeed,
                musicGenres: const <MusicGenreCategory>[],
                onGenreTap: (String label, {String? params}) {
                  tappedLabel = label;
                  tappedParams = params;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.text('Top en Japón · Tendencias'), findsOneWidget);
        expect(find.text(kHomeMoodChips.first), findsOneWidget);

        await tester.tap(
          find.byKey(ValueKey<String>('home_mood_chip_${kHomeMoodChips.first}')),
        );
        await tester.pumpAndSettle();
        expect(tappedLabel, kHomeMoodChips.first);
        expect(tappedParams, isNull);
      },
    );
  });

  group('Sub-fase 8D — Light theme Liquid Glass v2 polish & contrast', () {
    test(
      'FlumusicGlassPresets.light stays clean/airy over white while keeping specular sheen and contrast',
      () {
        const LiquidGlassThemePreset light = FlumusicGlassPresets.light;

        expect(light.isLightTheme, isTrue);
        expect(light.tintAlphaFor(0.0), closeTo(0.24, 1e-4));
        expect(light.tintAlphaFor(0.45), inInclusiveRange(0.29, 0.32));
        expect(light.tintAlphaFor(1.0), closeTo(0.38, 1e-4));
        expect(light.blurSigmaFor(0.45), inInclusiveRange(6.5, 7.2));
        expect(light.ambientShadowAlpha, lessThanOrEqualTo(0.08));
        expect(light.contactShadowAlpha, lessThanOrEqualTo(0.05));
        expect(light.scrollEdgeFadeMaxAlpha, lessThanOrEqualTo(0.24));
        expect(light.mirrorReflectivity, greaterThanOrEqualTo(0.84));
        expect(light.foregroundPrimaryColor, FlumusicLightColors.onSurface);
        expect(light.contentShadows, equals(FlumusicGlassPresets.lightContentShadows));

        final List<double> uniforms = buildLiquidGlassUniforms(
          preset: light,
          tintLevel: 0.45,
          borderRadius: 30.0,
          devicePixelRatio: 3.0,
          surfaceSize: const Size(320.0, 60.0),
          surfaceOrigin: const Offset(16.0, 740.0),
        );
        expect(uniforms[kLiquidGlassUniformIsLightTheme], 1.0);
        expect(uniforms[kLiquidGlassUniformTintAlpha], inInclusiveRange(0.29, 0.32));
        expect(uniforms[kLiquidGlassUniformMirrorReflectivity], closeTo(0.86, 1e-4));
      },
    );

    testWidgets(
      'Light theme AppShell renders crisp dark foreground ink with luminous shadows on MiniPlayer, dock, and Search button',
      (WidgetTester tester) async {
        final PlaybackState playback = PlaybackState(
          status: PlaybackStatus.playing,
          currentTrack: _track('lt-1', 'Daylight Crystal', artist: 'Prism'),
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

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              themeMode: AppThemeMode.light,
              child: AppShell(
                playbackState: playback,
                onPlayPause: () {},
                homeBuilder: (BuildContext context, EdgeInsets padding) =>
                    const ColoredBox(color: FlumusicLightColors.surface),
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
        expect(searchIcon.color, FlumusicLightColors.onSurface);
        expect(searchIcon.shadows, equals(FlumusicGlassPresets.lightContentShadows));

        final Text miniTitle = tester.widget<Text>(
          find.descendant(
            of: find.byKey(const ValueKey<String>('mini_player_glass_surface')),
            matching: find.text('Daylight Crystal'),
          ),
        );
        expect(miniTitle.style?.color, FlumusicLightColors.onSurface);
        expect(
          miniTitle.style?.shadows,
          equals(FlumusicGlassPresets.lightContentShadows),
        );
      },
    );
  });
}
