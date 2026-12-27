// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/screens/synced_lyrics_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/state_views.dart';

Track _sampleTrack() {
  return Track(
    id: const TrackId(provider: ProviderId.localFile, externalId: 'lyr-1'),
    title: 'Glass Horizon',
    artist: 'Signal Drift',
    album: 'Spectrum',
    durationMs: BigInt.from(240000),
    explicit: false,
  );
}

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    theme: FlumusicTheme.dark(),
    home: child,
  );
}

void main() {
  group('Enhanced LRC & instrumental gap helpers', () {
    test('resolveEnhancedWords returns null for standard LRCLIB lines', () {
      final LyricsLine line = LyricsLine(
        startMs: BigInt.from(5000),
        endMs: BigInt.from(8000),
        text: 'Plain synchronized lyric line',
      );
      expect(resolveEnhancedWords(line), isNull);
    });

    test('resolveEnhancedWords parses inline <mm:ss.xx> and <mm:ss.xxx> tags',
        () {
      final LyricsLine line = LyricsLine(
        startMs: BigInt.from(10000),
        endMs: BigInt.from(12500),
        text: '<00:10.00>Hello <00:10.65>world <00:11.250>tonight<00:12.100>',
      );
      final List<ParsedLyricWord>? words = resolveEnhancedWords(line);
      expect(words, isNotNull);
      expect(words!.length, 3);
      expect(words[0].text, 'Hello ');
      expect(words[0].startMs, 10000);
      expect(words[0].endMs, 10650);
      expect(words[1].text, 'world ');
      expect(words[1].startMs, 10650);
      expect(words[1].endMs, 11250);
      expect(words[2].text, 'tonight');
      expect(words[2].startMs, 11250);
      expect(words[2].endMs, 12100);
    });

    test('detectInstrumentalGaps detects intro and mid-song gaps > 5000 ms',
        () {
      final List<LyricsLine> lines = <LyricsLine>[
        LyricsLine(
          startMs: BigInt.from(7000),
          endMs: BigInt.from(10000),
          text: 'Opening line after long intro',
        ),
        LyricsLine(
          startMs: BigInt.from(14000),
          endMs: BigInt.from(16000),
          text: 'Gap before this line is only 4s',
        ),
        LyricsLine(
          startMs: BigInt.from(24000),
          endMs: BigInt.from(28000),
          text: 'After 8s instrumental break',
        ),
      ];

      final List<InstrumentalGap> gaps = detectInstrumentalGaps(lines);
      expect(gaps.length, 2);
      expect(gaps[0].beforeLineIndex, 0);
      expect(gaps[0].startMs, 0);
      expect(gaps[0].endMs, 7000);
      expect(gaps[1].beforeLineIndex, 2);
      expect(gaps[1].startMs, 16000);
      expect(gaps[1].endMs, 24000);
    });
  });

  group('SyncedLyricsScreen M5-G behavior', () {
    testWidgets(
      'never uses ImageFiltered blur and wraps list in vertical ShaderMask',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(startMs: BigInt.zero, text: 'Line one'),
          LyricsLine(startMs: BigInt.from(3000), text: 'Line two'),
          LyricsLine(startMs: BigInt.from(6000), text: 'Line three'),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              positionMs: BigInt.from(3500),
              playbackStatus: PlaybackStatus.paused,
              ambientPalette: AlbumPalette.fallback,
            ),
          ),
        );

        expect(find.byType(ImageFiltered), findsNothing);
        expect(find.byType(ShaderMask), findsOneWidget);
        final ShaderMask mask =
            tester.widget<ShaderMask>(find.byType(ShaderMask));
        expect(mask.blendMode, BlendMode.dstIn);
      },
    );

    testWidgets(
      'renders 3-dot instrumental indicator for gaps strictly greater than 5 seconds',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(6500),
            endMs: BigInt.from(9000),
            text: 'First vocal line',
          ),
          LyricsLine(
            startMs: BigInt.from(17000),
            endMs: BigInt.from(20000),
            text: 'Second vocal line',
          ),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              positionMs: BigInt.from(3000),
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        expect(
          find.byKey(const ValueKey<String>('instrumental_dots_0')),
          findsOneWidget,
        );
        expect(
          find.byKey(const ValueKey<String>('instrumental_dots_1')),
          findsOneWidget,
        );
        expect(find.bySemanticsLabel('Instrumental break'), findsNWidgets(2));
      },
    );

    testWidgets(
      'highlights Enhanced LRC <mm:ss.xx> words progressively on the active line',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(1000);
        addTearDown(pos.dispose);

        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            endMs: BigInt.from(4000),
            text: '<00:01.00>Light <00:02.00>breaks <00:03.00>through<00:04.00>',
          ),
          LyricsLine(
            startMs: BigInt.from(5000),
            text: '<00:05.00>Raw <00:05.50>tags <00:06.00>hidden',
          ),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        // Inactive line displays stripped plain text without raw tags.
        expect(find.text('Raw tags hidden'), findsOneWidget);

        // Advance to 2500ms: "Light " completed (white), "through" upcoming (alpha 0.42).
        pos.value = 2500;
        await tester.pump();

        final Text richText = tester.widget<Text>(
          find.byWidgetPredicate(
            (Widget w) => w is Text && w.textSpan != null,
          ),
        );
        final TextSpan root = richText.textSpan! as TextSpan;
        final List<TextSpan> wordSpans = root.children!.cast<TextSpan>();
        expect(wordSpans.length, 3);
        expect(wordSpans[0].style?.color, FlumusicColors.onSurface);
        expect(
          wordSpans[2].style?.color,
          FlumusicColors.onSurface.withValues(alpha: 0.42),
        );
      },
    );

    testWidgets(
      'manual scroll pauses auto-scroll for ~3.5s and shows discrete Sync button',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = List<LyricsLine>.generate(
          24,
          (int i) => LyricsLine(
            startMs: BigInt.from(i * 3000),
            text: 'Lyric verse line number ${i + 1}',
          ),
        );

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              positionMs: BigInt.from(3000),
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        expect(find.text('Volver a la línea actual'), findsNothing);

        // Trigger a manual drag on the lyrics ListView.
        await tester.drag(find.byType(ListView), const Offset(0, -240));
        await tester.pump();
        expect(find.text('Volver a la línea actual'), findsOneWidget);

        // Tapping the resume button dismisses it and resumes auto-scroll immediately.
        await tester.tap(find.text('Volver a la línea actual'));
        await tester.pumpAndSettle();
        expect(find.text('Volver a la línea actual'), findsNothing);

        // Drag again and let the 3.5s timer expire automatically.
        await tester.drag(find.byType(ListView), const Offset(0, -240));
        await tester.pump();
        expect(find.text('Volver a la línea actual'), findsOneWidget);

        await tester.pump(const Duration(milliseconds: 3550));
        await tester.pumpAndSettle();
        expect(find.text('Volver a la línea actual'), findsNothing);
      },
    );

    testWidgets(
      'stops effects and uses static rendering under isPowerSaveMode and disableAnimations',
      (WidgetTester tester) async {
        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(7000),
            text: 'After intro',
          ),
          LyricsLine(
            startMs: BigInt.from(15000),
            text: 'Second line',
          ),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: lines,
              positionMs: BigInt.from(2000),
              playbackStatus: PlaybackStatus.playing,
              isPowerSaveMode: true,
            ),
          ),
        );

        expect(find.byType(ImageFiltered), findsNothing);
        expect(find.byType(AnimatedOpacity), findsNothing);
        expect(find.byType(AnimatedScale), findsNothing);

        await tester.pumpWidget(
          _wrapWithApp(
            MediaQuery(
              data: const MediaQueryData(disableAnimations: true),
              child: SyncedLyricsScreen(
                state: FlumusicViewState.active,
                track: _sampleTrack(),
                lines: lines,
                positionMs: BigInt.from(2000),
                playbackStatus: PlaybackStatus.playing,
              ),
            ),
          ),
        );

        expect(find.byType(ImageFiltered), findsNothing);
        expect(find.byType(AnimatedOpacity), findsNothing);
        expect(find.byType(AnimatedScale), findsNothing);
      },
    );
  });

  group('SyncedLyricsScreen M7-F.1 initial sync & intro activeIndex', () {
    test('computeActiveLyricIndex returns -1 before firstLineStartMs and never clamps to 0',
        () {
      final List<LyricsLine> lines = <LyricsLine>[
        LyricsLine(startMs: BigInt.from(12000), text: 'First verse'),
        LyricsLine(startMs: BigInt.from(18000), text: 'Second verse'),
      ];

      expect(computeActiveLyricIndex(const <LyricsLine>[], 0), -1);
      expect(computeActiveLyricIndex(lines, 0), -1);
      expect(computeActiveLyricIndex(lines, 11999), -1);
      expect(computeActiveLyricIndex(lines, 12000), 0);
      expect(computeActiveLyricIndex(lines, 17999), 0);
      expect(computeActiveLyricIndex(lines, 18000), 1);
    });

    testWidgets(
      'late intro keeps ... active and first verse dimmed in both Synced and Enhanced, then flips cleanly at firstLineStartMs',
      (WidgetTester tester) async {
        // --- Case 1: Synced ---
        final ValueNotifier<int> syncedPos = ValueNotifier<int>(3000);
        addTearDown(syncedPos.dispose);
        final List<LyricsLine> syncedLines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(12000),
            endMs: BigInt.from(16000),
            text: 'First synced verse',
          ),
          LyricsLine(
            startMs: BigInt.from(16000),
            endMs: BigInt.from(20000),
            text: 'Second synced verse',
          ),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: syncedLines,
              lyricsKind: LyricsKind.synced,
              positionMsListenable: syncedPos,
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        // During intro (3000 < 12000): intro dots selected, first verse dimmed (0.52, headlineLg).
        Semantics introSemantics = tester.widget<Semantics>(
          find.descendant(
            of: find.byKey(const ValueKey<String>('instrumental_dots_0')),
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is Semantics && w.properties.label == 'Instrumental break',
            ),
          ),
        );
        expect(introSemantics.properties.selected, isTrue);

        AnimatedOpacity firstVerseOpacity = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('First synced verse'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(firstVerseOpacity.opacity, closeTo(0.52, 0.01));

        // Still before threshold (11999ms): first verse remains inactive.
        syncedPos.value = 11999;
        await tester.pump();
        firstVerseOpacity = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('First synced verse'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(firstVerseOpacity.opacity, closeTo(0.52, 0.01));

        // Exact transition at 12000ms: intro dots deactivate, first verse lights up.
        syncedPos.value = 12000;
        await tester.pump();

        introSemantics = tester.widget<Semantics>(
          find.descendant(
            of: find.byKey(const ValueKey<String>('instrumental_dots_0')),
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is Semantics && w.properties.label == 'Instrumental break',
            ),
          ),
        );
        expect(introSemantics.properties.selected, isFalse);

        firstVerseOpacity = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('First synced verse'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(firstVerseOpacity.opacity, closeTo(1.0, 0.01));

        // --- Case 2: Enhanced (karaoke) ---
        final ValueNotifier<int> enhancedPos = ValueNotifier<int>(4000);
        addTearDown(enhancedPos.dispose);
        final List<LyricsLine> enhancedLines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(12000),
            endMs: BigInt.from(15000),
            text: 'Needless to say',
            words: <LyricsWord>[
              LyricsWord(
                startMs: BigInt.from(12000),
                endMs: BigInt.from(13000),
                text: 'Needless ',
              ),
              LyricsWord(
                startMs: BigInt.from(13000),
                endMs: BigInt.from(14000),
                text: 'to ',
              ),
              LyricsWord(
                startMs: BigInt.from(14000),
                endMs: BigInt.from(15000),
                text: 'say',
              ),
            ],
          ),
          LyricsLine(
            startMs: BigInt.from(16000),
            endMs: BigInt.from(19000),
            text: 'Next line here',
          ),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: _sampleTrack(),
              lines: enhancedLines,
              lyricsKind: LyricsKind.enhanced,
              positionMsListenable: enhancedPos,
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        // During intro (4000 < 12000): intro dots active, karaoke word renderer NOT active on lines[0].
        final Semantics enhancedIntroSemantics = tester.widget<Semantics>(
          find.descendant(
            of: find.byKey(const ValueKey<String>('instrumental_dots_0')),
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is Semantics && w.properties.label == 'Instrumental break',
            ),
          ),
        );
        expect(enhancedIntroSemantics.properties.selected, isTrue);
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
          findsNothing,
        );
        final AnimatedOpacity karaokeFirstOpacity =
            tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('Needless to say'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(karaokeFirstOpacity.opacity, closeTo(0.52, 0.01));

        // Cross exact firstLineStartMs (12000ms): dots deactivate, karaoke activates immediately.
        enhancedPos.value = 12000;
        await tester.pump();

        final Semantics enhancedIntroAfter = tester.widget<Semantics>(
          find.descendant(
            of: find.byKey(const ValueKey<String>('instrumental_dots_0')),
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is Semantics && w.properties.label == 'Instrumental break',
            ),
          ),
        );
        expect(enhancedIntroAfter.properties.selected, isFalse);
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'deferred lyrics arrival while song is already at 15000ms syncs active line, karaoke word, offset, and continues ticking without manual tap',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(15000);
        addTearDown(pos.dispose);

        final Track track = _sampleTrack();

        // Mount while lyrics are still loading (simulating 350ms debounce + network fetch).
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.loading,
              track: track,
              lines: const <LyricsLine>[],
              lyricsKind: LyricsKind.none,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.playing,
              lyricsOffsetMs: 500,
            ),
          ),
        );

        // Lyrics arrive while playback is already at 15000ms (+500ms offset = 15500ms).
        final List<LyricsLine> arrivedLines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(2000),
            endMs: BigInt.from(6000),
            text: 'Line zero',
          ),
          LyricsLine(
            startMs: BigInt.from(8000),
            endMs: BigInt.from(13000),
            text: 'Line one',
          ),
          LyricsLine(
            startMs: BigInt.from(14000),
            endMs: BigInt.from(18000),
            text: 'Alpha Beta Gamma',
            words: <LyricsWord>[
              LyricsWord(
                startMs: BigInt.from(14000),
                endMs: BigInt.from(15000),
                text: 'Alpha ',
              ),
              LyricsWord(
                startMs: BigInt.from(15000),
                endMs: BigInt.from(16000),
                text: 'Beta ',
              ),
              LyricsWord(
                startMs: BigInt.from(16000),
                endMs: BigInt.from(17500),
                text: 'Gamma',
              ),
            ],
          ),
          LyricsLine(
            startMs: BigInt.from(19000),
            endMs: BigInt.from(23000),
            text: 'Line three',
          ),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: track,
              lines: arrivedLines,
              lyricsKind: LyricsKind.enhanced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.playing,
              lyricsOffsetMs: 500,
            ),
          ),
        );

        // Immediately on the same frame: line 2 ("Alpha Beta Gamma") is active via karaoke,
        // "Alpha " is completed (white), "Gamma" is still upcoming (alpha 0.42),
        // without any manual tap!
        expect(
          find.byKey(const ValueKey<String>('lyrics_karaoke_repaint_boundary')),
          findsOneWidget,
        );
        Text richText = tester.widget<Text>(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('lyrics_karaoke_repaint_boundary'),
            ),
            matching: find.byWidgetPredicate(
              (Widget w) => w is Text && w.textSpan != null,
            ),
          ),
        );
        List<TextSpan> spans =
            (richText.textSpan! as TextSpan).children!.cast<TextSpan>();
        expect(spans[0].text, 'Alpha ');
        expect(spans[0].style?.color, FlumusicColors.onSurface);
        expect(spans[2].text, 'Gamma');
        expect(
          spans[2].style?.color,
          FlumusicColors.onSurface.withValues(alpha: 0.42),
        );

        // Continuous ticker progression advances into "Gamma" (> 16000ms) automatically
        // without any manual tap or seek.
        await tester.pump(const Duration(milliseconds: 16));
        await tester.pump(const Duration(milliseconds: 2200));

        richText = tester.widget<Text>(
          find.descendant(
            of: find.byKey(
              const ValueKey<String>('lyrics_karaoke_repaint_boundary'),
            ),
            matching: find.byWidgetPredicate(
              (Widget w) => w is Text && w.textSpan != null,
            ),
          ),
        );
        spans = (richText.textSpan! as TextSpan).children!.cast<TextSpan>();
        expect(spans[2].style?.color, FlumusicColors.onSurface);
      },
    );

    testWidgets(
      'switching track clears residual manual scroll pause and syncs new track immediately',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(6000);
        addTearDown(pos.dispose);

        final Track trackA = _sampleTrack();
        final Track trackB = Track(
          id: const TrackId(
            provider: ProviderId.localFile,
            externalId: 'lyr-2',
          ),
          title: 'Second Track',
          artist: 'Signal Drift',
          durationMs: BigInt.from(200000),
          explicit: false,
        );

        final List<LyricsLine> linesA = List<LyricsLine>.generate(
          20,
          (int i) => LyricsLine(
            startMs: BigInt.from(i * 3000),
            text: 'Track A verse ${i + 1}',
          ),
        );
        final List<LyricsLine> linesB = <LyricsLine>[
          LyricsLine(startMs: BigInt.from(10000), text: 'Track B late intro'),
          LyricsLine(startMs: BigInt.from(15000), text: 'Track B second line'),
        ];

        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: trackA,
              lines: linesA,
              lyricsKind: LyricsKind.synced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        // User scrolls manually on Track A -> Sync button appears.
        await tester.drag(find.byType(ListView), const Offset(0, -240));
        await tester.pump();
        expect(find.text('Volver a la línea actual'), findsOneWidget);

        // Switch to Track B at position 2000ms (during Track B's late intro).
        pos.value = 2000;
        await tester.pumpWidget(
          _wrapWithApp(
            SyncedLyricsScreen(
              state: FlumusicViewState.active,
              track: trackB,
              lines: linesB,
              lyricsKind: LyricsKind.synced,
              positionMsListenable: pos,
              playbackStatus: PlaybackStatus.paused,
            ),
          ),
        );

        // Residual manual-scroll button is cleared and Track B's first verse stays dimmed during intro.
        expect(find.text('Volver a la línea actual'), findsNothing);
        final AnimatedOpacity trackBFirst = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('Track B late intro'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(trackBFirst.opacity, closeTo(0.52, 0.01));
      },
    );
  });
}
