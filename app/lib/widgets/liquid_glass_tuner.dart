import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/foundation.dart'
    show debugPrint, kDebugMode, visibleForTesting;
import 'package:flutter/services.dart' show Clipboard, ClipboardData;

import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'glass_surface.dart';

/// Live in-memory calibration state for Liquid Glass v2.
/// Strictly disabled in release builds unless `FLUMUSIC_GLASS_TUNER=true`.
abstract final class LiquidGlassDebugTuner {
  static const bool _kFlagEnabled = bool.fromEnvironment(
    'FLUMUSIC_GLASS_TUNER',
    defaultValue: false,
  );

  @visibleForTesting
  static bool? debugIsEnabledOverride;

  /// Whether the live calibration UI and global overrides are active.
  static bool get isEnabled =>
      debugIsEnabledOverride ?? (kDebugMode || _kFlagEnabled);

  /// Active live overrides applied across floating [GlassSurface] widgets.
  static final ValueNotifier<LiquidGlassTuneOverrides?> overrides =
      ValueNotifier<LiquidGlassTuneOverrides?>(null);

  /// Whether the floating debug overlay is currently visible over [AppShell].
  static final ValueNotifier<bool> panelVisible = ValueNotifier<bool>(false);

  static void showPanel() {
    if (!isEnabled) return;
    panelVisible.value = true;
  }

  static void hidePanel() {
    panelVisible.value = false;
  }

  static void update(LiquidGlassTuneOverrides next) {
    if (!isEnabled) return;
    overrides.value = next;
  }

  static void reset() {
    overrides.value = null;
  }

  @visibleForTesting
  static void debugReset() {
    debugIsEnabledOverride = null;
    overrides.value = null;
    panelVisible.value = false;
  }

  /// Formats the currently calibrated parameters as a paste-ready Dart snippet.
  static String formatPresetSnippet({
    required LiquidGlassThemePreset preset,
    required double tintLevel,
    LiquidGlassTuneOverrides? current,
  }) {
    final double tintAlpha =
        current?.tintAlpha ?? preset.tintAlphaFor(tintLevel);
    final double blurSigma =
        current?.blurSigma ?? preset.blurSigmaFor(tintLevel);
    final double refractDp =
        current?.refractDp ?? preset.refractDpFor(tintLevel);
    final double magnification =
        current?.magnification ?? preset.magnification;
    final double mirrorReflectivity =
        current?.mirrorReflectivity ?? preset.mirrorReflectivity;
    final double rimWidth = current?.bevelWidthDp ?? preset.bevelWidthDp;
    final double rimIntensity = current?.rimIntensity ?? preset.rimIntensity;
    final double saturation = current?.saturation ?? preset.saturation;
    final double chromaDp = current?.chromaDp ?? preset.chromaDpFor(tintLevel);

    return '// Liquid Glass (${preset.name}) @ tintLevel=${tintLevel.toStringAsFixed(2)}\n'
        'tintAlpha: ${tintAlpha.toStringAsFixed(3)},\n'
        'blurSigma: ${blurSigma.toStringAsFixed(2)},\n'
        'refractDp: ${refractDp.toStringAsFixed(2)},\n'
        'magnification: ${magnification.toStringAsFixed(3)},\n'
        'mirrorReflectivity: ${mirrorReflectivity.toStringAsFixed(2)},\n'
        'bevelWidthDp: ${rimWidth.toStringAsFixed(2)},\n'
        'rimIntensity: ${rimIntensity.toStringAsFixed(2)},\n'
        'saturation: ${saturation.toStringAsFixed(2)},\n'
        'chromaDp: ${chromaDp.toStringAsFixed(2)},';
  }
}

/// Compact floating calibration overlay rendered in the upper portion of
/// [AppShell] (only when [LiquidGlassDebugTuner.isEnabled] is true) so the user
/// can tune Liquid Glass parameters while watching `MiniPlayer`, dock pill, and
/// circular `Search` button live over artwork.
class LiquidGlassDebugOverlay extends StatelessWidget {
  const LiquidGlassDebugOverlay({super.key});

  @override
  Widget build(BuildContext context) {
    if (!LiquidGlassDebugTuner.isEnabled) {
      return const SizedBox.shrink();
    }

    return ValueListenableBuilder<bool>(
      valueListenable: LiquidGlassDebugTuner.panelVisible,
      builder: (BuildContext context, bool visible, _) {
        if (!visible) {
          return const SizedBox.shrink();
        }
        return ValueListenableBuilder<LiquidGlassTuneOverrides?>(
          valueListenable: LiquidGlassDebugTuner.overrides,
          builder: (BuildContext context, LiquidGlassTuneOverrides? current, _) {
            final ThemeData theme = Theme.of(context);
            final AppThemeMode mode = FlumusicVisualStyleScope.themeModeOf(
              context,
            );
            final double tintLevel = FlumusicVisualStyleScope.glassTintLevelOf(
              context,
            );
            final LiquidGlassThemePreset preset = FlumusicGlassPresets.resolve(
              themeMode: mode,
              brightness: theme.brightness,
            );
            final double tintAlpha =
                current?.tintAlpha ?? preset.tintAlphaFor(tintLevel);
            final double blurSigma =
                current?.blurSigma ?? preset.blurSigmaFor(tintLevel);
            final double refraction =
                current?.refractDp ?? preset.refractDpFor(tintLevel);
            final double magnification =
                current?.magnification ?? preset.magnification;
            final double mirrorReflectivity =
                current?.mirrorReflectivity ?? preset.mirrorReflectivity;
            final double rimWidth =
                current?.bevelWidthDp ?? preset.bevelWidthDp;
            final double rimIntensity =
                current?.rimIntensity ?? preset.rimIntensity;
            final double saturation = current?.saturation ?? preset.saturation;
            final double chroma =
                current?.chromaDp ?? preset.chromaDpFor(tintLevel);

            void apply({
              double? nextTintAlpha,
              double? nextBlurSigma,
              double? nextRefraction,
              double? nextMagnification,
              double? nextMirrorReflectivity,
              double? nextRimWidth,
              double? nextRimIntensity,
              double? nextSaturation,
              double? nextChroma,
            }) {
              LiquidGlassDebugTuner.update(
                LiquidGlassTuneOverrides(
                  tintAlpha: nextTintAlpha ?? tintAlpha,
                  blurSigma: nextBlurSigma ?? blurSigma,
                  refractDp: nextRefraction ?? refraction,
                  magnification: nextMagnification ?? magnification,
                  mirrorReflectivity:
                      nextMirrorReflectivity ?? mirrorReflectivity,
                  bevelWidthDp: nextRimWidth ?? rimWidth,
                  rimIntensity: nextRimIntensity ?? rimIntensity,
                  saturation: nextSaturation ?? saturation,
                  chromaDp: nextChroma ?? chroma,
                ),
              );
            }

            final String routeLabel =
                LiquidGlassShaderSupport.lastReportedRoute ?? 'PENDING';

            return Positioned(
              top: 0.0,
              left: 12.0,
              right: 12.0,
              child: SafeArea(
                bottom: false,
                child: Material(
                  key: const ValueKey<String>('liquid_glass_debug_tuner_panel'),
                  color: const Color(0xE8101016),
                  borderRadius: BorderRadius.circular(18.0),
                  elevation: 8.0,
                  child: Container(
                    constraints: const BoxConstraints(maxHeight: 370.0),
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(18.0),
                      border: Border.all(
                        color: FlumusicColors.glassSpecular.withValues(
                          alpha: 0.16,
                        ),
                      ),
                    ),
                    padding: const EdgeInsets.fromLTRB(12.0, 8.0, 12.0, 10.0),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: Text(
                                'Liquid Glass Live · ${preset.name.toUpperCase()} ($routeLabel)',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: FlumusicTypography.labelMd.copyWith(
                                  color: FlumusicColors.onSurface,
                                ),
                              ),
                            ),
                            IconButton(
                              key: const ValueKey<String>(
                                'liquid_glass_tuner_close_button',
                              ),
                              onPressed: LiquidGlassDebugTuner.hidePanel,
                              icon: const Icon(
                                Icons.close,
                                size: 18.0,
                                color: FlumusicColors.onSurface,
                              ),
                              padding: EdgeInsets.zero,
                              constraints: const BoxConstraints.tightFor(
                                width: 32.0,
                                height: 32.0,
                              ),
                            ),
                          ],
                        ),
                        Flexible(
                          child: SingleChildScrollView(
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_blur_sigma',
                                  ),
                                  label: 'blurSigma',
                                  value: blurSigma.clamp(0.0, 12.0),
                                  min: 0.0,
                                  max: 12.0,
                                  onChanged: (double v) =>
                                      apply(nextBlurSigma: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_refraction',
                                  ),
                                  label: 'refraction',
                                  value: refraction.clamp(0.0, 24.0),
                                  min: 0.0,
                                  max: 24.0,
                                  onChanged: (double v) =>
                                      apply(nextRefraction: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_magnification',
                                  ),
                                  label: 'magnification',
                                  value: magnification.clamp(0.0, 0.20),
                                  min: 0.0,
                                  max: 0.20,
                                  decimals: 3,
                                  onChanged: (double v) =>
                                      apply(nextMagnification: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_mirror_reflectivity',
                                  ),
                                  label: 'mirrorReflectivity',
                                  value: mirrorReflectivity.clamp(0.0, 1.5),
                                  min: 0.0,
                                  max: 1.5,
                                  onChanged: (double v) =>
                                      apply(nextMirrorReflectivity: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_tint_alpha',
                                  ),
                                  label: 'tintAlpha',
                                  value: tintAlpha.clamp(0.0, 0.50),
                                  min: 0.0,
                                  max: 0.50,
                                  decimals: 3,
                                  onChanged: (double v) =>
                                      apply(nextTintAlpha: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_rim_width',
                                  ),
                                  label: 'rimWidth',
                                  value: rimWidth.clamp(4.0, 28.0),
                                  min: 4.0,
                                  max: 28.0,
                                  onChanged: (double v) =>
                                      apply(nextRimWidth: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_rim_intensity',
                                  ),
                                  label: 'rimIntensity',
                                  value: rimIntensity.clamp(0.0, 1.4),
                                  min: 0.0,
                                  max: 1.4,
                                  onChanged: (double v) =>
                                      apply(nextRimIntensity: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_saturation',
                                  ),
                                  label: 'saturation',
                                  value: saturation.clamp(0.8, 2.0),
                                  min: 0.8,
                                  max: 2.0,
                                  onChanged: (double v) =>
                                      apply(nextSaturation: v),
                                ),
                                _TunerSlider(
                                  sliderKey: const ValueKey<String>(
                                    'tuner_slider_chroma',
                                  ),
                                  label: 'chroma',
                                  value: chroma.clamp(0.0, 3.0),
                                  min: 0.0,
                                  max: 3.0,
                                  onChanged: (double v) =>
                                      apply(nextChroma: v),
                                ),
                              ],
                            ),
                          ),
                        ),
                        const SizedBox(height: 6.0),
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: OutlinedButton(
                                key: const ValueKey<String>(
                                  'liquid_glass_tuner_reset_button',
                                ),
                                onPressed: LiquidGlassDebugTuner.reset,
                                style: OutlinedButton.styleFrom(
                                  foregroundColor: FlumusicColors.onSurface,
                                  side: BorderSide(
                                    color: FlumusicColors.glassSpecular
                                        .withValues(alpha: 0.24),
                                  ),
                                  padding: const EdgeInsets.symmetric(
                                    vertical: 8.0,
                                  ),
                                ),
                                child: const Text('Restablecer'),
                              ),
                            ),
                            const SizedBox(width: 8.0),
                            Expanded(
                              child: FilledButton(
                                key: const ValueKey<String>(
                                  'liquid_glass_tuner_copy_button',
                                ),
                                onPressed: () {
                                  final String snippet =
                                      LiquidGlassDebugTuner.formatPresetSnippet(
                                    preset: preset,
                                    tintLevel: tintLevel,
                                    current: current,
                                  );
                                  debugPrint(
                                    '[Flumusic][LiquidGlass][Preset]\n$snippet',
                                  );
                                  unawaited(
                                    Clipboard.setData(
                                      ClipboardData(text: snippet),
                                    ),
                                  );
                                  ScaffoldMessenger.maybeOf(context)
                                      ?.showSnackBar(
                                    const SnackBar(
                                      content: Text(
                                        'Preset copiado al portapapeles y logcat',
                                      ),
                                    ),
                                  );
                                },
                                style: FilledButton.styleFrom(
                                  backgroundColor: FlumusicColors.accent,
                                  foregroundColor: FlumusicColors.onSurface,
                                  padding: const EdgeInsets.symmetric(
                                    vertical: 8.0,
                                  ),
                                ),
                                child: const Text('Copiar preset'),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }
}

class _TunerSlider extends StatelessWidget {
  const _TunerSlider({
    required this.sliderKey,
    required this.label,
    required this.value,
    required this.min,
    required this.max,
    required this.onChanged,
    this.decimals = 2,
  });

  final Key sliderKey;
  final String label;
  final double value;
  final double min;
  final double max;
  final ValueChanged<double> onChanged;
  final int decimals;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: <Widget>[
        SizedBox(
          width: 102.0,
          child: Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: FlumusicTypography.labelSm.copyWith(
              color: FlumusicColors.onSurfaceVariant,
            ),
          ),
        ),
        Expanded(
          child: SliderTheme(
            data: SliderTheme.of(context).copyWith(
              trackHeight: 2.5,
              thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 6.5),
              overlayShape: const RoundSliderOverlayShape(overlayRadius: 12.0),
              activeTrackColor: FlumusicColors.accent,
              inactiveTrackColor: FlumusicColors.glassSpecular.withValues(
                alpha: 0.16,
              ),
              thumbColor: FlumusicColors.onSurface,
            ),
            child: Slider(
              key: sliderKey,
              value: value,
              min: min,
              max: max,
              onChanged: onChanged,
            ),
          ),
        ),
        SizedBox(
          width: 44.0,
          child: Text(
            value.toStringAsFixed(decimals),
            textAlign: TextAlign.end,
            style: FlumusicTypography.tabular(
              FlumusicTypography.labelSm.copyWith(
                color: FlumusicColors.onSurface,
              ),
            ),
          ),
        ),
      ],
    );
  }
}
