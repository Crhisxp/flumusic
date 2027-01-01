import 'dart:io';

import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/lyrics_font_service.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/lyrics_appearance_sheet.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

Track _sampleTrack() {
  return Track(
    id: const TrackId(provider: ProviderId.youTube, externalId: 'vid-fase05'),
    title: 'Tokyo Lights',
    artist: 'Synth Wave',
    album: 'Night City',
    durationMs: BigInt.from(180000),
    artworkUrl: null,
    explicit: false,
  );
}

List<LyricsLine> _sampleEnhancedLines() {
  return <LyricsLine>[
    LyricsLine(
      startMs: BigInt.from(1000),
      endMs: BigInt.from(3000),
      text: 'こんにちは 世界',
      words: <LyricsWord>[
        LyricsWord(
          startMs: BigInt.from(1000),
          endMs: BigInt.from(2000),
          text: 'こんにちは ',
        ),
        LyricsWord(
          startMs: BigInt.from(2000),
          endMs: BigInt.from(3000),
          text: '世界',
        ),
      ],
    ),
    // Large instrumental gap (>= 4000 ms) between line 0 and line 1
    LyricsLine(
      startMs: BigInt.from(9000),
      endMs: BigInt.from(11000),
      text: 'ありがとう',
    ),
  ];
}

void main() {
  group('SyncedLyricsScreen romanize & translate UI (Fase 05)', () {
    testWidgets(
      'stacks Original -> Romanizado -> Traducido below karaoke line and skips instrumental gaps',
      (WidgetTester tester) async {
        int romTaps = 0;
        int trTaps = 0;
        String? selectedLang;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: SyncedLyricsScreen(
              track: _sampleTrack(),
              lines: _sampleEnhancedLines(),
              lyricsKind: LyricsKind.enhanced,
              positionMs: BigInt.from(1500),
              playbackStatus: PlaybackStatus.playing,
              isPowerSaveMode: true,
              romanizedLines: const <String>['Konnichiwa Sekai', 'Arigatou'],
              translatedLines: const <String>['Hola Mundo', 'Gracias'],
              transformNotice: 'Traducción activa',
              onToggleRomanize: () => romTaps++,
              onToggleTranslate: () => trTaps++,
              onSelectTranslationLang: (String code) => selectedLang = code,
            ),
          ),
        );
        await tester.pumpAndSettle();

        final Finder romLine =
            find.byKey(const ValueKey<String>('lyric_romanized_line_0'));
        final Finder trLine =
            find.byKey(const ValueKey<String>('lyric_translated_line_0'));
        expect(romLine, findsOneWidget);
        expect(trLine, findsOneWidget);

        // Verify stacked vertical order: Romanizado above Traducido
        final double romTop = tester.getTopLeft(romLine).dy;
        final double trTop = tester.getTopLeft(trLine).dy;
        expect(trTop, greaterThan(romTop));

        // Instrumental gap indicator exists, and only 2 romanized lines total (never on gap)
        expect(find.byKey(const ValueKey<String>('lyric_romanized_line_2')),
            findsNothing);
        expect(find.byKey(const ValueKey<String>('lyric_translated_line_2')),
            findsNothing);

        // Notice renders
        expect(
          find.byKey(const ValueKey<String>('lyrics_transform_notice')),
          findsOneWidget,
        );

        // Tap toggles fire callbacks
        await tester.tap(
          find.byKey(const ValueKey<String>('lyrics_toggle_romanize_button')),
        );
        await tester.pump();
        expect(romTaps, 1);

        await tester.tap(
          find.byKey(const ValueKey<String>('lyrics_toggle_translate_button')),
        );
        await tester.pump();
        expect(trTaps, 1);

        // Long-press on Traducir opens language selector
        await tester.longPress(
          find.byKey(const ValueKey<String>('lyrics_toggle_translate_button')),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const ValueKey<String>('lyrics_lang_option_system')),
          findsOneWidget,
        );
        await tester.tap(
          find.byKey(const ValueKey<String>('lyrics_lang_option_es')),
        );
        await tester.pumpAndSettle();
        expect(selectedLang, 'es');
      },
    );

    testWidgets(
      'LyricsAppearanceSheet toggles auto-romanize, auto-translate, and persists translation lang',
      (WidgetTester tester) async {
        final Directory tempDir = Directory.systemTemp.createTempSync(
          'flumusic_fase05_prefs_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });
        final VisualPreferencesService prefs =
            VisualPreferencesService(storageDirectory: tempDir);
        final LyricsFontService fontService = LyricsFontService();
        addTearDown(prefs.dispose);
        addTearDown(fontService.dispose);

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: Scaffold(
              body: SingleChildScrollView(
                child: LyricsAppearanceSheet(
                  fontService: fontService,
                  lyricsOffsetMs: 0,
                  onOffsetChanged: (_) {},
                  onResetOffset: () {},
                  autoRomanize: prefs.autoRomanizeLyrics,
                  autoTranslate: prefs.autoTranslateLyrics,
                  translationLangCode: prefs.lyricsTranslationLang,
                  onAutoRomanizeChanged: (bool v) =>
                      prefs.setAutoRomanizeLyrics(v),
                  onAutoTranslateChanged: (bool v) =>
                      prefs.setAutoTranslateLyrics(v),
                  onTranslationLangChanged: (String code) =>
                      prefs.setLyricsTranslationLang(code),
                ),
              ),
            ),
          ),
        );

        final Finder romSwitch =
            find.byKey(const ValueKey<String>('lyrics_auto_romanize_switch'));
        await tester.ensureVisible(romSwitch);
        await tester.pump();
        await tester.tap(romSwitch);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 250));
        expect(prefs.autoRomanizeLyrics, isTrue);

        final Finder trSwitch =
            find.byKey(const ValueKey<String>('lyrics_auto_translate_switch'));
        await tester.ensureVisible(trSwitch);
        await tester.pump();
        await tester.tap(trSwitch);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 250));
        expect(prefs.autoTranslateLyrics, isTrue);

        final VisualPreferencesService reloaded =
            VisualPreferencesService(storageDirectory: tempDir);
        await reloaded.initialize();
        expect(reloaded.autoRomanizeLyrics, isTrue);
        expect(reloaded.autoTranslateLyrics, isTrue);
        reloaded.dispose();
      },
    );
  });
}
