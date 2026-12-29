import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/home_screen.dart';
import 'package:flumusic/screens/library_screen.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack({
  String id = 'track-1',
  String title = 'Midnight Echoes',
  String artist = 'Nocturne Collective',
  String? album = 'After Hours',
  int durationMs = 205000,
}) {
  return Track(
    id: TrackId(provider: ProviderId.localFile, externalId: id),
    title: title,
    artist: artist,
    album: album,
    durationMs: BigInt.from(durationMs),
    artworkUrl: null,
    explicit: false,
  );
}

Playlist _samplePlaylist({
  String id = 'pl-1',
  String name = 'Late Night Focus',
  int trackCount = 12,
}) {
  return Playlist(
    id: id,
    name: name,
    trackIds: List<TrackId>.generate(
      trackCount,
      (int index) => TrackId(
        provider: ProviderId.localFile,
        externalId: '$id-t-$index',
      ),
    ),
    createdAtEpochMs: BigInt.from(1700000000000),
    updatedAtEpochMs: BigInt.from(1700000100000),
  );
}

Widget _wrapWithApp(Widget child, {bool withScaffold = true}) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: withScaffold ? Scaffold(body: child) : child,
  );
}

void main() {
  group('HomeScreen (SCR-01)', () {
    testWidgets('loading state renders FlumusicSkeletonList', (tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const HomeScreen(state: FlumusicViewState.loading),
        ),
      );
      await tester.pump();

      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets(
      'empty state renders FlumusicEmptyState and triggers onOpenSearch',
      (tester) async {
        var openSearchCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            HomeScreen(
              state: FlumusicViewState.empty,
              onOpenSearch: () => openSearchCalls++,
            ),
          ),
        );

        expect(find.byType(FlumusicEmptyState), findsOneWidget);
        expect(find.text('Explore Search'), findsOneWidget);

        await tester.tap(find.text('Explore Search'));
        await tester.pump();

        expect(openSearchCalls, 1);
      },
    );

    testWidgets(
      'error state renders FlumusicErrorCard with error code and triggers onRetry',
      (tester) async {
        var retryCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            HomeScreen(
              state: FlumusicViewState.error,
              errorCode: 'ERR_HOME_503',
              onRetry: () => retryCalls++,
            ),
          ),
        );

        expect(find.byType(FlumusicErrorCard), findsOneWidget);
        expect(find.text('ERR_HOME_503'), findsOneWidget);

        await tester.tap(find.text('Retry'));
        await tester.pump();

        expect(retryCalls, 1);
      },
    );

    testWidgets(
      'active state renders wordmark, Quick Resume, Recently Played, 2-col Playlists grid, and contentPadding.bottom',
      (tester) async {
        const customPadding = EdgeInsets.fromLTRB(20, 16, 20, 148);
        final quickTrack = _sampleTrack(
          id: 'qr-1',
          title: 'Starlight Drift',
          artist: 'Orbital Sound',
        );
        final recentTrack = _sampleTrack(
          id: 'rp-1',
          title: 'Neon Horizon',
          artist: 'Synthwave Lab',
        );
        final playlist1 = _samplePlaylist(id: 'pl-1', name: 'Chill Vibes');
        final playlist2 = _samplePlaylist(id: 'pl-2', name: 'Deep Work');

        await tester.pumpWidget(
          _wrapWithApp(
            HomeScreen(
              state: FlumusicViewState.active,
              contentPadding: customPadding,
              quickResumeTrack: quickTrack,
              recentlyPlayed: <Track>[recentTrack],
              playlists: <Playlist>[playlist1, playlist2],
              playlistArtworkUrls: const <String, List<String>>{},
            ),
          ),
        );

        expect(find.text('Flumusic'), findsOneWidget);
        expect(find.text('Quick Resume'), findsOneWidget);
        expect(find.text('Starlight Drift'), findsOneWidget);
        expect(find.text('Recently Played'), findsOneWidget);
        expect(find.text('Neon Horizon'), findsOneWidget);
        expect(find.text('Playlists'), findsOneWidget);
        expect(find.text('Chill Vibes'), findsOneWidget);
        expect(find.text('Deep Work'), findsOneWidget);

        final grid = tester.widget<GridView>(find.byType(GridView));
        final delegate =
            grid.gridDelegate as SliverGridDelegateWithFixedCrossAxisCount;
        expect(delegate.crossAxisCount, 2);

        final listView = tester.widget<ListView>(find.byType(ListView).first);
        expect((listView.padding! as EdgeInsets).bottom, 148);
      },
    );

    testWidgets(
      'tapping Settings gear button navigates to SettingsScreen',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const HomeScreen(state: FlumusicViewState.active),
          ),
        );

        await tester.tap(find.byIcon(Icons.settings_rounded));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 350));

        expect(find.byType(SettingsScreen), findsOneWidget);
      },
    );
  });

  group('SearchScreen (SCR-02)', () {
    testWidgets('loading state renders FlumusicSkeletonList', (tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const SearchScreen(state: FlumusicViewState.loading),
        ),
      );
      await tester.pump();

      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets(
        'empty state directly shows genres grid without search placeholder or filter chips',
        (tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const SearchScreen(state: FlumusicViewState.empty),
        ),
      );

      expect(find.byType(FlumusicEmptyState), findsNothing);
      expect(find.text('Search Flumusic'), findsNothing);
      expect(find.text('Géneros y estados de ánimo'), findsOneWidget);
      expect(find.text('Todo'), findsNothing);
    });

    testWidgets(
      'error state renders FlumusicErrorCard while preserving query and triggers onRetry',
      (tester) async {
        var retryCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            SearchScreen(
              state: FlumusicViewState.error,
              initialQuery: 'nocturne',
              errorCode: 'ERR_SEARCH_500',
              onRetry: () => retryCalls++,
            ),
          ),
        );

        expect(find.byType(FlumusicErrorCard), findsOneWidget);
        expect(find.text('ERR_SEARCH_500'), findsOneWidget);

        final textField = tester.widget<TextField>(find.byType(TextField));
        expect(textField.controller?.text, 'nocturne');

        await tester.tap(find.text('Retry'));
        await tester.pump();

        expect(retryCalls, 1);
      },
    );

    testWidgets(
      'active state renders Track results with tabular duration and trailing menu callback',
      (tester) async {
        Track? menuTrack;
        final track = _sampleTrack(
          id: 's-1',
          title: 'Ambient Rain',
          artist: 'Lo-Fi Studio',
          durationMs: 205000, // 3:25
        );

        await tester.pumpWidget(
          _wrapWithApp(
            SearchScreen(
              state: FlumusicViewState.active,
              searchResult: SearchResult(
                tracks: <Track>[track],
                artists: const <String>['Lo-Fi Studio'],
                albums: const <String>['Rainy Days'],
              ),
              onTrackMenuTap: (Track selected) => menuTrack = selected,
            ),
          ),
        );

        expect(find.text('Ambient Rain'), findsOneWidget);
        expect(find.text('3:25'), findsOneWidget);

        final durationText = tester.widget<Text>(find.text('3:25'));
        expect(
          durationText.style?.fontFeatures,
          contains(const FontFeature.tabularFigures()),
        );

        await tester.tap(find.byIcon(Icons.more_vert_rounded));
        await tester.pump();

        expect(menuTrack, track);
      },
    );

    testWidgets(
      'active state renders filter chips and updates visible sections on tap',
      (tester) async {
        final filtersTapped = <SearchFilter>[];
        final track = _sampleTrack(title: 'Solar Flare');

        await tester.pumpWidget(
          _wrapWithApp(
            SearchScreen(
              state: FlumusicViewState.active,
              searchResult: SearchResult(
                tracks: <Track>[track],
                artists: const <String>['Cosmic Band'],
                albums: const <String>['Deep Space'],
              ),
              onFilterChanged: filtersTapped.add,
            ),
          ),
        );

        expect(find.text('Todo'), findsOneWidget);
        expect(find.text('Canciones'), findsAtLeastNWidgets(1));
        expect(find.text('Artistas'), findsAtLeastNWidgets(1));
        expect(find.text('Álbumes'), findsAtLeastNWidgets(1));
        expect(find.text('Videos'), findsAtLeastNWidgets(1));

        await tester.tap(find.text('Artistas').first);
        await tester.pump();
        expect(find.text('Cosmic Band'), findsOneWidget);
        expect(find.text('Solar Flare'), findsNothing);
        expect(find.text('Deep Space'), findsNothing);

        await tester.tap(find.text('Álbumes').first);
        await tester.pump();
        expect(find.text('Deep Space'), findsOneWidget);
        expect(find.text('Cosmic Band'), findsNothing);

        await tester.tap(find.text('Canciones').first);
        await tester.pump();
        expect(find.text('Solar Flare'), findsOneWidget);

        expect(
          filtersTapped,
          <SearchFilter>[
            SearchFilter.artists,
            SearchFilter.albums,
            SearchFilter.tracks,
          ],
        );
      },
    );

    testWidgets(
      'clear button is hidden when empty, appears on input, and clears query + triggers callbacks',
      (tester) async {
        final queries = <String>[];
        var clearedCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            SearchScreen(
              state: FlumusicViewState.empty,
              onQueryChanged: queries.add,
              onClearQuery: () => clearedCalls++,
            ),
          ),
        );

        expect(find.byIcon(Icons.close_rounded), findsNothing);

        await tester.enterText(find.byType(TextField), 'midnight');
        await tester.pump();

        expect(find.byIcon(Icons.close_rounded), findsOneWidget);
        expect(queries.last, 'midnight');

        await tester.tap(find.byIcon(Icons.close_rounded));
        await tester.pump();

        final textField = tester.widget<TextField>(find.byType(TextField));
        expect(textField.controller?.text, isEmpty);
        expect(find.byIcon(Icons.close_rounded), findsNothing);
        expect(queries.last, '');
        expect(clearedCalls, 1);
      },
    );
  });

  group('LibraryScreen (SCR-03)', () {
    testWidgets('loading state renders FlumusicSkeletonList', (tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const LibraryScreen(state: FlumusicViewState.loading),
        ),
      );
      await tester.pump();

      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets(
      'empty state on Favorites tab uses FlumusicEmptyState.favorites containing "for quick access"',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const LibraryScreen(
              state: FlumusicViewState.empty,
              initialTab: LibraryTab.favorites,
            ),
          ),
        );

        expect(find.byType(FlumusicEmptyState), findsOneWidget);
        expect(find.textContaining('for quick access'), findsOneWidget);
      },
    );

    testWidgets(
      'error state renders FlumusicErrorCard and triggers onRetry',
      (tester) async {
        var retryCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            LibraryScreen(
              state: FlumusicViewState.error,
              errorCode: 'ERR_LIB_404',
              onRetry: () => retryCalls++,
            ),
          ),
        );

        expect(find.byType(FlumusicErrorCard), findsOneWidget);
        expect(find.text('ERR_LIB_404'), findsOneWidget);

        await tester.tap(find.text('Retry'));
        await tester.pump();

        expect(retryCalls, 1);
      },
    );

    testWidgets(
      'active Playlists tab renders action buttons, 2x2 collage, track count, and tabular duration',
      (tester) async {
        final playlist = _samplePlaylist(
          id: 'pl-1',
          name: 'Morning Run',
          trackCount: 8,
        );

        await tester.pumpWidget(
          _wrapWithApp(
            LibraryScreen(
              state: FlumusicViewState.active,
              initialTab: LibraryTab.playlists,
              playlists: <Playlist>[playlist],
              playlistArtworkUrls: const <String, List<String>>{},
              playlistDurationsMs: <String, BigInt>{
                'pl-1': BigInt.from(2700000), // 45m
              },
            ),
          ),
        );

        expect(find.text('+ New Playlist'), findsOneWidget);
        expect(find.text('Importar por URL'), findsOneWidget);
        expect(find.text('Morning Run'), findsOneWidget);
        expect(find.text('8 tracks · 45m'), findsOneWidget);

        final subtitleText = tester.widget<Text>(find.text('8 tracks · 45m'));
        expect(
          subtitleText.style?.fontFeatures,
          contains(const FontFeature.tabularFigures()),
        );

        // 2x2 collage has 4 artwork cells inside the playlist card's ClipRRect
        final collageClip = find.byType(ClipRRect).last;
        expect(
          find.descendant(
            of: collageClip,
            matching: find.byIcon(Icons.music_note_rounded),
          ),
          findsNWidgets(4),
        );
      },
    );

    testWidgets(
      'switching segmented control tabs to Favorites and History works',
      (tester) async {
        final tabsSelected = <LibraryTab>[];
        final favTrack = _sampleTrack(id: 'fav-1', title: 'Favorite Song');
        final historyTrack = _sampleTrack(id: 'his-1', title: 'Played Earlier');

        await tester.pumpWidget(
          _wrapWithApp(
            LibraryScreen(
              state: FlumusicViewState.active,
              initialTab: LibraryTab.playlists,
              favorites: <Track>[favTrack],
              history: <Track>[historyTrack],
              onTabChanged: tabsSelected.add,
            ),
          ),
        );

        await tester.tap(find.text('Favorites'));
        await tester.pump();
        expect(find.text('Favorite Song'), findsOneWidget);

        await tester.tap(find.text('History'));
        await tester.pump();
        expect(find.text('Played Earlier'), findsOneWidget);

        expect(
          tabsSelected,
          <LibraryTab>[LibraryTab.favorites, LibraryTab.history],
        );
      },
    );
  });

  group('SettingsScreen (SCR-07)', () {
    testWidgets('loading state renders FlumusicSkeletonList', (tester) async {
      await tester.pumpWidget(
        _wrapWithApp(
          const SettingsScreen(state: FlumusicViewState.loading),
          withScaffold: false,
        ),
      );
      await tester.pump();

      expect(find.byType(FlumusicSkeletonList), findsOneWidget);
    });

    testWidgets(
      'empty state renders clean-install defaults with 0 MB used locally and disabled Clear Cache button',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const SettingsScreen(
              state: FlumusicViewState.empty,
              cacheSizeMb: 256,
            ),
            withScaffold: false,
          ),
        );

        await tester.scrollUntilVisible(
          find.text('0 MB used locally'),
          200,
        );
        expect(find.text('0 MB used locally'), findsOneWidget);

        final clearButton = tester.widget<OutlinedButton>(
          find.widgetWithText(OutlinedButton, 'Clear Cache'),
        );
        expect(clearButton.onPressed, isNull);
      },
    );

    testWidgets(
      'error state renders FlumusicErrorCard and triggers onRetry',
      (tester) async {
        var retryCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            SettingsScreen(
              state: FlumusicViewState.error,
              errorCode: 'ERR_SET_500',
              onRetry: () => retryCalls++,
            ),
            withScaffold: false,
          ),
        );

        expect(find.byType(FlumusicErrorCard), findsOneWidget);
        expect(find.text('ERR_SET_500'), findsOneWidget);

        await tester.tap(find.text('Retry'));
        await tester.pump();

        expect(retryCalls, 1);
      },
    );

    testWidgets(
      'active state renders Audio & Streaming segmented selector triggering onQualityChanged',
      (tester) async {
        final selectedQualities = <StreamingQualityOption>[];

        await tester.pumpWidget(
          _wrapWithApp(
            SettingsScreen(
              state: FlumusicViewState.active,
              initialQuality: StreamingQualityOption.high,
              onQualityChanged: selectedQualities.add,
            ),
            withScaffold: false,
          ),
        );

        await tester.scrollUntilVisible(
          find.text('Reproducción y Audio'),
          200,
        );
        await tester.pumpAndSettle();

        expect(find.text('Reproducción y Audio'), findsOneWidget);

        await tester.scrollUntilVisible(
          find.text('Low'),
          200,
        );
        await tester.ensureVisible(find.text('Low'));
        await tester.pumpAndSettle();

        expect(find.text('Low'), findsOneWidget);
        expect(find.text('Balanced'), findsOneWidget);
        expect(find.text('High'), findsOneWidget);

        await tester.tap(find.text('Low'));
        await tester.pump();
        await tester.tap(find.text('Balanced'));
        await tester.pump();

        expect(
          selectedQualities,
          <StreamingQualityOption>[
            StreamingQualityOption.low,
            StreamingQualityOption.balanced,
          ],
        );
      },
    );

    testWidgets(
      'active state renders Sources & Providers, Storage & Cache, and About section',
      (tester) async {
        var clearCacheCalls = 0;

        await tester.pumpWidget(
          _wrapWithApp(
            SettingsScreen(
              state: FlumusicViewState.active,
              cacheSizeMb: 128,
              onClearCache: () => clearCacheCalls++,
            ),
            withScaffold: false,
          ),
        );

        await tester.scrollUntilVisible(
          find.text('YouTube Music'),
          200,
        );
        expect(find.text('YouTube Music'), findsOneWidget);
        expect(find.text('Active'), findsOneWidget);
        expect(find.text('Tidal'), findsOneWidget);
        expect(find.text('Qobuz'), findsOneWidget);
        expect(find.text('Import from Spotify'), findsOneWidget);
        expect(find.text('Coming soon'), findsNWidgets(3));

        await tester.scrollUntilVisible(
          find.widgetWithText(OutlinedButton, 'Clear Cache'),
          200,
        );
        await tester.ensureVisible(
          find.widgetWithText(OutlinedButton, 'Clear Cache'),
        );
        await tester.pump();
        expect(find.text('128 MB used locally'), findsOneWidget);

        await tester.tap(find.widgetWithText(OutlinedButton, 'Clear Cache'));
        await tester.pump();
        expect(clearCacheCalls, 1);

        await tester.scrollUntilVisible(
          find.text('GPL-3.0 Open Source License'),
          200,
        );
        expect(find.text('v0.2.0'), findsOneWidget);
        expect(find.text('1.4.2'), findsNothing);
        expect(find.text('GPL-3.0 Open Source License'), findsOneWidget);
      },
    );

    testWidgets(
      'active state renders Android Background Exempt badge and Review action when not exempt',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const SettingsScreen(
              state: FlumusicViewState.active,
              isBatteryOptimizationExempt: true,
            ),
            withScaffold: false,
          ),
        );

        await tester.scrollUntilVisible(
          find.text('Battery Optimization'),
          200,
        );
        expect(find.text('Exempt'), findsOneWidget);
        expect(find.text('Review'), findsNothing);

        var reviewCalls = 0;
        await tester.pumpWidget(
          _wrapWithApp(
            SettingsScreen(
              state: FlumusicViewState.active,
              isBatteryOptimizationExempt: false,
              onReviewBatteryOptimization: () => reviewCalls++,
            ),
            withScaffold: false,
          ),
        );

        await tester.scrollUntilVisible(
          find.text('Review'),
          200,
        );
        expect(find.text('Exempt'), findsNothing);

        await tester.tap(find.widgetWithText(OutlinedButton, 'Review'));
        await tester.pump();
        expect(reviewCalls, 1);
      },
    );
  });

  group('AppShell default integration', () {
    testWidgets(
      'renders HomeScreen, SearchScreen, and LibraryScreen by default when switching bottom nav tabs',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const AppShell(),
            withScaffold: false,
          ),
        );

        expect(find.byType(HomeScreen), findsOneWidget);
        expect(find.byType(SearchScreen, skipOffstage: false), findsOneWidget);
        expect(find.byType(LibraryScreen, skipOffstage: false), findsOneWidget);

        await tester.tap(find.byTooltip('Search'));
        await tester.pump();
        expect(find.byType(SearchScreen), findsOneWidget);

        await tester.tap(find.text('Library'));
        await tester.pump();
        expect(find.byType(LibraryScreen), findsOneWidget);

        await tester.tap(find.text('Home'));
        await tester.pump();
        expect(find.byType(HomeScreen), findsOneWidget);
      },
    );

    testWidgets(
      'tapping Settings gear inside AppShell default HomeScreen pushes SettingsScreen',
      (tester) async {
        await tester.pumpWidget(
          _wrapWithApp(
            const AppShell(),
            withScaffold: false,
          ),
        );

        await tester.tap(find.byIcon(Icons.settings_rounded));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 350));

        expect(find.byType(SettingsScreen), findsOneWidget);
      },
    );
  });
}
