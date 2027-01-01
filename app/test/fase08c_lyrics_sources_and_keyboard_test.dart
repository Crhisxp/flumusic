import 'package:flumusic/screens/app_shell.dart';
import 'package:flumusic/screens/search_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/lyrics_sources_sheet.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

PlaybackState _samplePlayback() => PlaybackState(
      status: PlaybackStatus.playing,
      currentTrack: Track(
        id: const TrackId(provider: ProviderId.youTube, externalId: 'smile-8c'),
        title: 'Smile (con Carolina Liar)',
        artist: 'Martin Garrix & Carolina Liar',
        album: 'Smile',
        durationMs: BigInt.from(196000),
        explicit: false,
      ),
      positionMs: BigInt.from(25000),
      bufferedMs: BigInt.from(196000),
      durationMs: BigInt.from(196000),
      queueIndex: BigInt.zero,
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      audioFocusDucked: false,
      outputLatencyMs: 0,
      activeCodec: AudioCodec.opus,
      activeQuality: AudioQuality.high,
    );

void main() {
  group('Sub-fase 8C — Keyboard inset stability in AppShell & SearchScreen', () {
    testWidgets(
      'AppShell keeps MiniPlayer, dock pill, and Search button anchored at bottom when keyboard opens while SearchScreen pads list for viewInsets.bottom',
      (WidgetTester tester) async {
        const Size screenSize = Size(390.0, 844.0);
        const double keyboardHeight = 320.0;

        Future<void> pumpShell({required double keyboardBottom}) async {
          await tester.pumpWidget(
            MediaQuery(
              data: MediaQueryData(
                size: screenSize,
                viewInsets: EdgeInsets.only(bottom: keyboardBottom),
              ),
              child: MaterialApp(
                theme: FlumusicTheme.dark(),
                home: AppShell(
                  initialTab: AppTab.search,
                  playbackState: _samplePlayback(),
                  onPlayPause: () {},
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
        }

        // 1. Keyboard closed: record baseline Y positions of MiniPlayer, dock, and Search button.
        await pumpShell(keyboardBottom: 0.0);
        final Finder miniFinder =
            find.byKey(const ValueKey<String>('mini_player_glass_surface'));
        final Finder dockFinder =
            find.byKey(const ValueKey<String>('app_shell_floating_nav_pill'));
        final Finder searchBtnFinder = find.byKey(
          const ValueKey<String>('app_shell_floating_search_button'),
        );

        final double miniYClosed = tester.getTopLeft(miniFinder).dy;
        final double dockYClosed = tester.getTopLeft(dockFinder).dy;
        final double searchBtnYClosed = tester.getTopLeft(searchBtnFinder).dy;

        // 2. Keyboard open (320 dp): Scaffold has resizeToAvoidBottomInset: false,
        //    so floating chrome MUST NOT jump up above the keyboard.
        await pumpShell(keyboardBottom: keyboardHeight);
        expect(tester.getTopLeft(miniFinder).dy, closeTo(miniYClosed, 0.5));
        expect(tester.getTopLeft(dockFinder).dy, closeTo(dockYClosed, 0.5));
        expect(
          tester.getTopLeft(searchBtnFinder).dy,
          closeTo(searchBtnYClosed, 0.5),
        );

        // 3. SearchScreen ListView incorporates viewInsets.bottom into its bottom padding.
        final ListView resultsList = tester.widget<ListView>(
          find.byKey(const ValueKey<String>('search_results_list')),
        );
        final EdgeInsets padding = resultsList.padding! as EdgeInsets;
        expect(padding.bottom, greaterThanOrEqualTo(keyboardHeight));
      },
    );

    testWidgets(
      'SearchScreen standalone respects MediaQuery.viewInsetsOf(context).bottom',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          const MediaQuery(
            data: MediaQueryData(
              size: Size(390.0, 844.0),
              viewInsets: EdgeInsets.only(bottom: 280.0),
            ),
            child: MaterialApp(
              home: Scaffold(
                resizeToAvoidBottomInset: false,
                body: SearchScreen(
                  contentPadding: EdgeInsets.fromLTRB(24.0, 16.0, 24.0, 100.0),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final ListView resultsList = tester.widget<ListView>(
          find.byKey(const ValueKey<String>('search_results_list')),
        );
        final EdgeInsets padding = resultsList.padding! as EdgeInsets;
        expect(padding.bottom, greaterThanOrEqualTo(280.0));
      },
    );
  });

  group('Sub-fase 8C — Fuentes de letras Settings panel', () {
    testWidgets(
      'renders all 8 providers with Word by word / Line Synced badges, toggles individual sources and Preferir palabra por palabra, and supports drag reorder',
      (WidgetTester tester) async {
        AppPreferences? lastPrefs;

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: SettingsScreen(
              onAppPreferencesChanged: (AppPreferences next) async {
                lastPrefs = next;
              },
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Open "Fuentes de letras" sheet from SettingsScreen.
        final Finder row =
            find.byKey(const ValueKey<String>('settings_lyrics_providers_row'));
        await tester.scrollUntilVisible(row, 200.0);
        await tester.ensureVisible(row);
        await tester.pumpAndSettle();
        await tester.tap(row);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const ValueKey<String>('settings_lyrics_sources_sheet')),
          findsOneWidget,
        );
        expect(find.text('Preferir palabra por palabra'), findsOneWidget);

        // Verify all 8 providers and their capability badges exist inside the reorderable list.
        final Finder listFinder =
            find.byKey(const ValueKey<String>('settings_lyrics_sources_list'));
        final Finder listScrollable = find.descendant(
          of: listFinder,
          matching: find.byType(Scrollable),
        );
        for (final LyricsSourceDescriptor desc in kLyricsSourcesCatalog) {
          final Finder rowFinder = find.byKey(
            ValueKey<String>('settings_lyrics_source_row_${desc.id}'),
          );
          await tester.scrollUntilVisible(
            rowFinder,
            120.0,
            scrollable: listScrollable,
          );
          expect(rowFinder, findsOneWidget);
          expect(
            find.descendant(
              of: find.byKey(
                ValueKey<String>('settings_lyrics_source_badge_${desc.id}'),
              ),
              matching: find.text(desc.capabilityLabel),
            ),
            findsOneWidget,
          );
        }

        // Toggle "Preferir palabra por palabra" off -> propagates to onAppPreferencesChanged.
        await tester.tap(
          find.byKey(
            const ValueKey<String>('settings_lyrics_prefer_wbw_switch'),
          ),
        );
        await tester.pumpAndSettle();
        expect(lastPrefs?.preferWordByWord, isFalse);

        // Toggle off YouTube Transcript -> recorded in disabledLyricsProviders.
        final Finder ytSwitch = find.byKey(
          const ValueKey<String>(
            'settings_lyrics_source_switch_youtube_transcript',
          ),
        );
        await tester.scrollUntilVisible(
          ytSwitch,
          120.0,
          scrollable: listScrollable,
        );
        await tester.tap(ytSwitch);
        await tester.pumpAndSettle();
        expect(
          lastPrefs?.disabledLyricsProviders,
          contains('youtube_transcript'),
        );

        // Trigger ReorderableListView.onReorderItem (move index 1 BetterLyrics to index 0).
        final ReorderableListView reorderable =
            tester.widget<ReorderableListView>(listFinder);
        reorderable.onReorderItem!(1, 0);
        await tester.pumpAndSettle();
        expect(lastPrefs?.lyricsProviderOrder.first, 'better_lyrics');
      },
    );

    testWidgets(
      'prevents disabling the last active lyrics source',
      (WidgetTester tester) async {
        List<String> latestDisabled = <String>[];
        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: Scaffold(
              body: LyricsSourcesSheet(
                initialOrder: kDefaultLyricsSourcesOrder,
                initialDisabled: const <String>[
                  'better_lyrics',
                  'lrc_red',
                  'lyrics_plus',
                  'netease',
                  'kugou',
                  'lrclib',
                  'youtube_transcript',
                ],
                initialPreferWordByWord: true,
                onChanged: (_, List<String> disabled, __) {
                  latestDisabled = disabled;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Only 'unison' is enabled; its Switch must be disabled (onChanged == null).
        final Switch unisonSwitch = tester.widget<Switch>(
          find.byKey(const ValueKey<String>('settings_lyrics_source_switch_unison')),
        );
        expect(unisonSwitch.value, isTrue);
        expect(unisonSwitch.onChanged, isNull);
        expect(latestDisabled, isEmpty);
      },
    );
  });
}
