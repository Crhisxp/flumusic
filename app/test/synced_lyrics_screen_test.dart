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

        // Continuous ticker progression advances into "Gamma" (> 17500ms completed)
        // automatically across frames without any manual tap or seek.
        await tester.pump(const Duration(milliseconds: 16));
        for (int i = 0; i < 22; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }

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

  group('LyricPlaybackClock M7-G unit tests', () {
    test('hold() freezes displayedMs with 0 ms drift while not advancing', () {
      final LyricPlaybackClock clock = LyricPlaybackClock();
      clock.onReading(
        positionMs: 4200,
        nowMs: 0.0,
        discontinuity: 0,
        isAdvancing: false,
      );
      expect(clock.isHolding, isTrue);
      expect(clock.displayedMs, 4200);

      for (double t = 16.0; t <= 2000.0; t += 16.0) {
        expect(clock.advanceFrame(t), 4200);
      }

      // A reading without snapDisplay while holding keeps display frozen.
      clock.hold(4900);
      expect(clock.displayedMs, 4200);
      expect(clock.advanceFrame(2500.0), 4200);

      // snapDisplay: true updates displayedMs immediately.
      clock.hold(6000, snapDisplay: true);
      expect(clock.displayedMs, 6000);
      expect(clock.advanceFrame(3000.0), 6000);
    });

    test('bounded slew converges gradually for +120 ms and never moves backward for -120 ms',
        () {
      // --- Positive +120 ms drift ---
      final LyricPlaybackClock aheadClock = LyricPlaybackClock();
      aheadClock.onReading(
        positionMs: 10000,
        nowMs: 0.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      for (double t = 16.0; t <= 96.0; t += 16.0) {
        aheadClock.advanceFrame(t);
      }
      final double beforeAheadReading = aheadClock.displayedMsDouble;
      expect(beforeAheadReading, closeTo(10096.0, 0.01));

      // Inject +120 ms ahead reading with same discontinuity.
      aheadClock.onReading(
        positionMs: 10216,
        nowMs: 96.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      expect(aheadClock.displayedMsDouble, closeTo(beforeAheadReading, 0.01));

      double prev = aheadClock.displayedMsDouble;
      double now = 96.0;
      for (int i = 0; i < 150; i++) {
        now += 16.0;
        aheadClock.advanceFrame(now);
        final double current = aheadClock.displayedMsDouble;
        expect(current, greaterThan(prev));
        if (i == 0) {
          // First frame must slew gently, not snap +120 ms at once.
          expect(current - prev, greaterThan(16.0));
          expect(current - prev, lessThan(22.0));
        }
        prev = current;
      }
      final double aheadTarget = 10216.0 + (now - 96.0);
      expect((aheadClock.displayedMsDouble - aheadTarget).abs(), lessThan(5.0));

      // --- Negative -120 ms drift ---
      final LyricPlaybackClock behindClock = LyricPlaybackClock();
      behindClock.onReading(
        positionMs: 10000,
        nowMs: 0.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      for (double t = 16.0; t <= 96.0; t += 16.0) {
        behindClock.advanceFrame(t);
      }
      final double beforeBehindReading = behindClock.displayedMsDouble;

      // Inject -120 ms lagging reading with same discontinuity.
      behindClock.onReading(
        positionMs: 9976,
        nowMs: 96.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      expect(behindClock.displayedMsDouble, closeTo(beforeBehindReading, 0.01));

      prev = behindClock.displayedMsDouble;
      now = 96.0;
      for (int i = 0; i < 150; i++) {
        now += 16.0;
        behindClock.advanceFrame(now);
        final double current = behindClock.displayedMsDouble;
        // Never moves backward on negative jitter during normal playback.
        expect(current, greaterThan(prev));
        if (i == 0) {
          // Slows down to let target catch up, staying >= 0.50 * dt.
          expect(current - prev, lessThan(16.0));
          expect(current - prev, greaterThanOrEqualTo(8.0));
        }
        prev = current;
      }
      final double behindTarget = 9976.0 + (now - 96.0);
      expect((behindClock.displayedMsDouble - behindTarget).abs(), lessThan(5.0));
    });

    test('discontinuity change re-anchors instantly forward and backward', () {
      final LyricPlaybackClock clock = LyricPlaybackClock();
      clock.onReading(
        positionMs: 5000,
        nowMs: 0.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      expect(clock.advanceFrame(100.0), 5100);

      // Forward discontinuity jump (even small, < 2500 ms).
      clock.onReading(
        positionMs: 5600,
        nowMs: 100.0,
        discontinuity: 2,
        isAdvancing: true,
      );
      expect(clock.displayedMs, 5600);
      expect(clock.advanceFrame(116.0), 5616);

      // Backward discontinuity jump (seek back / track change / offset change).
      clock.onReading(
        positionMs: 1200,
        nowMs: 116.0,
        discontinuity: 3,
        isAdvancing: true,
      );
      expect(clock.displayedMs, 1200);
      expect(clock.advanceFrame(132.0), 1216);
    });

    test('large error >= 2500 ms snaps even without discontinuity change', () {
      final LyricPlaybackClock clock = LyricPlaybackClock();
      clock.onReading(
        positionMs: 1000,
        nowMs: 0.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      expect(clock.advanceFrame(100.0), 1100);

      clock.onReading(
        positionMs: 5000,
        nowMs: 100.0,
        discontinuity: 1,
        isAdvancing: true,
      );
      expect(clock.displayedMs, 5000);
    });
  });

  group('SyncedLyricsScreen M7-G hold, bufferedMs & discontinuity', () {
    testWidgets(
      'holds clock completely during loading, buffering, and playing with bufferedMs=0 & position=0, then advances once bufferedMs > 0',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(0);
        addTearDown(pos.dispose);

        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1500),
            endMs: BigInt.from(4000),
            text: 'First vocal line',
          ),
          LyricsLine(
            startMs: BigInt.from(5000),
            endMs: BigInt.from(8000),
            text: 'Second vocal line',
          ),
        ];

        Future<void> pumpLyrics({
          required PlaybackStatus status,
          required BigInt bufferedMs,
        }) {
          return tester.pumpWidget(
            _wrapWithApp(
              SyncedLyricsScreen(
                state: FlumusicViewState.active,
                track: _sampleTrack(),
                lines: lines,
                lyricsKind: LyricsKind.synced,
                positionMsListenable: pos,
                playbackStatus: status,
                bufferedMs: bufferedMs,
              ),
            ),
          );
        }

        double firstLineOpacity() {
          return tester
              .widget<AnimatedOpacity>(
                find
                    .ancestor(
                      of: find.text('First vocal line'),
                      matching: find.byType(AnimatedOpacity),
                    )
                    .first,
              )
              .opacity;
        }

        // 1. Loading for 2000 ms -> stays strictly in hold (first line dimmed).
        await pumpLyrics(status: PlaybackStatus.loading, bufferedMs: BigInt.zero);
        for (int i = 0; i < 20; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }
        expect(firstLineOpacity(), closeTo(0.52, 0.01));

        // 2. Buffering for 2000 ms -> stays strictly in hold.
        await pumpLyrics(
          status: PlaybackStatus.buffering,
          bufferedMs: BigInt.from(1000),
        );
        for (int i = 0; i < 20; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }
        expect(firstLineOpacity(), closeTo(0.52, 0.01));

        // 3. Playing with bufferedMs == 0 and positionMs == 0 for 2000 ms -> stays in hold.
        await pumpLyrics(status: PlaybackStatus.playing, bufferedMs: BigInt.zero);
        for (int i = 0; i < 20; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }
        expect(firstLineOpacity(), closeTo(0.52, 0.01));

        // 4. Audio becomes ready (bufferedMs > 0) -> clock advances past 1500 ms automatically.
        await pumpLyrics(
          status: PlaybackStatus.playing,
          bufferedMs: BigInt.from(2500),
        );
        await tester.pump(const Duration(milliseconds: 16));
        for (int i = 0; i < 18; i++) {
          await tester.pump(const Duration(milliseconds: 100));
        }
        expect(firstLineOpacity(), closeTo(1.0, 0.01));
      },
    );

    testWidgets(
      'playbackDiscontinuity re-anchors immediately while small jitter without discontinuity slews without snapping backward',
      (WidgetTester tester) async {
        final ValueNotifier<int> pos = ValueNotifier<int>(1000);
        addTearDown(pos.dispose);

        final List<LyricsLine> lines = <LyricsLine>[
          LyricsLine(
            startMs: BigInt.from(1000),
            endMs: BigInt.from(2000),
            text: 'One Two',
            words: <LyricsWord>[
              LyricsWord(
                startMs: BigInt.from(1000),
                endMs: BigInt.from(1500),
                text: 'One ',
              ),
              LyricsWord(
                startMs: BigInt.from(1500),
                endMs: BigInt.from(2000),
                text: 'Two',
              ),
            ],
          ),
          LyricsLine(
            startMs: BigInt.from(2500),
            endMs: BigInt.from(4000),
            text: 'Three Four',
          ),
        ];

        Future<void> pumpLyrics({required int discontinuity}) {
          return tester.pumpWidget(
            _wrapWithApp(
              SyncedLyricsScreen(
                state: FlumusicViewState.active,
                track: _sampleTrack(),
                lines: lines,
                lyricsKind: LyricsKind.enhanced,
                positionMsListenable: pos,
                playbackStatus: PlaybackStatus.playing,
                bufferedMs: BigInt.from(5000),
                playbackDiscontinuity: discontinuity,
              ),
            ),
          );
        }

        Color wordColor(int index) {
          final Text richText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(
                const ValueKey<String>('lyrics_karaoke_repaint_boundary'),
              ),
              matching: find.byWidgetPredicate(
                (Widget w) => w is Text && w.textSpan != null,
              ),
            ),
          );
          final List<TextSpan> spans =
              (richText.textSpan! as TextSpan).children!.cast<TextSpan>();
          return spans[index].style!.color!;
        }

        // Start at 1000 ms, advance to ~1550 ms so "One " is fully completed (white).
        await pumpLyrics(discontinuity: 1);
        await tester.pump(const Duration(milliseconds: 16));
        for (int i = 0; i < 6; i++) {
          await tester.pump(const Duration(milliseconds: 90));
        }
        expect(wordColor(0), FlumusicColors.onSurface);

        // Small backward jitter (-120 ms) WITHOUT discontinuity change -> must NOT snap back to dim.
        pos.value = 1430;
        await tester.pump();
        expect(wordColor(0), FlumusicColors.onSurface);

        // Explicit seek backward with discontinuity increment -> re-anchors immediately to 1000 ms.
        pos.value = 1000;
        await pumpLyrics(discontinuity: 2);
        await tester.pump();
        expect(
          wordColor(1),
          FlumusicColors.onSurface.withValues(alpha: 0.42),
        );

        // Explicit seek forward (< 2500 ms) with discontinuity increment -> re-anchors immediately to line 2.
        pos.value = 2600;
        await pumpLyrics(discontinuity: 3);
        await tester.pump();
        final AnimatedOpacity line2Opacity = tester.widget<AnimatedOpacity>(
          find
              .ancestor(
                of: find.text('Three Four'),
                matching: find.byType(AnimatedOpacity),
              )
              .first,
        );
        expect(line2Opacity.opacity, closeTo(1.0, 0.01));
      },
    );
  });
}
