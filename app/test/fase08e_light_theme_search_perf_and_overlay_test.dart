import 'dart:async';
import 'dart:io';

import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/ambient_background.dart';
import 'package:flumusic/widgets/artwork_image.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter/services.dart' show SystemUiOverlayStyle;
import 'package:flutter_test/flutter_test.dart';

import 'm5c_controller_wiring_test.dart'
    show FakeFlumusicGateway, FakePlatformMediaBridge;

Track _sampleTrack(String id, String title) => Track(
      id: TrackId(provider: ProviderId.youTube, externalId: id),
      title: title,
      artist: 'Studio Artist',
      durationMs: BigInt.from(210000),
      artworkUrl: 'https://lh3.googleusercontent.com/sample=w120-h120',
      explicit: false,
    );

class _DelayedSearchGateway extends FakeFlumusicGateway {
  final List<String> queries = <String>[];
  final Map<String, Completer<MusicSearchResult>> pending =
      <String, Completer<MusicSearchResult>>{};

  @override
  Future<MusicSearchResult> searchMusic({
    required String query,
    required MusicSearchFilter filter,
  }) {
    queries.add(query);
    final Completer<MusicSearchResult> c = Completer<MusicSearchResult>();
    pending[query] = c;
    return c.future;
  }
}

void main() {
  group('Sub-fase 8E — Coherent Light theme & SystemUiOverlayStyle', () {
    testWidgets(
      'AmbientBackground uses Light scaffold surface instead of obsidian in Light theme',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: const Scaffold(
              body: AmbientBackground(
                child: Center(child: Text('Light Home')),
              ),
            ),
          ),
        );

        final ColoredBox baseBox = tester.widget<ColoredBox>(
          find
              .descendant(
                of: find.byType(AmbientBackground),
                matching: find.byType(ColoredBox),
              )
              .first,
        );
        expect(baseBox.color, FlumusicLightColors.surface);
      },
    );

    testWidgets(
      'SettingsScreen renders visible dark Ajustes header, light surface cards, and dark status bar icons in Light theme',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: const SettingsScreen(
              state: FlumusicViewState.active,
            ),
          ),
        );
        await tester.pumpAndSettle();

        final Text titleText = tester.widget<Text>(find.text('Ajustes'));
        expect(titleText.style?.color, FlumusicLightColors.onSurface);

        final Icon backIcon = tester.widget<Icon>(
          find.byIcon(CupertinoIcons.chevron_back),
        );
        expect(backIcon.color, FlumusicLightColors.onSurface);

        final AnnotatedRegion<SystemUiOverlayStyle> region =
            tester.widget<AnnotatedRegion<SystemUiOverlayStyle>>(
          find.byType(AnnotatedRegion<SystemUiOverlayStyle>).first,
        );
        expect(region.value.statusBarIconBrightness, Brightness.dark);
      },
    );

    testWidgets(
      'AppShell uses dark status bar icons in Light theme while NowPlaying and SyncedLyrics force light icons',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: AppShell(
              homeBuilder: (BuildContext context, EdgeInsets padding) =>
                  const SizedBox.expand(),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final AnnotatedRegion<SystemUiOverlayStyle> shellRegion =
            tester.widget<AnnotatedRegion<SystemUiOverlayStyle>>(
          find
              .descendant(
                of: find.byType(AppShell),
                matching: find.byType(AnnotatedRegion<SystemUiOverlayStyle>),
              )
              .first,
        );
        expect(shellRegion.value.statusBarIconBrightness, Brightness.dark);

        final PlaybackState playback = PlaybackState(
          status: PlaybackStatus.playing,
          currentTrack: _sampleTrack('np-1', 'Artwork Track'),
          positionMs: BigInt.from(10000),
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
            home: NowPlayingScreen(
              state: FlumusicViewState.active,
              playbackState: playback,
            ),
          ),
        );
        await tester.pump();

        final AnnotatedRegion<SystemUiOverlayStyle> nowPlayingRegion =
            tester.widget<AnnotatedRegion<SystemUiOverlayStyle>>(
          find
              .descendant(
                of: find.byType(NowPlayingScreen),
                matching: find.byType(AnnotatedRegion<SystemUiOverlayStyle>),
              )
              .first,
        );
        expect(
          nowPlayingRegion.value.statusBarIconBrightness,
          Brightness.light,
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack('lyr-1', 'Lyrics Track'),
              lines: <LyricsLine>[
                LyricsLine(
                  startMs: BigInt.zero,
                  text: 'Line one',
                  words: const <LyricsWord>[],
                ),
              ],
            ),
          ),
        );
        await tester.pump();

        final AnnotatedRegion<SystemUiOverlayStyle> lyricsRegion =
            tester.widget<AnnotatedRegion<SystemUiOverlayStyle>>(
          find
              .descendant(
                of: find.byType(SyncedLyricsScreen),
                matching: find.byType(AnnotatedRegion<SystemUiOverlayStyle>),
              )
              .first,
        );
        expect(lyricsRegion.value.statusBarIconBrightness, Brightness.light);
      },
    );
  });

  group('Sub-fase 8E — Search rebuild isolation, debounce & thumbnail bounds', () {
    test(
      'FlumusicController notifies only searchListenable during typing/searching and drops stale responses',
      () async {
        final Directory tempDir = Directory.systemTemp.createTempSync(
          'flumusic_8e_search_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final _DelayedSearchGateway gateway = _DelayedSearchGateway();
        final VisualPreferencesService visualPrefs =
            VisualPreferencesService(storageDirectory: tempDir);
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: FakePlatformMediaBridge(),
          visualPreferencesService: visualPrefs,
          searchDebounce: const Duration(milliseconds: 300),
        );
        addTearDown(() {
          controller.dispose();
          visualPrefs.dispose();
        });

        int rootNotifications = 0;
        int searchNotifications = 0;
        controller.addListener(() => rootNotifications++);
        controller.searchListenable.addListener(() => searchNotifications++);

        controller.onSearchQueryChanged('a');
        controller.onSearchQueryChanged('ab');
        controller.onSearchQueryChanged('abc');

        // Debounce holds off HTTP until 300ms elapsed
        await Future<void>.delayed(const Duration(milliseconds: 120));
        expect(gateway.queries, isEmpty);
        expect(rootNotifications, 0);
        expect(searchNotifications, greaterThanOrEqualTo(3));

        await Future<void>.delayed(const Duration(milliseconds: 240));
        expect(gateway.queries, <String>['abc']);

        // User types newer query before 'abc' resolves
        controller.onSearchQueryChanged('abcd');
        await Future<void>.delayed(const Duration(milliseconds: 340));
        expect(gateway.queries, <String>['abc', 'abcd']);

        // Complete newer query first, then stale 'abc' response arrives late -> ignored!
        gateway.pending['abcd']!.complete(
          MusicSearchResult(
            songs: <Track>[_sampleTrack('new-1', 'Fresh Hit')],
            artists: const <ArtistSearchItem>[],
            albums: const <AlbumSearchItem>[],
            videos: const <Track>[],
          ),
        );
        await Future<void>.delayed(Duration.zero);
        expect(controller.musicSearchResult?.songs.first.title, 'Fresh Hit');

        gateway.pending['abc']!.complete(
          MusicSearchResult(
            songs: <Track>[_sampleTrack('old-1', 'Stale Hit')],
            artists: const <ArtistSearchItem>[],
            albums: const <AlbumSearchItem>[],
            videos: const <Track>[],
          ),
        );
        await Future<void>.delayed(Duration.zero);
        expect(controller.musicSearchResult?.songs.first.title, 'Fresh Hit');
        expect(rootNotifications, 0);
      },
    );

    testWidgets(
      'SearchScreen caps thumbnail decode cache extent to 144-180 px range',
      (WidgetTester tester) async {
        final MusicSearchResult result = MusicSearchResult(
          songs: <Track>[_sampleTrack('t-1', 'Studio Song')],
          artists: const <ArtistSearchItem>[
            ArtistSearchItem(
              name: 'Artist One',
              avatarUrl: 'https://lh3.googleusercontent.com/art=w120-h120',
            ),
          ],
          albums: const <AlbumSearchItem>[
            AlbumSearchItem(
              browseId: 'MPREb_1',
              title: 'Album One',
              artist: 'Artist One',
              artworkUrl: 'https://lh3.googleusercontent.com/alb=w120-h120',
              isSingle: false,
            ),
          ],
          videos: <Track>[_sampleTrack('v-1', 'Official Video')],
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.light(),
            home: Scaffold(
              body: SearchScreen(
                state: FlumusicViewState.active,
                initialQuery: 'studio',
                musicSearchResult: result,
              ),
            ),
          ),
        );
        await tester.pump();

        final Iterable<FlumusicNetworkImage> images =
            tester.widgetList<FlumusicNetworkImage>(
          find.byType(FlumusicNetworkImage),
        );
        expect(images, isNotEmpty);
        for (final FlumusicNetworkImage img in images) {
          expect(img.maxCacheExtent, inInclusiveRange(144, 180));
        }
      },
    );

    test(
      'Sub-fase 8F — duplicate onSearchQueryChanged preserves active search results without resetting',
      () async {
        final Directory tempDir = Directory.systemTemp.createTempSync(
          'flumusic_8f_persist_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final _DelayedSearchGateway gateway = _DelayedSearchGateway();
        final VisualPreferencesService visualPrefs =
            VisualPreferencesService(storageDirectory: tempDir);
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: FakePlatformMediaBridge(),
          visualPreferencesService: visualPrefs,
          searchDebounce: const Duration(milliseconds: 50),
        );
        addTearDown(() {
          controller.dispose();
          visualPrefs.dispose();
        });

        controller.onSearchQueryChanged('colgado');
        await Future<void>.delayed(const Duration(milliseconds: 80));
        gateway.pending['colgado']!.complete(
          MusicSearchResult(
            songs: <Track>[_sampleTrack('atv-1', 'Colgando en tus manos')],
            artists: const <ArtistSearchItem>[],
            albums: const <AlbumSearchItem>[],
            videos: const <Track>[],
          ),
        );
        await Future<void>.delayed(Duration.zero);
        expect(controller.searchState, FlumusicViewState.active);
        expect(gateway.queries, <String>['colgado']);

        // Re-emitting exact same query (e.g. IME focus/resume) must NOT reset or re-query.
        controller.onSearchQueryChanged('colgado');
        await Future<void>.delayed(const Duration(milliseconds: 80));
        expect(controller.searchState, FlumusicViewState.active);
        expect(
          controller.musicSearchResult?.songs.first.title,
          'Colgando en tus manos',
        );
        expect(gateway.queries, <String>['colgado']);
      },
    );
  });
}
