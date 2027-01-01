import 'dart:async';
import 'dart:math' as math;

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart';
import 'package:flutter/foundation.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/audio/dsp.dart';
import '../state/flumusic_controller.dart';
import '../theme/flumusic_tokens.dart';

/// Parametric equalizer screen with real RBJ frequency response plot,
/// factory/custom presets, AutoEq text import, preamp, limiter, and up to
/// 16 editable biquad bands. Adapts coherently to both Light and Dark themes.
class EqualizerScreen extends StatefulWidget {
  const EqualizerScreen({
    super.key,
    required this.eqListenable,
    this.onLoadEqState,
    required this.onSetEqEnabled,
    required this.onSetEqProfile,
    required this.onSaveEqProfile,
    required this.onDeleteEqProfile,
    required this.onImportAutoEqProfile,
    this.onEvaluateEqCurve,
  });

  final ValueListenable<EqState> eqListenable;
  final Future<void> Function()? onLoadEqState;
  final Future<EqProfile> Function(bool enabled) onSetEqEnabled;
  final Future<EqProfile> Function(EqProfile profile, {bool debounce})
      onSetEqProfile;
  final Future<EqProfile> Function(EqProfile profile) onSaveEqProfile;
  final Future<bool> Function(String profileId) onDeleteEqProfile;
  final Future<EqProfile> Function({
    required String name,
    required String rawText,
  }) onImportAutoEqProfile;
  final List<double> Function(EqProfile profile, List<double> freqsHz)?
      onEvaluateEqCurve;

  @override
  State<EqualizerScreen> createState() => _EqualizerScreenState();
}

enum _EqEditorMode { easy, expert }

class _EqualizerScreenState extends State<EqualizerScreen> {
  static const int _kMaxBands = 16;
  static const double _kMinFreqHz = 20.0;
  static const double _kMaxFreqHz = 20000.0;
  static const double _kMinGainDb = -24.0;
  static const double _kMaxGainDb = 24.0;
  static const double _kMinQ = 0.1;
  static const double _kMaxQ = 20.0;
  static const double _kMinPreampDb = -24.0;
  static const double _kMaxPreampDb = 12.0;

  static const List<double> _kEasyFreqsHz = <double>[
    31.0,
    62.0,
    125.0,
    250.0,
    500.0,
    1000.0,
    2000.0,
    4000.0,
    8000.0,
    16000.0,
  ];
  static const List<String> _kEasyLabels = <String>[
    '31',
    '62',
    '125',
    '250',
    '500',
    '1k',
    '2k',
    '4k',
    '8k',
    '16k',
  ];
  static const double _kEasyQ = 1.41;
  static const double _kEasyMinDb = -12.0;
  static const double _kEasyMaxDb = 12.0;

  _EqEditorMode _editorMode = _EqEditorMode.easy;

  List<double> _easyGainsForProfile(EqProfile profile) {
    if (!profile.enabled || profile.bands.isEmpty) {
      return List<double>.filled(_kEasyFreqsHz.length, 0.0, growable: false);
    }
    final bool isTenBandGraphic = profile.bands.length == _kEasyFreqsHz.length &&
        profile.bands.every((EqBand b) => b.filterType == EqFilterType.peaking);
    if (isTenBandGraphic) {
      return profile.bands
          .map((EqBand b) => b.enabled ? b.gainDb.clamp(_kEasyMinDb, _kEasyMaxDb) : 0.0)
          .toList(growable: false);
    }
    if (widget.onEvaluateEqCurve != null) {
      final List<double> resp = widget.onEvaluateEqCurve!(profile, _kEasyFreqsHz);
      if (resp.length == _kEasyFreqsHz.length) {
        return resp
            .map((double v) => (v - profile.preampDb).clamp(_kEasyMinDb, _kEasyMaxDb))
            .toList(growable: false);
      }
    }
    // Nearest-band approximation when curve evaluation callback is omitted.
    return _kEasyFreqsHz.map((double f) {
      double acc = 0.0;
      for (final EqBand b in profile.bands) {
        if (!b.enabled) continue;
        final double octaves = (math.log(f / b.freqHz) / math.ln2).abs();
        if (b.filterType == EqFilterType.lowShelf && f <= b.freqHz * 1.5) {
          acc += b.gainDb;
        } else if (b.filterType == EqFilterType.highShelf && f >= b.freqHz * 0.65) {
          acc += b.gainDb;
        } else if (b.filterType == EqFilterType.peaking && octaves < 1.25) {
          final double w = math.exp(-octaves * octaves * 2.2);
          acc += b.gainDb * w;
        }
      }
      return acc.clamp(_kEasyMinDb, _kEasyMaxDb);
    }).toList(growable: false);
  }

  void _updateEasyBand(EqProfile current, int index, double gainDb, {bool debounce = false}) {
    final List<double> gains = List<double>.from(_easyGainsForProfile(current));
    gains[index] = gainDb.clamp(_kEasyMinDb, _kEasyMaxDb);
    final List<EqBand> bands = List<EqBand>.generate(
      _kEasyFreqsHz.length,
      (int i) => EqBand(
        enabled: true,
        filterType: EqFilterType.peaking,
        freqHz: _kEasyFreqsHz[i],
        gainDb: gains[i],
        q: _kEasyQ,
      ),
      growable: false,
    );
    _updateProfile(
      _copyProfile(
        current,
        id: 'custom-10band',
        name: 'Personalizado (10 bandas)',
        enabled: true,
        bands: bands,
      ),
      debounce: debounce,
    );
  }

  @override
  void initState() {
    super.initState();
    if (widget.onLoadEqState != null) {
      unawaited(widget.onLoadEqState!());
    }
  }

  static bool _isFactoryPreset(String id) => id.startsWith('preset-');

  static EqProfile _copyProfile(
    EqProfile base, {
    String? id,
    String? name,
    bool? enabled,
    double? preampDb,
    List<EqBand>? bands,
    bool? limiterEnabled,
  }) {
    return EqProfile(
      id: id ?? base.id,
      name: name ?? base.name,
      enabled: enabled ?? base.enabled,
      preampDb: preampDb ?? base.preampDb,
      bands: bands ?? base.bands,
      limiterEnabled: limiterEnabled ?? base.limiterEnabled,
    );
  }

  static EqBand _copyBand(
    EqBand base, {
    bool? enabled,
    EqFilterType? filterType,
    double? freqHz,
    double? gainDb,
    double? q,
  }) {
    return EqBand(
      enabled: enabled ?? base.enabled,
      filterType: filterType ?? base.filterType,
      freqHz: freqHz ?? base.freqHz,
      gainDb: gainDb ?? base.gainDb,
      q: q ?? base.q,
    );
  }

  static String _filterShortLabel(EqFilterType type) => switch (type) {
        EqFilterType.peaking => 'PK',
        EqFilterType.lowShelf => 'LS',
        EqFilterType.highShelf => 'HS',
        EqFilterType.lowPass => 'LP',
        EqFilterType.highPass => 'HP',
      };

  static String _formatFreq(double hz) {
    if (hz >= 1000.0) {
      final double khz = hz / 1000.0;
      return '${khz.toStringAsFixed(khz >= 10 ? 1 : 2)} kHz';
    }
    return '${hz.round()} Hz';
  }

  static String _formatDb(double db) {
    final String sign = db > 0 ? '+' : '';
    return '$sign${db.toStringAsFixed(1)} dB';
  }

  static double _freqToSlider(double freqHz) {
    final double clamped = freqHz.clamp(_kMinFreqHz, _kMaxFreqHz);
    return (math.log(clamped / _kMinFreqHz) /
            math.log(_kMaxFreqHz / _kMinFreqHz))
        .clamp(0.0, 1.0);
  }

  static double _sliderToFreq(double t) {
    final double clamped = t.clamp(0.0, 1.0);
    return _kMinFreqHz * math.pow(_kMaxFreqHz / _kMinFreqHz, clamped);
  }

  void _updateProfile(EqProfile next, {bool debounce = false}) {
    unawaited(widget.onSetEqProfile(next, debounce: debounce));
  }

  Future<void> _showImportAutoEqDialog() async {
    await showDialog<void>(
      context: context,
      builder: (BuildContext dialogContext) => _ImportAutoEqDialog(
        onImport: widget.onImportAutoEqProfile,
      ),
    );
  }

  Future<void> _showSaveProfileDialog(EqProfile current) async {
    final String? chosenName = await showDialog<String>(
      context: context,
      builder: (BuildContext dialogContext) => _SaveEqProfileDialog(
        initialName: _isFactoryPreset(current.id) ? '' : current.name,
      ),
    );
    if (chosenName == null || chosenName.isEmpty) return;
    final String slug = chosenName
        .toLowerCase()
        .replaceAll(RegExp(r'[^a-z0-9]+'), '-')
        .replaceAll(RegExp(r'^-+|-+$'), '');
    final EqProfile toSave = _copyProfile(
      current,
      id: 'custom-${slug.isEmpty ? DateTime.now().millisecondsSinceEpoch : slug}',
      name: chosenName,
    );
    final EqProfile saved = await widget.onSaveEqProfile(toSave);
    await widget.onSetEqProfile(saved);
  }

  @override
  Widget build(BuildContext context) {
    final ThemeData theme = Theme.of(context);
    final ColorScheme scheme = theme.colorScheme;

    return Scaffold(
      backgroundColor: scheme.surface,
      appBar: AppBar(
        backgroundColor: scheme.surface,
        foregroundColor: scheme.onSurface,
        elevation: 0,
        title: const Text('Ecualizador paramétrico'),
        actions: <Widget>[
          IconButton(
            key: const ValueKey<String>('eq_import_autoeq_button'),
            tooltip: 'Importar AutoEq',
            icon: const Icon(CupertinoIcons.tray_arrow_down),
            onPressed: _showImportAutoEqDialog,
          ),
        ],
      ),
      body: ValueListenableBuilder<EqState>(
        valueListenable: widget.eqListenable,
        builder: (BuildContext context, EqState eqState, _) {
          final EqProfile profile = eqState.activeProfile;
          final List<double> freqs = FlumusicController.defaultEqCurveFreqs(
            points: eqState.curveDb.length >= 2
                ? eqState.curveDb.length
                : FlumusicController.kDefaultEqCurvePoints,
          );
          final List<double> curveDb = widget.onEvaluateEqCurve != null
              ? widget.onEvaluateEqCurve!(profile, freqs)
              : eqState.curveDb;

          return ListView(
            padding: const EdgeInsets.fromLTRB(
              FlumusicSpacing.pageMargin,
              FlumusicSpacing.sm,
              FlumusicSpacing.pageMargin,
              FlumusicSpacing.xl + 24.0,
            ),
            children: <Widget>[
              if (eqState.errorMessage != null) ...<Widget>[
                Container(
                  padding: const EdgeInsets.all(FlumusicSpacing.smMd),
                  decoration: BoxDecoration(
                    color: scheme.errorContainer,
                    borderRadius: BorderRadius.circular(FlumusicRadius.md),
                  ),
                  child: Text(
                    eqState.errorMessage!,
                    style: TextStyle(color: scheme.onErrorContainer),
                  ),
                ),
                const SizedBox(height: FlumusicSpacing.smMd),
              ],

              // Frequency Response Curve Card
              Container(
                key: const ValueKey<String>('eq_response_graph_card'),
                height: 200.0,
                padding: const EdgeInsets.fromLTRB(12.0, 14.0, 14.0, 10.0),
                decoration: BoxDecoration(
                  color: scheme.surfaceContainerLow,
                  borderRadius: BorderRadius.circular(FlumusicRadius.lg),
                  border: Border.all(
                    color: scheme.outlineVariant.withValues(alpha: 0.6),
                  ),
                ),
                child: CustomPaint(
                  painter: _EqResponseCurvePainter(
                    freqsHz: freqs,
                    curveDb: curveDb,
                    profile: profile,
                    accentColor: scheme.primary,
                    gridColor: scheme.outlineVariant.withValues(alpha: 0.45),
                    labelColor: scheme.onSurfaceVariant,
                    surfaceColor: scheme.surfaceContainerLow,
                  ),
                  child: const SizedBox.expand(),
                ),
              ),

              const SizedBox(height: FlumusicSpacing.md),

              // Segmented mode selector: Easy (10-band graphic) vs Expert (parametric)
              SegmentedButton<_EqEditorMode>(
                key: const ValueKey<String>('eq_mode_segmented_button'),
                showSelectedIcon: false,
                segments: const <ButtonSegment<_EqEditorMode>>[
                  ButtonSegment<_EqEditorMode>(
                    value: _EqEditorMode.easy,
                    label: Text('Fácil (10 bandas)'),
                  ),
                  ButtonSegment<_EqEditorMode>(
                    value: _EqEditorMode.expert,
                    label: Text('Experto (Paramétrico)'),
                  ),
                ],
                selected: <_EqEditorMode>{_editorMode},
                onSelectionChanged: (Set<_EqEditorMode> next) {
                  if (next.isNotEmpty) {
                    setState(() => _editorMode = next.first);
                  }
                },
              ),

              const SizedBox(height: FlumusicSpacing.md),

              // Master toggles + Preamp
              Material(
                color: scheme.surfaceContainerLow,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(FlumusicRadius.lg),
                  side: BorderSide(
                    color: scheme.outlineVariant.withValues(alpha: 0.5),
                  ),
                ),
                clipBehavior: Clip.antiAlias,
                child: Column(
                  children: <Widget>[
                    SwitchListTile.adaptive(
                      key: const ValueKey<String>('eq_master_enable_switch'),
                      title: Text(
                        'Activar ecualizador',
                        style: TextStyle(
                          color: scheme.onSurface,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      subtitle: Text(
                        profile.enabled
                            ? 'Activo · ${profile.name}'
                            : 'Bypass bit-exacto',
                        style: TextStyle(color: scheme.onSurfaceVariant),
                      ),
                      value: profile.enabled,
                      onChanged: (bool enabled) {
                        unawaited(widget.onSetEqEnabled(enabled));
                      },
                    ),
                    Divider(
                      height: 1.0,
                      color: scheme.outlineVariant.withValues(alpha: 0.4),
                    ),
                    SwitchListTile.adaptive(
                      key: const ValueKey<String>('eq_limiter_switch'),
                      title: Text(
                        'Limitador anti-clipping',
                        style: TextStyle(color: scheme.onSurface),
                      ),
                      subtitle: Text(
                        'Compresión suave desde -0.5 dBFS',
                        style: TextStyle(color: scheme.onSurfaceVariant),
                      ),
                      value: profile.limiterEnabled,
                      onChanged: (bool value) => _updateProfile(
                        _copyProfile(profile, limiterEnabled: value),
                      ),
                    ),
                    Divider(
                      height: 1.0,
                      color: scheme.outlineVariant.withValues(alpha: 0.4),
                    ),
                    Padding(
                      padding: const EdgeInsets.fromLTRB(
                        16.0,
                        12.0,
                        16.0,
                        8.0,
                      ),
                      child: Column(
                        children: <Widget>[
                          Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: <Widget>[
                              Text(
                                'Preamp',
                                style: TextStyle(
                                  color: scheme.onSurface,
                                  fontWeight: FontWeight.w500,
                                ),
                              ),
                              Text(
                                _formatDb(profile.preampDb),
                                key: const ValueKey<String>('eq_preamp_value'),
                                style: TextStyle(
                                  color: scheme.primary,
                                  fontWeight: FontWeight.w600,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ],
                          ),
                          Slider(
                            key: const ValueKey<String>('eq_preamp_slider'),
                            min: _kMinPreampDb,
                            max: _kMaxPreampDb,
                            value: profile.preampDb
                                .clamp(_kMinPreampDb, _kMaxPreampDb),
                            onChanged: (double value) => _updateProfile(
                              _copyProfile(profile, preampDb: value),
                              debounce: true,
                            ),
                            onChangeEnd: (double value) => _updateProfile(
                              _copyProfile(profile, preampDb: value),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),

              const SizedBox(height: FlumusicSpacing.lg),

              // Presets & saved profiles
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: <Widget>[
                  Text(
                    'Presets y perfiles',
                    style: theme.textTheme.titleSmall?.copyWith(
                      color: scheme.onSurface,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      TextButton.icon(
                        key: const ValueKey<String>('eq_save_profile_button'),
                        onPressed: () => _showSaveProfileDialog(profile),
                        icon: const Icon(CupertinoIcons.floppy_disk, size: 16),
                        label: const Text('Guardar'),
                      ),
                      if (!_isFactoryPreset(profile.id))
                        IconButton(
                          key: const ValueKey<String>(
                            'eq_delete_profile_button',
                          ),
                          tooltip: 'Eliminar perfil',
                          icon: Icon(
                            CupertinoIcons.trash,
                            size: 18,
                            color: scheme.error,
                          ),
                          onPressed: () async {
                            final String idToDelete = profile.id;
                            await widget.onDeleteEqProfile(idToDelete);
                          },
                        ),
                    ],
                  ),
                ],
              ),
              const SizedBox(height: FlumusicSpacing.xs),
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: eqState.profiles.map((EqProfile p) {
                    final bool selected = p.id == profile.id;
                    return Padding(
                      padding: const EdgeInsets.only(right: 8.0),
                      child: ChoiceChip(
                        key: ValueKey<String>('eq_preset_chip_${p.id}'),
                        label: Text(p.name),
                        selected: selected,
                        onSelected: (_) => _updateProfile(p),
                      ),
                    );
                  }).toList(growable: false),
                ),
              ),

              const SizedBox(height: FlumusicSpacing.lg),

              if (_editorMode == _EqEditorMode.easy) ...<Widget>[
                Text(
                  'Ecualizador gráfico de 10 bandas',
                  style: theme.textTheme.titleSmall?.copyWith(
                    color: scheme.onSurface,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                _EasyGraphicEqPanel(
                  key: const ValueKey<String>('eq_easy_10band_panel'),
                  gainsDb: _easyGainsForProfile(profile),
                  labels: _kEasyLabels,
                  minDb: _kEasyMinDb,
                  maxDb: _kEasyMaxDb,
                  enabled: profile.enabled,
                  onBandChanged: (int idx, double value, {bool debounce = false}) =>
                      _updateEasyBand(profile, idx, value, debounce: debounce),
                ),
              ] else ...<Widget>[
              // Band editor header
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: <Widget>[
                  Text(
                    'Bandas (${profile.bands.length}/$_kMaxBands)',
                    style: theme.textTheme.titleSmall?.copyWith(
                      color: scheme.onSurface,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  FilledButton.tonalIcon(
                    key: const ValueKey<String>('eq_add_band_button'),
                    onPressed: profile.bands.length >= _kMaxBands
                        ? null
                        : () {
                            final List<EqBand> nextBands =
                                List<EqBand>.from(profile.bands)
                                  ..add(
                                    const EqBand(
                                      enabled: true,
                                      filterType: EqFilterType.peaking,
                                      freqHz: 1000.0,
                                      gainDb: 0.0,
                                      q: 1.0,
                                    ),
                                  );
                            _updateProfile(
                              _copyProfile(
                                profile,
                                enabled: true,
                                bands: nextBands,
                              ),
                            );
                          },
                    icon: const Icon(CupertinoIcons.add, size: 16),
                    label: const Text('Añadir banda'),
                  ),
                ],
              ),
              const SizedBox(height: FlumusicSpacing.sm),

              if (profile.bands.isEmpty)
                Container(
                  padding: const EdgeInsets.all(FlumusicSpacing.lg),
                  decoration: BoxDecoration(
                    color: scheme.surfaceContainerLow,
                    borderRadius: BorderRadius.circular(FlumusicRadius.lg),
                    border: Border.all(
                      color: scheme.outlineVariant.withValues(alpha: 0.4),
                    ),
                  ),
                  child: Text(
                    'Sin bandas activas. Elige un preset, importa un archivo AutoEq o pulsa "Añadir banda".',
                    textAlign: TextAlign.center,
                    style: TextStyle(color: scheme.onSurfaceVariant),
                  ),
                )
              else
                for (int i = 0; i < profile.bands.length; i++)
                  _BandEditorCard(
                    key: ValueKey<String>('eq_band_card_$i'),
                    index: i,
                    band: profile.bands[i],
                    filterShortLabel:
                        _filterShortLabel(profile.bands[i].filterType),
                    formatFreq: _formatFreq,
                    formatDb: _formatDb,
                    freqToSlider: _freqToSlider,
                    sliderToFreq: _sliderToFreq,
                    minGainDb: _kMinGainDb,
                    maxGainDb: _kMaxGainDb,
                    minQ: _kMinQ,
                    maxQ: _kMaxQ,
                    onChanged: (EqBand updated, {bool debounce = false}) {
                      final List<EqBand> nextBands =
                          List<EqBand>.from(profile.bands);
                      nextBands[i] = updated;
                      _updateProfile(
                        _copyProfile(profile, bands: nextBands),
                        debounce: debounce,
                      );
                    },
                    onDelete: () {
                      final List<EqBand> nextBands =
                          List<EqBand>.from(profile.bands)..removeAt(i);
                      _updateProfile(_copyProfile(profile, bands: nextBands));
                    },
                    copyBand: _copyBand,
                  ),
              ],
            ],
          );
        },
      ),
    );
  }
}

class _EasyGraphicEqPanel extends StatelessWidget {
  const _EasyGraphicEqPanel({
    super.key,
    required this.gainsDb,
    required this.labels,
    required this.minDb,
    required this.maxDb,
    required this.enabled,
    required this.onBandChanged,
  });

  final List<double> gainsDb;
  final List<String> labels;
  final double minDb;
  final double maxDb;
  final bool enabled;
  final void Function(int index, double value, {bool debounce}) onBandChanged;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      height: 256.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 12.0),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.lg),
        border: Border.all(
          color: scheme.outlineVariant.withValues(alpha: 0.5),
        ),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: List<Widget>.generate(labels.length, (int i) {
          final double value = (i < gainsDb.length ? gainsDb[i] : 0.0)
              .clamp(minDb, maxDb);
          final String valueText = value > 0
              ? '+${value.toStringAsFixed(0)}'
              : value.toStringAsFixed(0);
          return Expanded(
            child: Column(
              children: <Widget>[
                Text(
                  valueText,
                  style: TextStyle(
                    fontSize: 10.0,
                    fontWeight: FontWeight.w600,
                    color: enabled ? scheme.primary : scheme.onSurfaceVariant,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
                Expanded(
                  child: RotatedBox(
                    quarterTurns: 3,
                    child: SliderTheme(
                      data: SliderTheme.of(context).copyWith(
                        trackHeight: 3.0,
                        thumbShape: const RoundSliderThumbShape(
                          enabledThumbRadius: 7.0,
                        ),
                        overlayShape: const RoundSliderOverlayShape(
                          overlayRadius: 14.0,
                        ),
                      ),
                      child: Slider(
                        key: ValueKey<String>('eq_easy_band_slider_$i'),
                        value: value,
                        min: minDb,
                        max: maxDb,
                        onChanged: (double v) =>
                            onBandChanged(i, v, debounce: true),
                        onChangeEnd: (double v) => onBandChanged(i, v),
                      ),
                    ),
                  ),
                ),
                Text(
                  labels[i],
                  style: TextStyle(
                    fontSize: 10.0,
                    color: scheme.onSurfaceVariant,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ],
            ),
          );
        }),
      ),
    );
  }
}

class _BandEditorCard extends StatelessWidget {
  const _BandEditorCard({
    super.key,
    required this.index,
    required this.band,
    required this.filterShortLabel,
    required this.formatFreq,
    required this.formatDb,
    required this.freqToSlider,
    required this.sliderToFreq,
    required this.minGainDb,
    required this.maxGainDb,
    required this.minQ,
    required this.maxQ,
    required this.onChanged,
    required this.onDelete,
    required this.copyBand,
  });

  final int index;
  final EqBand band;
  final String filterShortLabel;
  final String Function(double) formatFreq;
  final String Function(double) formatDb;
  final double Function(double) freqToSlider;
  final double Function(double) sliderToFreq;
  final double minGainDb;
  final double maxGainDb;
  final double minQ;
  final double maxQ;
  final void Function(EqBand band, {bool debounce}) onChanged;
  final VoidCallback onDelete;
  final EqBand Function(
    EqBand base, {
    bool? enabled,
    EqFilterType? filterType,
    double? freqHz,
    double? gainDb,
    double? q,
  }) copyBand;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    final bool isFilterPass = band.filterType == EqFilterType.lowPass ||
        band.filterType == EqFilterType.highPass;

    return Container(
      margin: const EdgeInsets.only(bottom: FlumusicSpacing.sm),
      padding: const EdgeInsets.fromLTRB(12.0, 8.0, 8.0, 8.0),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.lg),
        border: Border.all(
          color: band.enabled
              ? scheme.primary.withValues(alpha: 0.35)
              : scheme.outlineVariant.withValues(alpha: 0.4),
        ),
      ),
      child: Column(
        children: <Widget>[
          Row(
            children: <Widget>[
              Switch.adaptive(
                key: ValueKey<String>('eq_band_enabled_$index'),
                value: band.enabled,
                onChanged: (bool value) =>
                    onChanged(copyBand(band, enabled: value)),
              ),
              const SizedBox(width: 4.0),
              DropdownButton<EqFilterType>(
                key: ValueKey<String>('eq_band_type_$index'),
                value: band.filterType,
                underline: const SizedBox.shrink(),
                dropdownColor: scheme.surfaceContainerHigh,
                items: const <DropdownMenuItem<EqFilterType>>[
                  DropdownMenuItem<EqFilterType>(
                    value: EqFilterType.peaking,
                    child: Text('PK'),
                  ),
                  DropdownMenuItem<EqFilterType>(
                    value: EqFilterType.lowShelf,
                    child: Text('LS'),
                  ),
                  DropdownMenuItem<EqFilterType>(
                    value: EqFilterType.highShelf,
                    child: Text('HS'),
                  ),
                  DropdownMenuItem<EqFilterType>(
                    value: EqFilterType.lowPass,
                    child: Text('LP'),
                  ),
                  DropdownMenuItem<EqFilterType>(
                    value: EqFilterType.highPass,
                    child: Text('HP'),
                  ),
                ],
                onChanged: (EqFilterType? nextType) {
                  if (nextType != null) {
                    onChanged(copyBand(band, filterType: nextType));
                  }
                },
              ),
              const SizedBox(width: 8.0),
              Expanded(
                child: Text(
                  '${formatFreq(band.freqHz)}${isFilterPass ? '' : ' · ${formatDb(band.gainDb)}'} · Q ${band.q.toStringAsFixed(2)}',
                  style: TextStyle(
                    color: scheme.onSurface,
                    fontSize: 12.5,
                    fontWeight: FontWeight.w500,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              IconButton(
                key: ValueKey<String>('eq_band_delete_$index'),
                tooltip: 'Eliminar banda',
                icon: Icon(
                  CupertinoIcons.trash,
                  size: 18,
                  color: scheme.onSurfaceVariant,
                ),
                onPressed: onDelete,
              ),
            ],
          ),
          _MiniSliderRow(
            label: 'Freq',
            valueText: formatFreq(band.freqHz),
            value: freqToSlider(band.freqHz),
            min: 0.0,
            max: 1.0,
            onChanged: (double t) =>
                onChanged(copyBand(band, freqHz: sliderToFreq(t)), debounce: true),
            onChangeEnd: (double t) =>
                onChanged(copyBand(band, freqHz: sliderToFreq(t))),
          ),
          if (!isFilterPass)
            _MiniSliderRow(
              label: 'Gain',
              valueText: formatDb(band.gainDb),
              value: band.gainDb.clamp(minGainDb, maxGainDb),
              min: minGainDb,
              max: maxGainDb,
              onChanged: (double v) =>
                  onChanged(copyBand(band, gainDb: v), debounce: true),
              onChangeEnd: (double v) => onChanged(copyBand(band, gainDb: v)),
            ),
          _MiniSliderRow(
            label: 'Q',
            valueText: band.q.toStringAsFixed(2),
            value: band.q.clamp(minQ, maxQ),
            min: minQ,
            max: maxQ,
            onChanged: (double v) =>
                onChanged(copyBand(band, q: v), debounce: true),
            onChangeEnd: (double v) => onChanged(copyBand(band, q: v)),
          ),
        ],
      ),
    );
  }
}

class _MiniSliderRow extends StatelessWidget {
  const _MiniSliderRow({
    required this.label,
    required this.valueText,
    required this.value,
    required this.min,
    required this.max,
    required this.onChanged,
    required this.onChangeEnd,
  });

  final String label;
  final String valueText;
  final double value;
  final double min;
  final double max;
  final ValueChanged<double> onChanged;
  final ValueChanged<double> onChangeEnd;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Row(
      children: <Widget>[
        SizedBox(
          width: 34.0,
          child: Text(
            label,
            style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 11.5),
          ),
        ),
        Expanded(
          child: Slider(
            value: value,
            min: min,
            max: max,
            onChanged: onChanged,
            onChangeEnd: onChangeEnd,
          ),
        ),
        SizedBox(
          width: 58.0,
          child: Text(
            valueText,
            textAlign: TextAlign.right,
            style: TextStyle(
              color: scheme.onSurface,
              fontSize: 11.5,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ],
    );
  }
}

class _EqResponseCurvePainter extends CustomPainter {
  _EqResponseCurvePainter({
    required this.freqsHz,
    required this.curveDb,
    required this.profile,
    required this.accentColor,
    required this.gridColor,
    required this.labelColor,
    required this.surfaceColor,
  });

  final List<double> freqsHz;
  final List<double> curveDb;
  final EqProfile profile;
  final Color accentColor;
  final Color gridColor;
  final Color labelColor;
  final Color surfaceColor;

  static const double _minDb = -15.0;
  static const double _maxDb = 15.0;
  static const double _minFreq = 20.0;
  static const double _maxFreq = 20000.0;
  static const List<(double, String)> _freqGuides = <(double, String)>[
    (32.0, '32'),
    (64.0, '64'),
    (125.0, '125'),
    (250.0, '250'),
    (500.0, '500'),
    (1000.0, '1k'),
    (2000.0, '2k'),
    (4000.0, '4k'),
    (8000.0, '8k'),
    (16000.0, '16k'),
  ];

  double _xForFreq(double freq, Rect plotRect) {
    final double clamped = freq.clamp(_minFreq, _maxFreq);
    final double norm =
        math.log(clamped / _minFreq) / math.log(_maxFreq / _minFreq);
    return plotRect.left + norm * plotRect.width;
  }

  double _yForDb(double db, Rect plotRect) {
    final double clamped = db.clamp(_minDb, _maxDb);
    final double norm = (clamped - _minDb) / (_maxDb - _minDb);
    return plotRect.bottom - norm * plotRect.height;
  }

  @override
  void paint(Canvas canvas, Size size) {
    const double leftPad = 30.0;
    const double bottomPad = 18.0;
    final Rect plotRect = Rect.fromLTWH(
      leftPad,
      4.0,
      math.max(1.0, size.width - leftPad - 4.0),
      math.max(1.0, size.height - bottomPad - 4.0),
    );

    final Paint gridPaint = Paint()
      ..color = gridColor
      ..strokeWidth = 1.0;

    final TextStyle labelStyle = TextStyle(
      color: labelColor,
      fontSize: 9.5,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );

    // Horizontal dB guide lines
    for (final double db in const <double>[-15, -10, -5, 0, 5, 10, 15]) {
      final double y = _yForDb(db, plotRect);
      gridPaint.strokeWidth = db == 0 ? 1.4 : 0.7;
      canvas.drawLine(
        Offset(plotRect.left, y),
        Offset(plotRect.right, y),
        gridPaint,
      );
      if (db == -15 || db == -5 || db == 0 || db == 5 || db == 15) {
        final TextPainter tp = TextPainter(
          text: TextSpan(
            text: db > 0 ? '+${db.toInt()}' : '${db.toInt()}',
            style: labelStyle,
          ),
          textDirection: TextDirection.ltr,
        )..layout();
        tp.paint(canvas, Offset(plotRect.left - tp.width - 5.0, y - tp.height / 2));
      }
    }

    // Vertical log-frequency guide lines
    gridPaint.strokeWidth = 0.7;
    for (final (double freq, String label) in _freqGuides) {
      final double x = _xForFreq(freq, plotRect);
      canvas.drawLine(
        Offset(x, plotRect.top),
        Offset(x, plotRect.bottom),
        gridPaint,
      );
      final TextPainter tp = TextPainter(
        text: TextSpan(text: label, style: labelStyle),
        textDirection: TextDirection.ltr,
      )..layout();
      tp.paint(canvas, Offset(x - tp.width / 2, plotRect.bottom + 4.0));
    }

    // Curve path + gradient fill
    final int count = math.min(freqsHz.length, curveDb.length);
    if (count >= 2) {
      final Path linePath = Path();
      final Path fillPath = Path();
      final double zeroY = _yForDb(0.0, plotRect);

      for (int i = 0; i < count; i++) {
        final double x = _xForFreq(freqsHz[i], plotRect);
        final double y = _yForDb(curveDb[i], plotRect);
        if (i == 0) {
          linePath.moveTo(x, y);
          fillPath.moveTo(x, zeroY);
          fillPath.lineTo(x, y);
        } else {
          linePath.lineTo(x, y);
          fillPath.lineTo(x, y);
        }
      }
      fillPath.lineTo(_xForFreq(freqsHz[count - 1], plotRect), zeroY);
      fillPath.close();

      final Color strokeColor =
          profile.enabled ? accentColor : labelColor.withValues(alpha: 0.55);

      canvas.drawPath(
        fillPath,
        Paint()
          ..shader = LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: <Color>[
              strokeColor.withValues(alpha: profile.enabled ? 0.30 : 0.12),
              strokeColor.withValues(alpha: 0.02),
            ],
          ).createShader(plotRect),
      );

      canvas.drawPath(
        linePath,
        Paint()
          ..color = strokeColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = profile.enabled ? 2.4 : 1.5
          ..strokeCap = StrokeCap.round
          ..strokeJoin = StrokeJoin.round,
      );
    }

    // Active band frequency markers
    if (profile.enabled) {
      final Paint dotFill = Paint()..color = accentColor;
      final Paint dotStroke = Paint()
        ..color = surfaceColor
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.0;

      for (final EqBand band in profile.bands) {
        if (!band.enabled) continue;
        final double x = _xForFreq(band.freqHz, plotRect);
        final double y = _yForDb(band.gainDb + profile.preampDb, plotRect);
        canvas.drawCircle(Offset(x, y), 4.5, dotFill);
        canvas.drawCircle(Offset(x, y), 4.5, dotStroke);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _EqResponseCurvePainter oldDelegate) {
    return oldDelegate.profile != profile ||
        !listEquals(oldDelegate.curveDb, curveDb) ||
        oldDelegate.accentColor != accentColor ||
        oldDelegate.gridColor != gridColor;
  }
}

class _ImportAutoEqDialog extends StatefulWidget {
  const _ImportAutoEqDialog({required this.onImport});

  final Future<EqProfile> Function({
    required String name,
    required String rawText,
  }) onImport;

  @override
  State<_ImportAutoEqDialog> createState() => _ImportAutoEqDialogState();
}

class _ImportAutoEqDialogState extends State<_ImportAutoEqDialog> {
  final TextEditingController _nameController = TextEditingController();
  final TextEditingController _textController = TextEditingController();
  String? _errorText;
  bool _importing = false;

  @override
  void dispose() {
    _nameController.dispose();
    _textController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final String profileName = _nameController.text.trim();
    final String rawText = _textController.text.trim();
    if (profileName.isEmpty || rawText.isEmpty) {
      setState(() {
        _errorText = 'Ingresa un nombre y el texto del perfil AutoEq.';
      });
      return;
    }
    setState(() {
      _importing = true;
      _errorText = null;
    });
    try {
      await widget.onImport(name: profileName, rawText: rawText);
      if (mounted) {
        Navigator.of(context).pop();
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _importing = false;
          _errorText = 'Formato AutoEq inválido: $e';
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      key: const ValueKey<String>('eq_import_autoeq_dialog'),
      backgroundColor: scheme.surfaceContainerHigh,
      title: Text(
        'Importar perfil AutoEq',
        style: TextStyle(color: scheme.onSurface),
      ),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              'Pega el contenido de un perfil AutoEq, oratory1990 o Equalizer APO (.txt).',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
            const SizedBox(height: FlumusicSpacing.smMd),
            TextField(
              key: const ValueKey<String>('eq_import_name_field'),
              controller: _nameController,
              textInputAction: TextInputAction.next,
              decoration: const InputDecoration(
                labelText: 'Nombre del perfil',
                hintText: 'Sony WH-1000XM4 (oratory1990)',
              ),
            ),
            const SizedBox(height: FlumusicSpacing.smMd),
            TextField(
              key: const ValueKey<String>('eq_import_text_field'),
              controller: _textController,
              maxLines: 7,
              style: const TextStyle(
                fontFamily: 'monospace',
                fontSize: 12.0,
              ),
              decoration: const InputDecoration(
                labelText: 'Texto AutoEq / APO',
                hintText:
                    'Preamp: -6.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.71',
                alignLabelWithHint: true,
              ),
            ),
            if (_errorText != null) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.sm),
              Text(
                _errorText!,
                key: const ValueKey<String>('eq_import_error_text'),
                style: TextStyle(
                  color: scheme.error,
                  fontSize: 12.0,
                ),
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: _importing ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancelar'),
        ),
        FilledButton(
          key: const ValueKey<String>('eq_import_confirm_button'),
          onPressed: _importing ? null : _submit,
          child: _importing
              ? const SizedBox(
                  width: 16.0,
                  height: 16.0,
                  child: CircularProgressIndicator(strokeWidth: 2.0),
                )
              : const Text('Importar'),
        ),
      ],
    );
  }
}

class _SaveEqProfileDialog extends StatefulWidget {
  const _SaveEqProfileDialog({required this.initialName});

  final String initialName;

  @override
  State<_SaveEqProfileDialog> createState() => _SaveEqProfileDialogState();
}

class _SaveEqProfileDialogState extends State<_SaveEqProfileDialog> {
  late final TextEditingController _nameController;

  @override
  void initState() {
    super.initState();
    _nameController = TextEditingController(text: widget.initialName);
  }

  @override
  void dispose() {
    _nameController.dispose();
    super.dispose();
  }

  void _confirm() {
    final String trimmed = _nameController.text.trim();
    if (trimmed.isNotEmpty) {
      Navigator.of(context).pop(trimmed);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      backgroundColor: scheme.surfaceContainerHigh,
      title: Text(
        'Guardar perfil EQ',
        style: TextStyle(color: scheme.onSurface),
      ),
      content: TextField(
        key: const ValueKey<String>('eq_save_name_field'),
        controller: _nameController,
        autofocus: true,
        decoration: const InputDecoration(
          labelText: 'Nombre del perfil',
          hintText: 'Mi ecualización',
        ),
        onSubmitted: (_) => _confirm(),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancelar'),
        ),
        FilledButton(
          key: const ValueKey<String>('eq_save_confirm_button'),
          onPressed: _confirm,
          child: const Text('Guardar'),
        ),
      ],
    );
  }
}
