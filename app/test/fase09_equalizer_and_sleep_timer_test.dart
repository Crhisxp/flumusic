import 'package:flumusic/screens/equalizer_screen.dart';
import 'package:flumusic/screens/settings_screen.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/audio/dsp.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';
import 'package:flumusic/state/flumusic_controller.dart';
import 'package:flumusic/state/flumusic_gateway.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/widgets/track_actions_sheet.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

class _MinimalFakeGateway implements FlumusicGateway {
  int pauseCalls = 0;

  @override
  Future<PlaybackState> pause() async {
    pauseCalls += 1;
    return PlaybackState(
      status: PlaybackStatus.paused,
      positionMs: BigInt.zero,
      bufferedMs: BigInt.zero,
      durationMs: BigInt.zero,
      repeatMode: RepeatMode.off,
      shuffleEnabled: false,
      audioFocusDucked: false,
      outputLatencyMs: 0,
    );
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

EqProfile _flatPreset() => const EqProfile(
      id: 'preset-flat',
      name: 'Flat',
      enabled: false,
      preampDb: 0.0,
      bands: <EqBand>[],
      limiterEnabled: true,
    );

EqProfile _bassPreset() => const EqProfile(
      id: 'preset-bass-boost',
      name: 'Bass Boost',
      enabled: true,
      preampDb: -4.0,
      bands: <EqBand>[
        EqBand(
          enabled: true,
          filterType: EqFilterType.lowShelf,
          freqHz: 90.0,
          gainDb: 4.5,
          q: 0.71,
        ),
      ],
      limiterEnabled: true,
    );

void main() {
  group('EqualizerScreen', () {
    testWidgets('renders coherently in Light and Dark themes',
        (WidgetTester tester) async {
      final ValueNotifier<EqState> notifier = ValueNotifier<EqState>(
        EqState(
          activeProfile: _bassPreset(),
          profiles: <EqProfile>[_flatPreset(), _bassPreset()],
          curveDb: List<double>.filled(80, 0.0),
        ),
      );
      addTearDown(notifier.dispose);

      Widget buildApp(ThemeData theme) => MaterialApp(
            theme: theme,
            home: EqualizerScreen(
              eqListenable: notifier,
              onSetEqEnabled: (bool enabled) async => _bassPreset(),
              onSetEqProfile: (EqProfile profile, {bool debounce = false}) async =>
                  profile,
              onSaveEqProfile: (EqProfile profile) async => profile,
              onDeleteEqProfile: (String id) async => true,
              onImportAutoEqProfile: ({
                required String name,
                required String rawText,
              }) async =>
                  _bassPreset(),
            ),
          );

      await tester.pumpWidget(buildApp(FlumusicTheme.light()));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey<String>('eq_response_graph_card')),
          findsOneWidget);
      expect(find.text('Ecualizador paramétrico'), findsOneWidget);

      await tester.pumpWidget(buildApp(FlumusicTheme.dark()));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey<String>('eq_response_graph_card')),
          findsOneWidget);
      expect(find.byKey(const ValueKey<String>('eq_master_enable_switch')),
          findsOneWidget);
    });

    testWidgets('preset switching, master toggle, band add/delete and AutoEq import work',
        (WidgetTester tester) async {
      final ValueNotifier<EqState> notifier = ValueNotifier<EqState>(
        EqState(
          activeProfile: _flatPreset(),
          profiles: <EqProfile>[_flatPreset(), _bassPreset()],
          curveDb: List<double>.filled(80, 0.0),
        ),
      );
      addTearDown(notifier.dispose);

      bool importShouldFail = true;

      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: EqualizerScreen(
            eqListenable: notifier,
            onSetEqEnabled: (bool enabled) async {
              final EqProfile cur = notifier.value.activeProfile;
              final EqProfile next = EqProfile(
                id: cur.id,
                name: cur.name,
                enabled: enabled,
                preampDb: cur.preampDb,
                bands: cur.bands,
                limiterEnabled: cur.limiterEnabled,
              );
              notifier.value = notifier.value.copyWith(activeProfile: next);
              return next;
            },
            onSetEqProfile: (EqProfile profile, {bool debounce = false}) async {
              notifier.value = notifier.value.copyWith(activeProfile: profile);
              return profile;
            },
            onSaveEqProfile: (EqProfile profile) async {
              notifier.value = notifier.value.copyWith(
                profiles: <EqProfile>[...notifier.value.profiles, profile],
              );
              return profile;
            },
            onDeleteEqProfile: (String id) async {
              notifier.value = notifier.value.copyWith(
                profiles: notifier.value.profiles
                    .where((EqProfile p) => p.id != id)
                    .toList(growable: false),
              );
              return true;
            },
            onImportAutoEqProfile: ({
              required String name,
              required String rawText,
            }) async {
              if (importShouldFail) {
                throw FormatException('invalid line');
              }
              final EqProfile imported = EqProfile(
                id: 'autoeq-sony',
                name: name,
                enabled: true,
                preampDb: -6.2,
                bands: const <EqBand>[
                  EqBand(
                    enabled: true,
                    filterType: EqFilterType.lowShelf,
                    freqHz: 105.0,
                    gainDb: 5.5,
                    q: 0.71,
                  ),
                ],
                limiterEnabled: true,
              );
              notifier.value = notifier.value.copyWith(
                activeProfile: imported,
                profiles: <EqProfile>[...notifier.value.profiles, imported],
              );
              return imported;
            },
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Toggle master switch ON
      await tester.tap(find.byKey(const ValueKey<String>('eq_master_enable_switch')));
      await tester.pumpAndSettle();
      expect(notifier.value.activeProfile.enabled, isTrue);

      // Scroll to preset chips & Easy (10-band) panel
      await tester.drag(find.byType(ListView), const Offset(0, -350));
      await tester.pumpAndSettle();

      // Verify Easy (10-band) mode is default
      expect(find.byKey(const ValueKey<String>('eq_easy_10band_panel')), findsOneWidget);
      expect(find.byKey(const ValueKey<String>('eq_easy_band_slider_0')), findsOneWidget);
      expect(find.byKey(const ValueKey<String>('eq_easy_band_slider_9')), findsOneWidget);

      // Switch preset to Bass Boost
      final Finder bassChip =
          find.byKey(const ValueKey<String>('eq_preset_chip_preset-bass-boost'));
      await tester.tap(bassChip);
      await tester.pumpAndSettle();
      expect(notifier.value.activeProfile.id, 'preset-bass-boost');
      expect(notifier.value.activeProfile.bands.length, 1);

      // Switch to Expert (Parametric) mode to add and delete bands
      await tester.drag(find.byType(ListView), const Offset(0, 250));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Experto (Paramétrico)'));
      await tester.pumpAndSettle();

      await tester.drag(find.byType(ListView), const Offset(0, -350));
      await tester.pumpAndSettle();
      final Finder addBandButton =
          find.byKey(const ValueKey<String>('eq_add_band_button'));
      await tester.tap(addBandButton);
      await tester.pumpAndSettle();
      expect(notifier.value.activeProfile.bands.length, 2);

      await tester.drag(find.byType(ListView), const Offset(0, -350));
      await tester.pumpAndSettle();
      final Finder deleteBand1 =
          find.byKey(const ValueKey<String>('eq_band_delete_1'));
      await tester.tap(deleteBand1);
      await tester.pumpAndSettle();
      expect(notifier.value.activeProfile.bands.length, 1);

      // AutoEq import invalid -> shows error
      await tester.tap(find.byKey(const ValueKey<String>('eq_import_autoeq_button')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const ValueKey<String>('eq_import_name_field')),
        'Sony WH-1000XM4',
      );
      await tester.enterText(
        find.byKey(const ValueKey<String>('eq_import_text_field')),
        'INVALID TEXT',
      );
      await tester.tap(find.byKey(const ValueKey<String>('eq_import_confirm_button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey<String>('eq_import_error_text')), findsOneWidget);

      // AutoEq import valid -> activates profile and closes dialog
      importShouldFail = false;
      await tester.enterText(
        find.byKey(const ValueKey<String>('eq_import_text_field')),
        'Preamp: -6.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.71',
      );
      await tester.tap(find.byKey(const ValueKey<String>('eq_import_confirm_button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey<String>('eq_import_autoeq_dialog')), findsNothing);
      expect(notifier.value.activeProfile.id, 'autoeq-sony');
    });
  });

  group('SettingsScreen & Sleep Timer', () {
    testWidgets('SettingsScreen shows Equalizer and Sleep Timer rows',
        (WidgetTester tester) async {
      bool openedEq = false;
      bool openedTimer = false;
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.light(),
          home: SettingsScreen(
            onOpenEqualizer: () => openedEq = true,
            sleepTimerLabel: '14:59',
            onOpenSleepTimer: () => openedTimer = true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const ValueKey<String>('settings_equalizer_row')));
      await tester.pumpAndSettle();
      expect(openedEq, isTrue);

      await tester.tap(find.byKey(const ValueKey<String>('settings_sleep_timer_row')));
      await tester.pumpAndSettle();
      expect(openedTimer, isTrue);
    });

    testWidgets('Sleep timer sheet supports custom minutes and cancel',
        (WidgetTester tester) async {
      int? chosenMinutes;
      bool cancelled = false;
      await tester.pumpWidget(
        MaterialApp(
          theme: FlumusicTheme.dark(),
          home: Scaffold(
            body: Builder(
              builder: (BuildContext ctx) => TextButton(
                onPressed: () => showSleepTimerBottomSheet(
                  ctx,
                  sleepTimerLabel: '10:00',
                  onSetSleepTimerMinutes: (int m) => chosenMinutes = m,
                  onCancelSleepTimer: () => cancelled = true,
                ),
                child: const Text('Open'),
              ),
            ),
          ),
        ),
      );

      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey<String>('sleep_timer_custom')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const ValueKey<String>('sleep_timer_custom_field')),
        '25',
      );
      await tester.tap(find.byKey(const ValueKey<String>('sleep_timer_custom_confirm')));
      await tester.pumpAndSettle();
      expect(chosenMinutes, 25);

      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey<String>('sleep_timer_cancel')));
      await tester.pumpAndSettle();
      expect(cancelled, isTrue);
    });

    test('FlumusicController sleepTimerListenable activates, tracks end-of-track and cancels',
        () {
      final FlumusicController controller = FlumusicController(
        gateway: _MinimalFakeGateway(),
      );
      addTearDown(controller.dispose);

      expect(controller.sleepTimerListenable.value, isNull);
      controller.setSleepTimerMinutes(15);
      expect(controller.isSleepTimerActive, isTrue);
      expect(controller.sleepTimerListenable.value, '15:00');

      controller.setSleepTimerEndOfTrack();
      expect(controller.isSleepTimerEndOfTrack, isTrue);
      expect(controller.sleepTimerListenable.value, 'Fin de pista');

      controller.cancelSleepTimer();
      expect(controller.isSleepTimerActive, isFalse);
      expect(controller.sleepTimerListenable.value, isNull);
    });
  });
}
