import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/home_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/glass_surface.dart';
import 'package:flumusic/widgets/state_views.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

import 'm5c_controller_wiring_test.dart'
    show FakeFlumusicGateway, FakePlatformMediaBridge;

Track _track({
  required String id,
  required String title,
  String artist = 'Artist',
}) =>
    Track(
      id: TrackId(provider: ProviderId.youTube, externalId: id),
      title: title,
      artist: artist,
      durationMs: BigInt.from(200000),
      explicit: false,
    );

class _M9BGateway extends FakeFlumusicGateway {
  HomeFeed nextHomeFeed = HomeFeed(
    countryCode: 'PE',
    personalized: false,
    basedOnSeedTitle: 'Soda Stereo',
    basedOnTracks: <Track>[
      _track(id: 'based-1', title: 'De Música Ligera', artist: 'Soda Stereo'),
    ],
    trendingTracks: <Track>[
      _track(id: 'trend-1', title: 'Hit Peruano', artist: 'Artista PE'),
    ],
    recommendedCollections: const <HomePlaylistItem>[
      HomePlaylistItem(
        browseId: 'MPREb_album_1',
        title: 'Signos',
        subtitle: 'Soda Stereo · 1986',
        isAlbum: true,
      ),
    ],
    userPlaylists: const <HomePlaylistItem>[],
  );

  bool failHomeFeed = false;
  int fetchHomeFeedCalls = 0;
  YouTubeAuthStatus authStatus = const YouTubeAuthStatus(
    signedIn: false,
    hasSapisid: false,
    cookieCount: 0,
  );

  @override
  Future<HomeFeed> fetchHomeFeed({
    String? countryCode,
    bool forceRefresh = false,
  }) async {
    fetchHomeFeedCalls++;
    if (failHomeFeed) {
      throw Exception('network offline');
    }
    return nextHomeFeed;
  }

  @override
  Future<YouTubeAuthStatus> getYouTubeAuthStatus() async => authStatus;

  @override
  Future<YouTubeAuthStatus> setYouTubeAuthCookies({
    required String rawCookies,
  }) async {
    if (!rawCookies.contains('SAPISID') && !rawCookies.contains('3PAPISID')) {
      throw Exception('missing SAPISID');
    }
    authStatus = const YouTubeAuthStatus(
      signedIn: true,
      hasSapisid: true,
      cookieCount: 2,
    );
    nextHomeFeed = HomeFeed(
      countryCode: nextHomeFeed.countryCode,
      personalized: true,
      basedOnSeedTitle: nextHomeFeed.basedOnSeedTitle,
      basedOnTracks: nextHomeFeed.basedOnTracks,
      trendingTracks: nextHomeFeed.trendingTracks,
      recommendedCollections: nextHomeFeed.recommendedCollections,
      userPlaylists: const <HomePlaylistItem>[
        HomePlaylistItem(
          browseId: 'VLPL_mine',
          title: 'Mis Favoritas YTM',
          subtitle: 'Tu playlist',
          isAlbum: false,
        ),
      ],
    );
    return authStatus;
  }

  @override
  Future<YouTubeAuthStatus> clearYouTubeAuthCookies() async {
    authStatus = const YouTubeAuthStatus(
      signedIn: false,
      hasSapisid: false,
      cookieCount: 0,
    );
    nextHomeFeed = HomeFeed(
      countryCode: nextHomeFeed.countryCode,
      personalized: false,
      basedOnSeedTitle: nextHomeFeed.basedOnSeedTitle,
      basedOnTracks: nextHomeFeed.basedOnTracks,
      trendingTracks: nextHomeFeed.trendingTracks,
      recommendedCollections: nextHomeFeed.recommendedCollections,
      userPlaylists: const <HomePlaylistItem>[],
    );
    return authStatus;
  }
}

void main() {
  group('M9-B: SimpMusic split dock, Home recommendations & YTM cookies', () {
    testWidgets(
      'AppShell renderiza dock dividido (Home/Library a la izquierda + Search circular independiente a la derecha)',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: AppShell(
              homeBuilder: (BuildContext context, EdgeInsets padding) =>
                  const Text('HOME_TAB'),
              searchBuilder: (BuildContext context, EdgeInsets padding) =>
                  const Text('SEARCH_TAB'),
              libraryBuilder: (BuildContext context, EdgeInsets padding) =>
                  const Text('LIBRARY_TAB'),
            ),
          ),
        );

        final Finder navPill = find.byKey(
          const ValueKey<String>('app_shell_floating_nav_pill'),
        );
        final Finder searchBtn = find.byKey(
          const ValueKey<String>('app_shell_floating_search_button'),
        );
        expect(navPill, findsOneWidget);
        expect(searchBtn, findsOneWidget);
        expect(find.text('HOME_TAB'), findsOneWidget);

        final Rect pillRect = tester.getRect(navPill);
        final Rect searchRect = tester.getRect(searchBtn);
        expect(searchRect.left, greaterThanOrEqualTo(pillRect.right + 10.0));
        expect(searchRect.width, closeTo(60.0, 2.0));
        expect(searchRect.height, closeTo(60.0, 2.0));

        await tester.tap(searchBtn);
        await tester.pumpAndSettle();
        expect(find.text('SEARCH_TAB'), findsOneWidget);

        await tester.tap(find.text('Library'));
        await tester.pumpAndSettle();
        expect(find.text('LIBRARY_TAB'), findsOneWidget);
      },
    );

    testWidgets(
      'HomeScreen muestra Basado en lo que escuchas, Top en Perú, Álbumes/Playlists y playlists del usuario sin cajas GlassSurface',
      (WidgetTester tester) async {
        final List<Track> playedTracks = <Track>[];
        HomePlaylistItem? tappedCollection;

        final HomeFeed feed = HomeFeed(
          countryCode: 'PE',
          personalized: true,
          basedOnSeedTitle: 'Soda Stereo',
          basedOnTracks: <Track>[
            _track(id: 'b1', title: 'Persiana Americana', artist: 'Soda Stereo'),
          ],
          trendingTracks: <Track>[
            _track(id: 't1', title: 'Tendencia Lima', artist: 'Artista PE'),
          ],
          recommendedCollections: const <HomePlaylistItem>[
            HomePlaylistItem(
              browseId: 'MPREb_1',
              title: 'Dynamo',
              subtitle: 'Soda Stereo · 1992',
              isAlbum: true,
            ),
          ],
          userPlaylists: const <HomePlaylistItem>[
            HomePlaylistItem(
              browseId: 'VLPL_user',
              title: 'Mix Nocturno',
              subtitle: 'Tu playlist',
              isAlbum: false,
            ),
          ],
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: Scaffold(
              body: HomeScreen(
                state: FlumusicViewState.active,
                recentlyPlayed: <Track>[
                  _track(id: 'r1', title: 'Reciente 1', artist: 'Soda Stereo'),
                ],
                homeFeed: feed,
                onPlayTracks: (List<Track> tracks, int startIndex) =>
                    playedTracks.add(tracks[startIndex]),
                onCollectionTap: (HomePlaylistItem item) =>
                    tappedCollection = item,
              ),
            ),
          ),
        );

        expect(find.byType(GlassSurface), findsNothing);
        expect(find.byType(BackdropFilter), findsNothing);

        expect(find.text('Basado en lo que escuchas'), findsOneWidget);
        expect(find.text('Porque escuchaste Soda Stereo'), findsOneWidget);
        expect(find.text('Persiana Americana'), findsOneWidget);

        await tester.tap(find.text('Persiana Americana'));
        await tester.pump();
        expect(playedTracks.single.id.externalId, 'b1');

        final Finder verticalScroll = find.byType(Scrollable).first;
        final Finder trendingFinder = find.text('Top en Perú · Tendencias');
        await tester.scrollUntilVisible(
          trendingFinder,
          200.0,
          scrollable: verticalScroll,
        );
        expect(trendingFinder, findsOneWidget);
        expect(find.text('Tendencia Lima'), findsOneWidget);

        final Finder collectionFinder = find.text('Dynamo');
        await tester.scrollUntilVisible(
          collectionFinder,
          200.0,
          scrollable: verticalScroll,
        );
        await tester.ensureVisible(collectionFinder);
        await tester.pumpAndSettle();
        await tester.tap(collectionFinder);
        await tester.pump();
        expect(tappedCollection?.browseId, 'MPREb_1');

        final Finder userPlFinder = find.text('Tus playlists de YouTube Music');
        await tester.scrollUntilVisible(
          userPlFinder,
          200.0,
          scrollable: verticalScroll,
        );
        expect(userPlFinder, findsOneWidget);
        expect(find.text('Mix Nocturno'), findsOneWidget);
      },
    );

    test(
      'FlumusicController tolera fallo silencioso de red en Home y permite conectar/desconectar cookies YTM en caliente',
      () async {
        final _M9BGateway gateway = _M9BGateway()..failHomeFeed = true;
        final FakePlatformMediaBridge bridge = FakePlatformMediaBridge();
        final FlumusicController controller = FlumusicController(
          gateway: gateway,
          bridge: bridge,
        );
        addTearDown(() async {
          controller.dispose();
          await gateway.dispose();
          await bridge.dispose();
        });

        await controller.initialize();
        await Future<void>.delayed(Duration.zero);

        // Silent offline failure must NOT leave Home in error state.
        expect(controller.homeState, isNot(FlumusicViewState.error));
        expect(controller.youtubeAuthStatus.signedIn, isFalse);

        // Now go online and save YTM cookies -> refreshes personalized Home feed.
        gateway.failHomeFeed = false;
        final YouTubeAuthStatus signedIn = await controller
            .saveYouTubeAuthCookies('__Secure-3PAPISID=sap_1; SID=sid_1');
        await Future<void>.delayed(Duration.zero);

        expect(signedIn.signedIn, isTrue);
        expect(controller.youtubeAuthStatus.signedIn, isTrue);
        expect(controller.homeFeed?.personalized, isTrue);
        expect(controller.homeFeed?.userPlaylists.length, 1);

        // Sign out clears session & immediately returns to anonymous Home feed.
        final YouTubeAuthStatus signedOut =
            await controller.clearYouTubeAuthCookies();
        await Future<void>.delayed(Duration.zero);

        expect(signedOut.signedIn, isFalse);
        expect(controller.youtubeAuthStatus.signedIn, isFalse);
        expect(controller.homeFeed?.personalized, isFalse);
        expect(controller.homeFeed?.userPlaylists, isEmpty);
      },
    );

    testWidgets(
      'SettingsScreen permite conectar cookies YTM y cerrar sesión sin reiniciar la app',
      (WidgetTester tester) async {
        String? savedRaw;
        int clearCalls = 0;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: SettingsScreen(
              state: FlumusicViewState.active,
              onSaveYouTubeAuthCookies: (String raw) async {
                savedRaw = raw;
                return const YouTubeAuthStatus(
                  signedIn: true,
                  hasSapisid: true,
                  cookieCount: 3,
                );
              },
              onClearYouTubeAuthCookies: () async {
                clearCalls++;
                return const YouTubeAuthStatus(
                  signedIn: false,
                  hasSapisid: false,
                  cookieCount: 0,
                );
              },
            ),
          ),
        );

        final Finder connectBtn = find.byKey(
          const ValueKey<String>('settings_ytm_connect_button'),
        );
        await tester.scrollUntilVisible(connectBtn, 200.0);
        await tester.ensureVisible(connectBtn);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('settings_ytm_auth_section')),
          findsOneWidget,
        );
        expect(find.text('Modo anónimo'), findsOneWidget);

        await tester.tap(connectBtn);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('settings_ytm_cookie_dialog')),
          findsOneWidget,
        );
        await tester.enterText(
          find.byKey(const ValueKey<String>('settings_ytm_cookie_input')),
          '__Secure-3PAPISID=secret_sap; SID=secret_sid',
        );
        await tester.tap(
          find.byKey(const ValueKey<String>('settings_ytm_cookie_save_button')),
        );
        await tester.pumpAndSettle();

        expect(savedRaw, '__Secure-3PAPISID=secret_sap; SID=secret_sid');
        expect(find.text('Sesión conectada'), findsOneWidget);

        final Finder signOutBtn = find.byKey(
          const ValueKey<String>('settings_ytm_sign_out_button'),
        );
        expect(signOutBtn, findsOneWidget);
        await tester.tap(signOutBtn);
        await tester.pumpAndSettle();

        expect(clearCalls, 1);
        expect(find.text('Modo anónimo'), findsOneWidget);
        expect(signOutBtn, findsNothing);
      },
    );
  });
}
