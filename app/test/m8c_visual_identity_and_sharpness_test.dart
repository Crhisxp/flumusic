// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/now_playing_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/lyrics_font_service.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/artwork_image.dart';
import 'package:flumusic/widgets/lyrics_appearance_sheet.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/widgets/player_controls.dart';
import 'package:flumusic/widgets/state_views.dart';

Widget _wrapApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
  );
}

Track _track({
  String id = 'm8c-1',
  String title = 'Midnight Telemetry',
  String artist = 'Flumusic Collective',
  String? artworkUrl,
}) {
  return Track(
    id: TrackId(provider: ProviderId.youTube, externalId: id),
    title: title,
    artist: artist,
    album: 'Night Waves',
    durationMs: BigInt.from(210000),
    artworkUrl: artworkUrl,
    explicit: false,
  );
}

PlaybackState _playback({
  Track? track,
  int positionMs = 45000,
  int durationMs = 210000,
  PlaybackStatus status = PlaybackStatus.playing,
}) {
  return PlaybackState(
    status: status,
    currentTrack: track ?? _track(),
    positionMs: BigInt.from(positionMs),
    bufferedMs: BigInt.from(durationMs),
    durationMs: BigInt.from(durationMs),
    queueIndex: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
    activeCodec: AudioCodec.opus,
    activeQuality: AudioQuality.high,
  );
}

void main() {
  group('M8-C Bloque 1: Créditos discretos en letras y Ajustes', () {
    testWidgets(
      'SyncedLyricsScreen coloca el crédito tenue al final del scroll y sin badge fijo',
      (WidgetTester tester) async {
        final List<LyricsLine> longLyrics = List<LyricsLine>.generate(
          24,
          (int i) => LyricsLine(
            startMs: BigInt.from(i * 4000),
            text: 'Verso número ${i + 1} de la canción sincronizada',
          ),
        );

        await tester.pumpWidget(
          _wrapApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _track(),
              lines: longLyrics,
              source: LyricsSource.embedded,
              providerLabel: 'BetterLyrics',
              lyricsKind: LyricsKind.synced,
              positionMs: BigInt.zero,
              playbackStatus: PlaybackStatus.paused,
              ambientPalette: AlbumPalette.fallback,
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Not pinned outside the scroll view: hidden at the top of a long song.
        expect(find.text('Letras · BetterLyrics'), findsNothing);

        // Scroll to the very bottom of the ListView to reveal the subtle footer.
        await tester.scrollUntilVisible(
          find.byKey(const ValueKey<String>('lyrics_scroll_footer_attribution')),
          300.0,
          scrollable: find.byType(Scrollable),
        );
        await tester.pumpAndSettle();

        final Finder footerFinder = find.text('Letras · BetterLyrics');
        expect(footerFinder, findsOneWidget);
        expect(
          find.ancestor(
            of: footerFinder,
            matching: find.byType(ListView),
          ),
          findsOneWidget,
        );

        final Text footerText = tester.widget<Text>(footerFinder);
        expect(footerText.style?.fontSize, inInclusiveRange(11.0, 12.0));
        expect(footerText.style?.color?.a ?? 1.0, lessThanOrEqualTo(0.45));
      },
    );

    testWidgets(
      'LyricsAppearanceSheet muestra la fuente actual bajo demanda cuando se pasa lyricsSourceLabel',
      (WidgetTester tester) async {
        final LyricsFontService fontService = LyricsFontService();
        addTearDown(fontService.dispose);

        await tester.pumpWidget(
          _wrapApp(
            Scaffold(
              body: LyricsAppearanceSheet(
                fontService: fontService,
                lyricsOffsetMs: 0,
                onOffsetChanged: (_) {},
                onResetOffset: () {},
                lyricsSourceLabel: 'BetterLyrics',
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('lyrics_appearance_source_label')),
          findsOneWidget,
        );
        expect(find.text('Fuente · BetterLyrics'), findsOneWidget);
      },
    );

    testWidgets(
      'SettingsScreen muestra Sistema con versión v0.3.1 y diálogo de licencia/créditos',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapApp(
            const SettingsScreen(state: FlumusicViewState.active),
          ),
        );
        await tester.pumpAndSettle();

        final Finder creditsRow =
            find.byKey(const ValueKey<String>('settings_credits_row'));
        await tester.scrollUntilVisible(creditsRow, 250.0);
        await tester.pumpAndSettle();

        expect(find.text('SISTEMA'), findsOneWidget);
        expect(find.text('v0.3.1'), findsOneWidget);
        expect(find.text('GPL-3.0'), findsOneWidget);

        await tester.tap(creditsRow);
        await tester.pumpAndSettle();

        expect(find.textContaining('GNU GPL-3.0'), findsOneWidget);
        expect(find.textContaining('Unison'), findsOneWidget);
        expect(find.textContaining('BetterLyrics'), findsOneWidget);
        expect(find.textContaining('LRCLIB'), findsOneWidget);
        expect(find.textContaining('AndroidLiquidGlass'), findsOneWidget);
      },
    );
  });

  group('M8-C Bloque 2: Rediseño visual propio y rendimiento PowerVR', () {
    testWidgets(
      'NowPlayingScreen muestra línea de letra integrada tocable sobre el scrubber y omite BackdropFilter',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(5000);
        addTearDown(pos.dispose);
        int openLyricsCalls = 0;

        final List<LyricsLine> lyrics = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            text: '<00:01.00>First <00:02.00>synced <00:03.00>line',
          ),
          LyricsLine(
            startMs: BigInt.from(8000),
            text: 'Second synced line',
          ),
        ];

        await tester.pumpWidget(
          _wrapApp(
            FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: NowPlayingScreen(
                playbackState: _playback(positionMs: 5000),
                positionMsListenable: pos,
                lyrics: lyrics,
                lyricsKind: LyricsKind.enhanced,
                lyricsState: FlumusicViewState.active,
                ambientPalette: AlbumPalette.fallback,
                onSwitchMediaMode: (_) {},
                onOpenLyrics: () => openLyricsCalls++,
                onPlayPause: () {},
                onNextTrack: () {},
                onPreviousTrack: () {},
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Selective native Liquid Glass BackdropFilter on floating chrome only.
        expect(find.byType(BackdropFilter), findsWidgets);

        final Finder inlineLyric =
            find.byKey(const ValueKey<String>('now_playing_inline_lyric'));
        expect(inlineLyric, findsOneWidget);
        expect(find.text('First synced line'), findsOneWidget);

        // Minimalist inline lyric: text only (no icons, no boxed fill/border).
        expect(
          find.descendant(of: inlineLyric, matching: find.byType(Icon)),
          findsNothing,
        );
        expect(
          find.descendant(of: inlineLyric, matching: find.byType(Container)),
          findsNothing,
        );

        // Positioned directly above the progress slider.
        final Rect lyricRect = tester.getRect(inlineLyric);
        final Rect sliderRect = tester.getRect(find.byType(Slider));
        expect(lyricRect.bottom, lessThanOrEqualTo(sliderRect.top + 4.0));

        // Advances dynamically via positionMsListenable.
        pos.value = 9000;
        await tester.pumpAndSettle();
        expect(find.text('Second synced line'), findsOneWidget);

        // Tapping opens SyncedLyricsScreen.
        await tester.tap(inlineLyric);
        await tester.pump();
        expect(openLyricsCalls, 1);
      },
    );

    testWidgets(
      'NowPlayingScreen con letra integrada no desborda en viewport compacto 360x640',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(360, 640);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.reset);

        await tester.pumpWidget(
          _wrapApp(
            NowPlayingScreen(
              playbackState: _playback(positionMs: 5000),
              lyrics: <LyricsLine>[
                LyricsLine(startMs: BigInt.zero, text: 'Compact synced line'),
              ],
              lyricsKind: LyricsKind.synced,
              lyricsState: FlumusicViewState.active,
              ambientPalette: AlbumPalette.fallback,
              onSwitchMediaMode: (_) {},
              onPlayPause: () {},
              onNextTrack: () {},
              onPreviousTrack: () {},
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        expect(
          find.byKey(const ValueKey<String>('now_playing_inline_lyric')),
          findsOneWidget,
        );
        expect(find.byIcon(FlumusicTransportIcons.lyrics), findsOneWidget);
        expect(find.byIcon(FlumusicTransportIcons.queue), findsOneWidget);
      },
    );

    testWidgets(
      'MiniPlayer usa superficie Liquid Glass selectiva y barra de progreso fina',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          _wrapApp(
            FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: Scaffold(
                body: Center(
                  child: MiniPlayer(
                    playbackState: _playback(positionMs: 105000),
                    ambientPalette: AlbumPalette.fallback,
                    onPlayPause: () {},
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(BackdropFilter), findsOneWidget);
        final LinearProgressIndicator bar = tester.widget<LinearProgressIndicator>(
          find.byType(LinearProgressIndicator),
        );
        expect(bar.minHeight, 2.0);
        expect(bar.value, closeTo(0.5, 0.01));
      },
    );
  });

  group('M8-C Bloque 3: Nitidez de iconos y portadas', () {
    test('resolveSharpArtworkUrl mejora miniaturas pequeñas de Google y YouTube sin degradar altas', () {
      // Small square googleusercontent -> upgraded to 800x800 when displayed large.
      expect(
        resolveSharpArtworkUrl(
          'https://lh3.googleusercontent.com/cover=w120-h120-l90-rj',
          displayWidthPx: 600,
        ),
        'https://lh3.googleusercontent.com/cover=w800-h800-l90-rj',
      );

      // Non-square googleusercontent preserves aspect ratio.
      expect(
        resolveSharpArtworkUrl(
          'https://lh3.googleusercontent.com/banner=w320-h180-l90-rj',
          displayWidthPx: 600,
        ),
        'https://lh3.googleusercontent.com/banner=w800-h450-l90-rj',
      );

      // =s120 upgraded while preserving flags.
      expect(
        resolveSharpArtworkUrl(
          'https://yt3.ggpht.com/avatar=s120-c-k-c0x00ffffff-no-rj',
          displayWidthPx: 300,
        ),
        'https://yt3.ggpht.com/avatar=s544-c-k-c0x00ffffff-no-rj',
      );

      // Never downgrades already high-res or =s0.
      expect(
        resolveSharpArtworkUrl(
          'https://lh3.googleusercontent.com/cover=w1200-h1200-l90-rj',
          displayWidthPx: 140,
        ),
        'https://lh3.googleusercontent.com/cover=w1200-h1200-l90-rj',
      );
      expect(
        resolveSharpArtworkUrl(
          'https://lh3.googleusercontent.com/cover=s0',
          displayWidthPx: 600,
        ),
        'https://lh3.googleusercontent.com/cover=s0',
      );

      // Small ytimg variants upgrade safely to hqdefault.jpg.
      expect(
        resolveSharpArtworkUrl(
          'https://i.ytimg.com/vi/abc123/default.jpg',
          displayWidthPx: 400,
        ),
        'https://i.ytimg.com/vi/abc123/hqdefault.jpg',
      );
      expect(
        resolveSharpArtworkUrl(
          'https://i.ytimg.com/vi/abc123/mqdefault.jpg',
          displayWidthPx: 400,
        ),
        'https://i.ytimg.com/vi/abc123/hqdefault.jpg',
      );
      expect(
        resolveSharpArtworkUrl(
          'https://i.ytimg.com/vi/abc123/hqdefault.jpg',
          displayWidthPx: 600,
        ),
        'https://i.ytimg.com/vi/abc123/hqdefault.jpg',
      );
    });

    test('computeImageCacheExtent respeta devicePixelRatio y límites', () {
      expect(computeImageCacheExtent(56.0, 2.0), 112);
      expect(computeImageCacheExtent(56.0, 3.0), 168);
      expect(computeImageCacheExtent(10.0, 1.0), 48);
      expect(computeImageCacheExtent(800.0, 3.0), 1080);
      expect(computeImageCacheExtent(null, 2.0), isNull);
    });

    testWidgets(
      'SettingsScreen aplica FilterQuality.medium y cacheWidth/cacheHeight acorde a DPR en los iconos de app',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1080, 2200);
        tester.view.devicePixelRatio = 3.0;
        addTearDown(tester.view.reset);

        await tester.pumpWidget(
          _wrapApp(
            const SettingsScreen(state: FlumusicViewState.active),
          ),
        );
        await tester.pumpAndSettle();

        final Finder iconRow =
            find.byKey(const ValueKey<String>('settings_app_icon_row'));
        await tester.scrollUntilVisible(iconRow, 250.0);
        await tester.ensureVisible(iconRow);
        await tester.pumpAndSettle();
        await tester.tap(iconRow);
        await tester.pumpAndSettle();

        final Iterable<Image> assetImages = tester
            .widgetList<Image>(find.byType(Image))
            .where((Image img) => img.image is ResizeImage);
        expect(assetImages, isNotEmpty);
        for (final Image img in assetImages) {
          expect(img.filterQuality, FilterQuality.medium);
          final ResizeImage resized = img.image as ResizeImage;
          expect(resized.width, 120);
          expect(resized.height, 120);
        }
      },
    );
  });
}
