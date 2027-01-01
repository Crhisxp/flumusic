import 'dart:async';
import 'dart:io' show Platform;
import 'dart:math' as math;
import 'dart:ui';

import 'package:flutter/foundation.dart'
    show debugPrint, kIsWeb, visibleForTesting;
import 'package:flutter/services.dart'
    show MethodChannel, MissingPluginException, PlatformException;
import 'package:flutter/widgets.dart';

import '../state/visual_preferences_service.dart';
import '../theme/flumusic_tokens.dart';
import 'liquid_glass_tuner.dart';

/// Semantic layer role for [GlassSurface] following Apple's two-layer Liquid
/// Glass discipline (`apple-design` HIG + `LastWave-Native` target gating):
///
/// - [regular]: Primary floating chrome (`MiniPlayer`, bottom navigation dock).
/// - [clear]: Highly translucent floating pills/controls over vivid media
///   (`NowPlayingScreen` media toggle, quality badge, secondary action pills).
/// - [none]: Content-layer containers (lists, settings sections, cards) — never
///   renders `BackdropFilter` or heavy glass box rims.
enum GlassSurfaceVariant {
  regular,
  clear,
  none,
}

/// GLSL float uniform slot indices for `shaders/liquid_glass.frag` (v2 optical).
/// Slots `0..1` (`uSize`) and `sampler 0` (`uTexture`) are auto-bound by
/// Flutter's `ImageFilter.shader`.
const int kLiquidGlassUniformSizeX = 0;
const int kLiquidGlassUniformSizeY = 1;
const int kLiquidGlassUniformWidgetWidthPx = 2;
const int kLiquidGlassUniformWidgetHeightPx = 3;
const int kLiquidGlassUniformRadiusPx = 4;
const int kLiquidGlassUniformDpr = 5;
const int kLiquidGlassUniformBevelWidthDp = 6;
const int kLiquidGlassUniformRefractDp = 7;
const int kLiquidGlassUniformChromaDp = 8;
const int kLiquidGlassUniformSaturation = 9;
const int kLiquidGlassUniformVibrance = 10;
const int kLiquidGlassUniformRimIntensity = 11;
const int kLiquidGlassUniformInnerCaustic = 12;
const int kLiquidGlassUniformTintR = 13;
const int kLiquidGlassUniformTintG = 14;
const int kLiquidGlassUniformTintB = 15;
const int kLiquidGlassUniformTintAlpha = 16;
const int kLiquidGlassUniformIsLightTheme = 17;
const int kLiquidGlassUniformOriginX = 18;
const int kLiquidGlassUniformOriginY = 19;
const int kLiquidGlassUniformMagnification = 20;
const int kLiquidGlassUniformMirrorReflectivity = 21;
const int kLiquidGlassUniformCount = 22;

/// Luminance-preserving saturation boost (~1.60x) retained for backwards
/// compatibility and regression tests.
const List<double> kLiquidGlassSaturationMatrix = <double>[
  1.42060, -0.35220, -0.06840, 0.0, 2.0,
  -0.17940, 1.24780, -0.06840, 0.0, 2.0,
  -0.17940, -0.35220, 1.53160, 0.0, 4.0,
  0.0, 0.0, 0.0, 1.0, 0.0,
];

/// Builds a Rec.709 luminance-preserving saturation matrix for fallback
/// `BackdropFilter` rendering without any additive gray lift (keeping AMOLED
/// `#000000` pure black).
List<double> buildThemeSaturationMatrix(
  LiquidGlassThemePreset preset, {
  LiquidGlassTuneOverrides? overrides,
}) {
  final double baseSat = overrides?.saturation ?? preset.saturation;
  final double baseVib = overrides?.vibrance ?? preset.vibrance;
  final double s = (baseSat + baseVib * 0.35).clamp(0.8, 2.0);
  final double inv = 1.0 - s;
  final double rW = 0.2126 * inv;
  final double gW = 0.7152 * inv;
  final double bW = 0.0722 * inv;
  return <double>[
    rW + s, gW, bW, 0.0, 0.0,
    rW, gW + s, bW, 0.0, 0.0,
    rW, gW, bW + s, 0.0, 0.0,
    0.0, 0.0, 0.0, 1.0, 0.0,
  ];
}

/// Optional live calibration overrides for Liquid Glass v2 (debug / tuning).
@immutable
class LiquidGlassTuneOverrides {
  const LiquidGlassTuneOverrides({
    this.refractDp,
    this.blurSigma,
    this.magnification,
    this.mirrorReflectivity,
    this.saturation,
    this.vibrance,
    this.rimIntensity,
    this.chromaDp,
    this.tintAlpha,
    this.bevelWidthDp,
  });

  final double? refractDp;
  final double? blurSigma;
  final double? magnification;
  final double? mirrorReflectivity;
  final double? saturation;
  final double? vibrance;
  final double? rimIntensity;
  final double? chromaDp;
  final double? tintAlpha;
  final double? bevelWidthDp;
}

/// Computes the top-edge specular sheen alpha for floating glass surfaces:
/// `0.08` at `0.0` (**Clear**) scaling softly down by `1.0 - tintLevel * 0.4`
/// to `0.048` at `1.0` (**Tinted**).
double computeGlassUpperSheenAlpha(double tintLevel) {
  final double t = tintLevel.clamp(0.0, 1.0);
  return 0.08 * (1.0 - t * 0.4);
}

/// Interpolates floating glass backdrop blur sigma linearly between
/// `0.0` (**Clear**) and `1.0` (**Tinted**) for [FlumusicVisualStyle.liquidGlass].
/// Returns `0.0` in [FlumusicVisualStyle.normal] or on content surfaces
/// ([GlassSurfaceVariant.none]).
double interpolateGlassBlurSigma(
  double tintLevel, {
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
  LiquidGlassThemePreset? preset,
  LiquidGlassTuneOverrides? overrides,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  if (style == FlumusicVisualStyle.normal ||
      variant == GlassSurfaceVariant.none) {
    return 0.0;
  }
  if (overrides?.blurSigma != null) {
    return overrides!.blurSigma!.clamp(0.0, 22.0);
  }
  if (variant == GlassSurfaceVariant.clear) {
    return lerpDouble(5.0, 12.0, t)!;
  }
  if (preset != null) {
    return preset.blurSigmaFor(t);
  }
  return lerpDouble(7.0, 16.0, t)!;
}

/// Interpolates glass fill alpha linearly between `0.0` (**Clear**) and
/// `1.0` (**Tinted**) for floating Liquid Glass chrome, preserving text/icon
/// legibility over bright or dark album art while staying opaque in
/// [FlumusicVisualStyle.normal].
double interpolateGlassFillAlpha(
  double tintLevel, {
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
  LiquidGlassThemePreset? preset,
  LiquidGlassTuneOverrides? overrides,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  if (style == FlumusicVisualStyle.normal) {
    return 0.96;
  }
  if (variant == GlassSurfaceVariant.none) {
    return 0.82;
  }
  if (overrides?.tintAlpha != null) {
    return overrides!.tintAlpha!.clamp(0.0, 0.85);
  }
  if (variant == GlassSurfaceVariant.clear) {
    return lerpDouble(0.14, 0.54, t)!;
  }
  if (preset != null) {
    return preset.tintAlphaFor(t);
  }
  return lerpDouble(0.18, 0.64, t)!;
}

/// Packs all 22 float uniforms (`0..21`) for `shaders/liquid_glass.frag`
/// in physical pixels scaled cleanly by [devicePixelRatio].
List<double> buildLiquidGlassUniforms({
  required LiquidGlassThemePreset preset,
  required double tintLevel,
  required double borderRadius,
  required double devicePixelRatio,
  Size surfaceSize = Size.zero,
  Offset? surfaceOrigin,
  Color? baseTintColor,
  Color? accentTintColor,
  LiquidGlassTuneOverrides? overrides,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  final double dpr =
      devicePixelRatio.isFinite ? devicePixelRatio.clamp(1.0, 4.0) : 1.0;
  final bool hasBounds = surfaceSize.width.isFinite &&
      surfaceSize.height.isFinite &&
      surfaceSize.width > 0.0 &&
      surfaceSize.height > 0.0;
  final double widthPx = hasBounds ? surfaceSize.width * dpr : 0.0;
  final double heightPx = hasBounds ? surfaceSize.height * dpr : 0.0;

  final bool hasOrigin = surfaceOrigin != null &&
      surfaceOrigin.dx.isFinite &&
      surfaceOrigin.dy.isFinite;
  final double originXPx = hasOrigin ? surfaceOrigin.dx * dpr : -1.0;
  final double originYPx = hasOrigin ? surfaceOrigin.dy * dpr : -1.0;

  final double safeRadiusDp =
      borderRadius.isFinite ? borderRadius.clamp(0.0, 9999.0) : 0.0;
  final double clampedRadiusDp = hasBounds
      ? safeRadiusDp.clamp(
          0.0,
          math.min(surfaceSize.width, surfaceSize.height) * 0.5,
        )
      : safeRadiusDp;
  final double radiusPx = (clampedRadiusDp * dpr).clamp(0.0, 4096.0);

  final double bevelWidthDp =
      (overrides?.bevelWidthDp ?? preset.bevelWidthDp).clamp(4.0, 28.0);
  final double refractDp =
      (overrides?.refractDp ?? preset.refractDpFor(t)).clamp(0.0, 24.0);
  final double chromaDp =
      (overrides?.chromaDp ?? preset.chromaDpFor(t)).clamp(0.0, 3.0);
  final double saturation =
      (overrides?.saturation ?? preset.saturation).clamp(0.8, 2.0);
  final double vibrance =
      (overrides?.vibrance ?? preset.vibrance).clamp(0.0, 0.8);
  final double rimIntensity =
      (overrides?.rimIntensity ?? preset.rimIntensity).clamp(0.0, 1.4);
  final double tintAlpha =
      (overrides?.tintAlpha ?? preset.tintAlphaFor(t)).clamp(0.0, 0.85);
  final double magnification =
      (overrides?.magnification ?? preset.magnification).clamp(0.0, 0.20);
  final double mirrorReflectivity =
      (overrides?.mirrorReflectivity ?? preset.mirrorReflectivity)
          .clamp(0.0, 1.5);

  Color resolvedTint = baseTintColor ?? preset.tintColor;
  if (accentTintColor != null) {
    resolvedTint = Color.lerp(
      resolvedTint,
      accentTintColor,
      preset.isLightTheme ? 0.04 : 0.12,
    )!;
  }

  final List<double> uniforms = List<double>.filled(
    kLiquidGlassUniformCount,
    0.0,
  );
  uniforms[kLiquidGlassUniformSizeX] = widthPx > 0.0 ? widthPx : 1.0;
  uniforms[kLiquidGlassUniformSizeY] = heightPx > 0.0 ? heightPx : 1.0;
  uniforms[kLiquidGlassUniformWidgetWidthPx] = widthPx;
  uniforms[kLiquidGlassUniformWidgetHeightPx] = heightPx;
  uniforms[kLiquidGlassUniformRadiusPx] = radiusPx;
  uniforms[kLiquidGlassUniformDpr] = dpr;
  uniforms[kLiquidGlassUniformBevelWidthDp] = bevelWidthDp;
  uniforms[kLiquidGlassUniformRefractDp] = refractDp;
  uniforms[kLiquidGlassUniformChromaDp] = chromaDp;
  uniforms[kLiquidGlassUniformSaturation] = saturation;
  uniforms[kLiquidGlassUniformVibrance] = vibrance;
  uniforms[kLiquidGlassUniformRimIntensity] = rimIntensity;
  uniforms[kLiquidGlassUniformInnerCaustic] = preset.innerCausticAlpha;
  uniforms[kLiquidGlassUniformTintR] = resolvedTint.r;
  uniforms[kLiquidGlassUniformTintG] = resolvedTint.g;
  uniforms[kLiquidGlassUniformTintB] = resolvedTint.b;
  uniforms[kLiquidGlassUniformTintAlpha] = tintAlpha;
  uniforms[kLiquidGlassUniformIsLightTheme] = preset.isLightTheme ? 1.0 : 0.0;
  uniforms[kLiquidGlassUniformOriginX] = originXPx;
  uniforms[kLiquidGlassUniformOriginY] = originYPx;
  uniforms[kLiquidGlassUniformMagnification] = magnification;
  uniforms[kLiquidGlassUniformMirrorReflectivity] = mirrorReflectivity;
  return List<double>.unmodifiable(uniforms);
}

/// Strict capability gate for the `liquid_glass.frag` v2 shader:
/// enables the shader ONLY on Android 13+ (`SDK >= 33`) when Impeller reports
/// `ImageFilter.isShaderFilterSupported`, power-save, reduced-motion, and
/// high-contrast modes are off, visual style is `liquidGlass`, and the surface
/// is primary floating chrome ([GlassSurfaceVariant.regular]).
bool shouldUseLiquidGlassShader({
  required int? androidSdkInt,
  required bool isShaderFilterSupported,
  required bool isPowerSaveMode,
  required bool disableAnimations,
  bool highContrast = false,
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
}) {
  return androidSdkInt != null &&
      androidSdkInt >= 33 &&
      isShaderFilterSupported &&
      !isPowerSaveMode &&
      !disableAnimations &&
      !highContrast &&
      style == FlumusicVisualStyle.liquidGlass &&
      variant == GlassSurfaceVariant.regular;
}

/// Manages reactive, lazy, fault-tolerant loading of `shaders/liquid_glass.frag`
/// and Android SDK probing so unsupported GPUs or Android 10–12 silently fall
/// back to the enhanced `BackdropFilter` while Android 13+ Impeller devices
/// automatically upgrade mounted floating chrome once the shader finishes loading.
abstract final class LiquidGlassShaderSupport {
  static const String shaderAsset = 'shaders/liquid_glass.frag';
  static const MethodChannel _controlChannel =
      MethodChannel('com.flumusic.app/media_control');

  /// Enables one-shot diagnostic logging per floating surface state change so
  /// `adb logcat -s flutter:I` confirms Impeller & shader attachment on device.
  static const bool _kDiagnosticsEnabled = bool.fromEnvironment(
    'FLUMUSIC_GLASS_DIAG',
    defaultValue: true,
  );

  /// Incremented whenever SDK probe or shader program load finishes so mounted
  /// [GlassSurface] targets rebuild automatically without external plumbing.
  static final ValueNotifier<int> revision = ValueNotifier<int>(0);

  static FragmentProgram? _cachedProgram;
  static bool _loadAttempted = false;
  static bool _sdkProbeAttempted = false;
  static int? _cachedAndroidSdkInt;
  static String? _lastLoadError;
  static String? _lastReportedRoute;
  static Future<int?>? _sdkProbeInFlight;
  static Future<FragmentProgram?>? _programLoadInFlight;
  static final Map<String, String> _lastDiagSignatureByTarget =
      <String, String>{};

  @visibleForTesting
  static int? debugAndroidSdkIntOverride;

  @visibleForTesting
  static bool? debugIsShaderFilterSupportedOverride;

  @visibleForTesting
  static Future<FragmentProgram> Function(String asset)? debugProgramLoader;

  @visibleForTesting
  static void Function(String line)? debugDiagnosticSink;

  @visibleForTesting
  static void debugReset() {
    _cachedProgram = null;
    _loadAttempted = false;
    _sdkProbeAttempted = false;
    _cachedAndroidSdkInt = null;
    _lastLoadError = null;
    _lastReportedRoute = null;
    _sdkProbeInFlight = null;
    _programLoadInFlight = null;
    _lastDiagSignatureByTarget.clear();
    debugAndroidSdkIntOverride = null;
    debugIsShaderFilterSupportedOverride = null;
    debugProgramLoader = null;
    debugDiagnosticSink = null;
    revision.value = 0;
  }

  static int? get androidSdkInt =>
      debugAndroidSdkIntOverride ?? _cachedAndroidSdkInt;

  static bool get isShaderFilterSupported =>
      debugIsShaderFilterSupportedOverride ??
      ImageFilter.isShaderFilterSupported;

  static FragmentProgram? get loadedProgram => _cachedProgram;

  static bool get loadAttempted => _loadAttempted;

  static String? get lastLoadError => _lastLoadError;

  static String? get lastReportedRoute => _lastReportedRoute;

  static void _notifyRevision() {
    revision.value = revision.value + 1;
  }

  /// Pre-warms Android SDK detection and (on Android 13+ with Impeller shader
  /// filter support) eagerly compiles `shaders/liquid_glass.frag` at app launch.
  static Future<void> warmUp() async {
    final int? sdk = await ensureAndroidSdkInt();
    if (sdk != null && sdk >= 33 && isShaderFilterSupported) {
      await ensureProgramLoaded();
    }
  }

  /// Lazily queries Android SDK version once via `com.flumusic.app/media_control`
  /// and notifies [revision] upon completion.
  static Future<int?> ensureAndroidSdkInt() async {
    if (debugAndroidSdkIntOverride != null) {
      return debugAndroidSdkIntOverride;
    }
    if (_sdkProbeAttempted) {
      return _sdkProbeInFlight ?? Future<int?>.value(_cachedAndroidSdkInt);
    }
    _sdkProbeAttempted = true;
    if (kIsWeb || !Platform.isAndroid) {
      return null;
    }
    final Future<int?> probe = _probeAndroidSdkInt();
    _sdkProbeInFlight = probe;
    final int? sdk = await probe;
    _sdkProbeInFlight = null;
    if (sdk != null && sdk >= 33 && isShaderFilterSupported && !_loadAttempted) {
      unawaited(ensureProgramLoaded());
    }
    return sdk;
  }

  static Future<int?> _probeAndroidSdkInt() async {
    try {
      _cachedAndroidSdkInt =
          await _controlChannel.invokeMethod<int>('getAndroidSdkInt');
    } on MissingPluginException {
      _cachedAndroidSdkInt = null;
    } on PlatformException {
      _cachedAndroidSdkInt = null;
    } catch (_) {
      _cachedAndroidSdkInt = null;
    }
    _notifyRevision();
    return _cachedAndroidSdkInt;
  }

  /// Attempts to load `shaders/liquid_glass.frag` safely inside `try/catch`,
  /// returning `null` on any failure so callers fall back silently to
  /// `BackdropFilter`, and notifies [revision] when done.
  static Future<FragmentProgram?> ensureProgramLoaded() async {
    if (_loadAttempted) {
      return _programLoadInFlight ??
          Future<FragmentProgram?>.value(_cachedProgram);
    }
    _loadAttempted = true;
    final Future<FragmentProgram?> load = _loadProgramInternal();
    _programLoadInFlight = load;
    final FragmentProgram? program = await load;
    _programLoadInFlight = null;
    return program;
  }

  static Future<FragmentProgram?> _loadProgramInternal() async {
    try {
      final Future<FragmentProgram> Function(String asset) loader =
          debugProgramLoader ?? FragmentProgram.fromAsset;
      _cachedProgram = await loader(shaderAsset);
      _lastLoadError = null;
    } catch (error) {
      _cachedProgram = null;
      _lastLoadError = error.toString();
    }
    _notifyRevision();
    return _cachedProgram;
  }

  /// Emits a deduplicated diagnostic line for `adb logcat` whenever a target
  /// surface changes route (`SHADER_ACTIVE` vs `FALLBACK_BACKDROP`) or key state.
  static void logRouteDiagnostic({
    required String target,
    required bool shaderAttached,
    required bool isPowerSaveMode,
    required bool disableAnimations,
    required bool highContrast,
    required Size surfaceSize,
    required double dpr,
    required String themePresetName,
    Offset? surfaceOrigin,
    String? runtimeShaderError,
  }) {
    final String route = shaderAttached ? 'SHADER_ACTIVE' : 'FALLBACK_BACKDROP';
    _lastReportedRoute = route;
    if (!_kDiagnosticsEnabled && debugDiagnosticSink == null) {
      return;
    }
    final String err = runtimeShaderError ?? _lastLoadError ?? 'none';
    final String originStr = surfaceOrigin == null
        ? 'unknown'
        : '${surfaceOrigin.dx.toStringAsFixed(0)},${surfaceOrigin.dy.toStringAsFixed(0)}';
    final String signature =
        '$route|$androidSdkInt|$isShaderFilterSupported|${_cachedProgram != null}|$err|'
        '$isPowerSaveMode|$disableAnimations|$highContrast|'
        '${surfaceSize.width.round()}x${surfaceSize.height.round()}|'
        '${dpr.toStringAsFixed(2)}|$themePresetName';
    if (_lastDiagSignatureByTarget[target] == signature) {
      return;
    }
    _lastDiagSignatureByTarget[target] = signature;
    final String line = '[Flumusic][LiquidGlass] '
        'target=$target '
        'route=$route '
        'sdk=$androidSdkInt '
        'shaderFilterSupported=$isShaderFilterSupported '
        'programLoaded=${_cachedProgram != null} '
        'loadError=$err '
        'powerSave=$isPowerSaveMode '
        'disableAnim=$disableAnimations '
        'highContrast=$highContrast '
        'size=${surfaceSize.width.toStringAsFixed(1)}x${surfaceSize.height.toStringAsFixed(1)} '
        'origin=$originStr '
        'dpr=${dpr.toStringAsFixed(2)} '
        'theme=$themePresetName';
    final void Function(String line)? sink = debugDiagnosticSink;
    if (sink != null) {
      sink(line);
    } else {
      debugPrint(line);
    }
  }
}

({ImageFilter filter, bool shaderAttached, String? error})
    _buildGlassBackdropFilter({
  required double sigma,
  required LiquidGlassThemePreset preset,
  required bool applyShaderPrototype,
  required double borderRadius,
  required double tintLevel,
  required double devicePixelRatio,
  Size surfaceSize = Size.zero,
  Offset? surfaceOrigin,
  Color? baseTintColor,
  Color? accentTintColor,
  LiquidGlassTuneOverrides? overrides,
}) {
  // Always use deterministic native Flutter/Impeller Gaussian blur inside
  // BackdropFilter (never ImageFilter.shader, whose subpass coordinate origin
  // shifts vertically by ~50% on Android Impeller and splits MiniPlayer/Dock
  // capsules horizontally). Translucent tint, top/bottom gradient, and
  // Fresnel specular rim are painted uniformly edge-to-edge by
  // `_buildLiquidSurfaceChild` inside the same `ClipRRect`.
  final double effectiveBlurSigma = overrides?.blurSigma != null
      ? sigma.clamp(0.0, 24.0)
      : math.max(sigma, 5.0).clamp(0.0, 24.0);
  final ImageFilter nativeBlur = ImageFilter.blur(
    sigmaX: effectiveBlurSigma,
    sigmaY: effectiveBlurSigma,
    tileMode: TileMode.clamp,
  );
  return (filter: nativeBlur, shaderAttached: false, error: null);
}

/// Resolves the effective [FlumusicVisualStyle] honoring power-save mode,
/// reduced-motion, and high-contrast accessibility settings:
/// - `isPowerSaveMode == true`, `disableAnimations == true`, or
///   `highContrast == true` degrades [FlumusicVisualStyle.liquidGlass] cleanly
///   to [FlumusicVisualStyle.normal].
FlumusicVisualStyle resolveEffectiveVisualStyle(
  FlumusicVisualStyle requested, {
  required bool isPowerSaveMode,
  required bool disableAnimations,
  bool highContrast = false,
}) {
  if (isPowerSaveMode || disableAnimations || highContrast) {
    return FlumusicVisualStyle.normal;
  }
  return requested;
}

/// Two-mode native Flutter Liquid Glass surface container with optional
/// Android 13+ Impeller Liquid Glass v2 fragment shader (`shaders/liquid_glass.frag`).
class GlassSurface extends StatelessWidget {
  const GlassSurface({
    super.key,
    required this.child,
    this.borderRadius = FlumusicRadius.base,
    this.blurSigma = 16.0,
    this.useBlur = true,
    this.variant,
    this.useLiquidBackdrop = false,
    this.enableLiquidGlassShader,
    this.showOuterShadow = false,
    this.isPowerSaveMode = false,
    this.visualStyle,
    this.glassTintLevel,
    this.backgroundColor,
    this.tintColor,
    this.borderColor = FlumusicColors.glassBorder,
    this.borderWidth,
    this.padding,
    this.margin,
    this.tuneOverrides,
  });

  final Widget child;
  final double borderRadius;
  final double blurSigma;
  final bool useBlur;
  final GlassSurfaceVariant? variant;
  final bool useLiquidBackdrop;
  final bool? enableLiquidGlassShader;
  final bool showOuterShadow;
  final bool isPowerSaveMode;
  final FlumusicVisualStyle? visualStyle;
  final double? glassTintLevel;
  final Color? backgroundColor;
  final Color? tintColor;
  final Color borderColor;
  final double? borderWidth;
  final EdgeInsetsGeometry? padding;
  final EdgeInsetsGeometry? margin;
  final LiquidGlassTuneOverrides? tuneOverrides;

  /// Effective semantic variant, falling back to [GlassSurfaceVariant.regular]
  /// when legacy [useLiquidBackdrop] is true or [GlassSurfaceVariant.none]
  /// otherwise.
  GlassSurfaceVariant get resolvedVariant =>
      variant ??
      (useLiquidBackdrop
          ? GlassSurfaceVariant.regular
          : GlassSurfaceVariant.none);

  /// Whether this surface is eligible for the `liquid_glass.frag` v2 shader
  /// (strictly restricted to `MiniPlayer`, bottom dock pill, and the circular
  /// `Search` button unless explicitly overridden).
  bool get isShaderPrototypeTarget {
    final bool? explicit = enableLiquidGlassShader;
    if (explicit != null) {
      return explicit;
    }
    if (key == const ValueKey<String>('app_shell_floating_nav_pill') ||
        key == const ValueKey<String>('app_shell_floating_search_button') ||
        key == const ValueKey<String>('mini_player_glass_surface')) {
      return true;
    }
    return resolvedVariant == GlassSurfaceVariant.regular &&
        showOuterShadow &&
        borderRadius >= 26.0;
  }

  String get _diagnosticTargetTag {
    if (key == const ValueKey<String>('app_shell_floating_nav_pill')) {
      return 'nav_pill';
    }
    if (key == const ValueKey<String>('app_shell_floating_search_button')) {
      return 'search_button';
    }
    if (key == const ValueKey<String>('mini_player_glass_surface') ||
        (resolvedVariant == GlassSurfaceVariant.regular &&
            showOuterShadow &&
            borderRadius >= 26.0)) {
      return 'mini_player';
    }
    return key?.toString() ?? 'glass_surface';
  }

  Widget _wrapMargin(Widget surface) {
    if (margin == null) {
      return surface;
    }
    return Padding(padding: margin!, child: surface);
  }

  Widget _buildNormalSurface(
    BorderRadius resolvedRadius,
    double resolvedBorderWidth,
    LiquidGlassThemePreset preset,
  ) {
    final Color solidBg = backgroundColor != null
        ? backgroundColor!.withValues(alpha: 0.96)
        : preset.normalSurfaceColor.withValues(alpha: 0.96);
    final Color solidBorder = borderColor == FlumusicColors.glassBorder
        ? preset.normalBorderColor
        : borderColor;

    return Container(
      margin: margin,
      padding: padding,
      decoration: BoxDecoration(
        color: solidBg,
        borderRadius: resolvedRadius,
        border: Border.all(
          color: solidBorder,
          width: resolvedBorderWidth.clamp(0.5, 1.0),
        ),
      ),
      child: child,
    );
  }

  Widget _buildContentSurface(
    BorderRadius resolvedRadius,
    LiquidGlassThemePreset preset,
  ) {
    final Color tonalBg = backgroundColor ??
        (preset.isLightTheme
            ? FlumusicLightColors.surfaceContainerLow.withValues(alpha: 0.92)
            : FlumusicColors.surfaceContainerLow.withValues(alpha: 0.82));
    final Color hairline = borderColor == FlumusicColors.glassBorder
        ? (preset.isLightTheme
            ? FlumusicLightColors.outline
            : FlumusicColors.glassSpecular.withValues(alpha: 0.07))
        : borderColor;

    return Container(
      margin: margin,
      padding: padding,
      decoration: BoxDecoration(
        color: tonalBg,
        borderRadius: resolvedRadius,
        border: Border.all(
          color: hairline,
          width: borderWidth ?? 0.5,
        ),
      ),
      child: child,
    );
  }

  Widget _buildLiquidSurfaceChild({
    required BorderRadius resolvedRadius,
    required GlassSurfaceVariant activeVariant,
    required double tintLevel,
    required LiquidGlassThemePreset preset,
    required bool shaderAttached,
    required LiquidGlassTuneOverrides? activeOverrides,
  }) {
    final bool isClear = activeVariant == GlassSurfaceVariant.clear;
    final Widget content =
        padding != null ? Padding(padding: padding!, child: child) : child;

    if (shaderAttached) {
      // In SHADER_ACTIVE mode, tint + vibrancy + directional Fresnel rim are
      // rendered directly inside `liquid_glass.frag` (2-pass GPU pipeline).
      // Keep the keyed CustomPaint as a zero-overdraw no-op for test parity.
      return CustomPaint(
        key: const ValueKey<String>('liquid_glass_optical_rim'),
        foregroundPainter: _LiquidGlassOpticalRimPainter(
          borderRadius: borderRadius,
          tintColor: tintColor,
          borderColor: borderColor,
          strokeWidth: borderWidth ?? 1.15,
          tintLevel: tintLevel,
          variant: activeVariant,
          preset: preset,
          overrides: activeOverrides,
          skipPaint: true,
        ),
        child: content,
      );
    }

    final Color baseColor = backgroundColor ?? preset.tintColor;
    final double targetAlpha = interpolateGlassFillAlpha(
      tintLevel,
      style: FlumusicVisualStyle.liquidGlass,
      variant: activeVariant,
      preset: preset,
      overrides: activeOverrides,
    );
    final Color effectiveFill = baseColor.withValues(alpha: targetAlpha);

    // Keep fallback fill crystalline: single light translucent tint without
    // extra milky white or gray stacked alpha blends.
    final Color topTint = tintColor != null
        ? Color.alphaBlend(
            tintColor!.withValues(
              alpha: preset.isLightTheme
                  ? (isClear ? 0.05 : 0.04)
                  : (isClear ? 0.07 : 0.06),
            ),
            effectiveFill,
          )
        : effectiveFill;
    final Color bottomTint = preset.isLightTheme
        ? effectiveFill
        : Color.alphaBlend(
            preset.tintColor.withValues(
              alpha: isClear ? 0.02 : 0.03 * tintLevel + 0.01,
            ),
            effectiveFill,
          );

    return CustomPaint(
      key: const ValueKey<String>('liquid_glass_optical_rim'),
      foregroundPainter: _LiquidGlassOpticalRimPainter(
        borderRadius: borderRadius,
        tintColor: tintColor,
        borderColor: borderColor,
        strokeWidth: borderWidth ?? 1.15,
        tintLevel: tintLevel,
        variant: activeVariant,
        preset: preset,
        overrides: activeOverrides,
        skipPaint: false,
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: resolvedRadius,
          gradient: LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: <Color>[topTint, bottomTint],
          ),
        ),
        child: content,
      ),
    );
  }

  Widget _buildLiquidGlass(
    BuildContext context,
    BorderRadius resolvedRadius, {
    required GlassSurfaceVariant activeVariant,
    required double tintLevel,
    required bool disableAnimations,
    required bool highContrast,
    required LiquidGlassThemePreset preset,
    required LiquidGlassTuneOverrides? activeOverrides,
  }) {
    final bool isClear = activeVariant == GlassSurfaceVariant.clear;
    final double sigma = interpolateGlassBlurSigma(
      tintLevel,
      style: FlumusicVisualStyle.liquidGlass,
      variant: activeVariant,
      preset: preset,
      overrides: activeOverrides,
    );
    final double dpr = MediaQuery.maybeDevicePixelRatioOf(context) ?? 1.0;

    Widget buildBackdropBody(
      BuildContext innerContext,
      Offset? globalOrigin,
      void Function(Size size)? onMeasuredSize,
    ) {
      final bool wantsShader = isShaderPrototypeTarget &&
          shouldUseLiquidGlassShader(
            androidSdkInt: LiquidGlassShaderSupport.androidSdkInt,
            isShaderFilterSupported:
                LiquidGlassShaderSupport.isShaderFilterSupported,
            isPowerSaveMode: isPowerSaveMode,
            disableAnimations: disableAnimations,
            highContrast: highContrast,
            style: FlumusicVisualStyle.liquidGlass,
            variant: activeVariant,
          );

      if (wantsShader && !LiquidGlassShaderSupport.loadAttempted) {
        unawaited(LiquidGlassShaderSupport.ensureProgramLoaded());
      } else if (isShaderPrototypeTarget &&
          LiquidGlassShaderSupport.androidSdkInt == null &&
          !isPowerSaveMode &&
          !disableAnimations &&
          !highContrast) {
        unawaited(LiquidGlassShaderSupport.ensureAndroidSdkInt());
      }

      if (!isShaderPrototypeTarget) {
        final ({ImageFilter filter, bool shaderAttached, String? error})
            resolved = _buildGlassBackdropFilter(
          sigma: sigma,
          preset: preset,
          applyShaderPrototype: false,
          borderRadius: borderRadius,
          tintLevel: tintLevel,
          devicePixelRatio: dpr,
          baseTintColor: backgroundColor,
          accentTintColor: tintColor,
          overrides: activeOverrides,
        );
        return BackdropFilter(
          filter: resolved.filter,
          child: _buildLiquidSurfaceChild(
            resolvedRadius: resolvedRadius,
            activeVariant: activeVariant,
            tintLevel: tintLevel,
            preset: preset,
            shaderAttached: false,
            activeOverrides: activeOverrides,
          ),
        );
      }

      return LayoutBuilder(
        builder: (BuildContext layoutContext, BoxConstraints constraints) {
          final Size size = constraints.hasBoundedWidth &&
                  constraints.hasBoundedHeight
              ? Size(constraints.maxWidth, constraints.maxHeight)
              : Size.zero;
          if (onMeasuredSize != null && !size.isEmpty) {
            onMeasuredSize(size);
          }
          final bool canAttachShader =
              wantsShader && LiquidGlassShaderSupport.loadedProgram != null;
          final ({ImageFilter filter, bool shaderAttached, String? error})
              resolved = _buildGlassBackdropFilter(
            sigma: sigma,
            preset: preset,
            applyShaderPrototype: canAttachShader,
            borderRadius: borderRadius,
            tintLevel: tintLevel,
            devicePixelRatio: dpr,
            surfaceSize: size,
            surfaceOrigin: globalOrigin,
            baseTintColor: backgroundColor,
            accentTintColor: tintColor,
            overrides: activeOverrides,
          );

          LiquidGlassShaderSupport.logRouteDiagnostic(
            target: _diagnosticTargetTag,
            shaderAttached: resolved.shaderAttached,
            isPowerSaveMode: isPowerSaveMode,
            disableAnimations: disableAnimations,
            highContrast: highContrast,
            surfaceSize: size,
            surfaceOrigin: globalOrigin,
            dpr: dpr,
            themePresetName: preset.name,
            runtimeShaderError: resolved.error,
          );

          return BackdropFilter(
            filter: resolved.filter,
            child: _buildLiquidSurfaceChild(
              resolvedRadius: resolvedRadius,
              activeVariant: activeVariant,
              tintLevel: tintLevel,
              preset: preset,
              shaderAttached: resolved.shaderAttached,
              activeOverrides: activeOverrides,
            ),
          );
        },
      );
    }

    Widget surface = ClipRRect(
      key: const ValueKey<String>('liquid_glass_backdrop_clip'),
      borderRadius: resolvedRadius,
      child: isShaderPrototypeTarget
          ? _ShaderTargetOriginTracker(
              themePresetName: preset.name,
              builder: (
                BuildContext ctx,
                Offset? origin,
                void Function(Size size) onMeasuredSize,
              ) {
                return ValueListenableBuilder<int>(
                  valueListenable: LiquidGlassShaderSupport.revision,
                  builder: (BuildContext innerCtx, int _, Widget? __) =>
                      buildBackdropBody(innerCtx, origin, onMeasuredSize),
                );
              },
            )
          : buildBackdropBody(context, null, null),
    );

    if (showOuterShadow) {
      surface = CustomPaint(
        key: const ValueKey<String>('liquid_glass_clipped_shadow'),
        painter: _ClippedOuterShadowPainter(
          borderRadius: borderRadius,
          isClear: isClear,
          preset: preset,
        ),
        child: surface,
      );
    }

    return _wrapMargin(surface);
  }

  Widget _buildWithOverrides(
    BuildContext context,
    LiquidGlassTuneOverrides? activeOverrides,
  ) {
    final double effectiveSigma = blurSigma.clamp(0.0, 16.0);
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool highContrast =
        MediaQuery.maybeHighContrastOf(context) ?? false;
    final bool useLegacyBlur = useBlur &&
        !isPowerSaveMode &&
        !disableAnimations &&
        !highContrast &&
        effectiveSigma > 0.0;
    final BorderRadius resolvedRadius = BorderRadius.circular(borderRadius);
    final FlumusicVisualStyle requestedStyle =
        visualStyle ?? FlumusicVisualStyleScope.of(context);
    final double resolvedTintLevel =
        (glassTintLevel ?? FlumusicVisualStyleScope.glassTintLevelOf(context))
            .clamp(0.0, 1.0);
    final AppThemeMode themeMode = FlumusicVisualStyleScope.themeModeOf(context);
    final Brightness platformBrightness =
        MediaQuery.maybePlatformBrightnessOf(context) ?? Brightness.dark;
    final LiquidGlassThemePreset preset = FlumusicGlassPresets.resolve(
      themeMode: themeMode,
      brightness: platformBrightness,
    );

    if (!useLegacyBlur) {
      final FlumusicVisualStyle effectiveStyle = resolveEffectiveVisualStyle(
        requestedStyle,
        isPowerSaveMode: isPowerSaveMode,
        disableAnimations: disableAnimations,
        highContrast: highContrast,
      );
      final GlassSurfaceVariant activeVariant = resolvedVariant;

      if (effectiveStyle == FlumusicVisualStyle.normal) {
        return _buildNormalSurface(resolvedRadius, borderWidth ?? 0.6, preset);
      }

      if (activeVariant == GlassSurfaceVariant.none) {
        return _buildContentSurface(resolvedRadius, preset);
      }

      return _buildLiquidGlass(
        context,
        resolvedRadius,
        activeVariant: activeVariant,
        tintLevel: resolvedTintLevel,
        disableAnimations: disableAnimations,
        highContrast: highContrast,
        preset: preset,
        activeOverrides: activeOverrides,
      );
    }

    Widget surface = ClipRRect(
      borderRadius: resolvedRadius,
      child: BackdropFilter(
        filter: ImageFilter.blur(
          sigmaX: effectiveSigma,
          sigmaY: effectiveSigma,
        ),
        child: Container(
          padding: padding,
          decoration: BoxDecoration(
            color: backgroundColor ??
                FlumusicColors.surfaceContainerLow.withValues(alpha: 0.65),
            borderRadius: resolvedRadius,
            border: Border.all(
              color: borderColor,
              width: borderWidth ?? 1.0,
            ),
          ),
          child: child,
        ),
      ),
    );

    return _wrapMargin(surface);
  }

  @override
  Widget build(BuildContext context) {
    if (tuneOverrides == null &&
        LiquidGlassDebugTuner.isEnabled &&
        !useBlur &&
        resolvedVariant != GlassSurfaceVariant.none) {
      return ValueListenableBuilder<LiquidGlassTuneOverrides?>(
        valueListenable: LiquidGlassDebugTuner.overrides,
        builder: (
          BuildContext innerContext,
          LiquidGlassTuneOverrides? liveOverrides,
          _,
        ) {
          return _buildWithOverrides(innerContext, liveOverrides);
        },
      );
    }
    return _buildWithOverrides(context, tuneOverrides);
  }
}

/// Measures the global top-left origin of a shader target after layout and
/// whenever viewport metrics, theme/brightness, route visibility (`didPopNext`),
/// or the target widget's own size changes — never on unrelated parent rebuilds
/// (such as typing in Search) — so `liquid_glass.frag` reconciles `uOriginPx`
/// cleanly without horizontal cuts after switching themes or returning to Home.
class _ShaderTargetOriginTracker extends StatefulWidget {
  const _ShaderTargetOriginTracker({
    required this.themePresetName,
    required this.builder,
  });

  final String themePresetName;
  final Widget Function(
    BuildContext context,
    Offset? origin,
    void Function(Size size) onMeasuredSize,
  ) builder;

  @override
  State<_ShaderTargetOriginTracker> createState() =>
      _ShaderTargetOriginTrackerState();
}

class _ShaderTargetOriginTrackerState
    extends State<_ShaderTargetOriginTracker> with WidgetsBindingObserver {
  Offset? _origin;
  Size? _lastMediaSize;
  EdgeInsets? _lastMediaPadding;
  Brightness? _lastPlatformBrightness;
  AppThemeMode? _lastThemeMode;
  bool? _lastRouteIsCurrent;
  Size? _lastWidgetSize;
  bool _measurementScheduled = false;
  bool _forceShaderRebindOnMeasure = false;

  void _scheduleMeasure({bool forceRebind = false}) {
    if (forceRebind) {
      _forceShaderRebindOnMeasure = true;
    }
    if (_measurementScheduled) return;
    _measurementScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _measurementScheduled = false;
      final bool needsRebind = _forceShaderRebindOnMeasure;
      _forceShaderRebindOnMeasure = false;
      if (!mounted) return;
      final RenderObject? ro = context.findRenderObject();
      if (ro is! RenderBox || !ro.hasSize || !ro.attached) return;
      final Offset next = ro.localToGlobal(Offset.zero);
      if (!next.dx.isFinite || !next.dy.isFinite) return;
      final bool moved = _origin == null || (next - _origin!).distance > 0.5;
      if (moved || needsRebind) {
        setState(() {
          _origin = next;
        });
      }
    });
  }

  void _handleLayoutSize(Size size) {
    if (_lastWidgetSize == size) return;
    _lastWidgetSize = size;
    _scheduleMeasure();
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _scheduleMeasure();
  }

  @override
  void didUpdateWidget(covariant _ShaderTargetOriginTracker oldWidget) {
    super.didUpdateWidget(oldWidget);
    // Single clean re-measurement & uniform rebind ONLY when theme preset changes.
    if (oldWidget.themePresetName != widget.themePresetName) {
      _scheduleMeasure(forceRebind: true);
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final Size? nextSize = MediaQuery.maybeSizeOf(context);
    final EdgeInsets? nextPadding = MediaQuery.maybePaddingOf(context);
    final Brightness? nextPlatformBrightness =
        MediaQuery.maybePlatformBrightnessOf(context);
    final AppThemeMode nextThemeMode =
        FlumusicVisualStyleScope.themeModeOf(context);
    final bool? nextRouteIsCurrent = ModalRoute.of(context)?.isCurrent;

    final bool themeOrBrightnessChanged =
        (_lastThemeMode != null && nextThemeMode != _lastThemeMode) ||
            (_lastPlatformBrightness != null &&
                nextPlatformBrightness != _lastPlatformBrightness);
    final bool routeBecameCurrent =
        _lastRouteIsCurrent == false && nextRouteIsCurrent == true;
    final bool metricsChanged = _origin == null ||
        nextSize != _lastMediaSize ||
        nextPadding != _lastMediaPadding;

    _lastMediaSize = nextSize;
    _lastMediaPadding = nextPadding;
    _lastPlatformBrightness = nextPlatformBrightness;
    _lastThemeMode = nextThemeMode;
    _lastRouteIsCurrent = nextRouteIsCurrent;

    if (themeOrBrightnessChanged || routeBecameCurrent) {
      _scheduleMeasure(forceRebind: true);
    } else if (metricsChanged) {
      _scheduleMeasure();
    }
  }

  @override
  void didChangeMetrics() {
    // Only re-measure on actual viewport/orientation metric changes, never on
    // unrelated parent rebuilds (e.g. typing in Search or loading list results).
    _scheduleMeasure();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return widget.builder(context, _origin, _handleLayoutSize);
  }
}

/// Paints a dual-layer outer shadow (contact + ambient) clipped strictly
/// **outside** the glass rounded rectangle via `PathFillType.evenOdd` so the
/// translucent interior never gets muddied by its own shadow.
class _ClippedOuterShadowPainter extends CustomPainter {
  const _ClippedOuterShadowPainter({
    required this.borderRadius,
    required this.isClear,
    required this.preset,
  });

  final double borderRadius;
  final bool isClear;
  final LiquidGlassThemePreset preset;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) {
      return;
    }

    final Rect rect = Offset.zero & size;
    final double maxRadius = (size.shortestSide * 0.5).clamp(0.0, 9999.0);
    final double clampedRadius = borderRadius.clamp(0.0, maxRadius);
    final RRect innerRRect = RRect.fromRectAndRadius(
      rect,
      Radius.circular(clampedRadius),
    );

    final Path exteriorClip = Path()
      ..fillType = PathFillType.evenOdd
      ..addRect(rect.inflate(48.0))
      ..addRRect(innerRRect);

    final double clearScale = isClear ? 0.80 : 1.0;

    canvas.save();
    canvas.clipPath(exteriorClip);

    // 1. Soft ambient lift shadow.
    final Paint ambientPaint = Paint()
      ..color = FlumusicColors.shadowBase.withValues(
        alpha: preset.ambientShadowAlpha * clearScale,
      )
      ..maskFilter = MaskFilter.blur(
        BlurStyle.normal,
        preset.ambientShadowBlur,
      );
    canvas.drawRRect(
      innerRRect.shift(Offset(0.0, preset.ambientShadowOffsetY)),
      ambientPaint,
    );

    // 2. Crisp contact shadow immediately under the glass edge.
    final Paint contactPaint = Paint()
      ..color = FlumusicColors.shadowBase.withValues(
        alpha: preset.contactShadowAlpha * clearScale,
      )
      ..maskFilter = MaskFilter.blur(
        BlurStyle.normal,
        preset.contactShadowBlur,
      );
    canvas.drawRRect(innerRRect.shift(const Offset(0.0, 1.0)), contactPaint);

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _ClippedOuterShadowPainter oldDelegate) {
    return oldDelegate.borderRadius != borderRadius ||
        oldDelegate.isClear != isClear ||
        oldDelegate.preset != preset;
  }
}

/// Paints strictly perimeter-bound vitreous optics for fallback Liquid Glass
/// surfaces (Android 10–12, Skia fallback, or `clear` variant) in a single
/// lightweight pass — zero milky interior washes so icons (like Search) and
/// underlying album artwork stay crisp and vivid.
/// When [skipPaint] is `true` (active GLSL shader path), returns immediately.
class _LiquidGlassOpticalRimPainter extends CustomPainter {
  const _LiquidGlassOpticalRimPainter({
    required this.borderRadius,
    required this.tintColor,
    required this.borderColor,
    required this.strokeWidth,
    required this.tintLevel,
    required this.variant,
    required this.preset,
    required this.skipPaint,
    this.overrides,
  });

  final double borderRadius;
  final Color? tintColor;
  final Color borderColor;
  final double strokeWidth;
  final double tintLevel;
  final GlassSurfaceVariant variant;
  final LiquidGlassThemePreset preset;
  final LiquidGlassTuneOverrides? overrides;
  final bool skipPaint;

  @override
  void paint(Canvas canvas, Size size) {
    if (skipPaint || size.isEmpty) {
      return;
    }

    final Rect rect = Offset.zero & size;
    final double maxRadius = (size.shortestSide * 0.5).clamp(0.0, 9999.0);
    final double clampedRadius = borderRadius.clamp(0.0, maxRadius);
    final RRect outerRRect = RRect.fromRectAndRadius(
      rect,
      Radius.circular(clampedRadius),
    );
    final bool isClear = variant == GlassSurfaceVariant.clear;
    final double clarityFactor = 1.0 - tintLevel.clamp(0.0, 1.0) * 0.35;
    final bool isLight = preset.isLightTheme;
    final double effectiveRimIntensity =
        (overrides?.rimIntensity ?? preset.rimIntensity).clamp(0.0, 1.4);
    final double mirrorReflectivity =
        (overrides?.mirrorReflectivity ?? preset.mirrorReflectivity)
            .clamp(0.0, 1.5);
    final double bevelDp =
        (overrides?.bevelWidthDp ?? preset.bevelWidthDp).clamp(4.0, 28.0);

    canvas.save();
    canvas.clipRRect(outerRRect);

    // 0. Curved top specular sheen (upper 32% of the capsule) for 3D liquid-drop volume.
    final double topSheenAlpha =
        ((isLight ? 0.38 : 0.14) * (0.85 + 0.15 * clarityFactor))
            .clamp(0.0, 0.42);
    final Paint topSheenPaint = Paint()
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        stops: const <double>[0.0, 0.32, 1.0],
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(alpha: topSheenAlpha),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
        ],
      ).createShader(rect);
    canvas.drawRect(rect, topSheenPaint);

    // 0b. Subtle diagonal specular sweep (fine mirror glint).
    if (mirrorReflectivity > 0.01) {
      final double glintAlpha =
          ((isLight ? 0.08 : 0.055) * mirrorReflectivity * clarityFactor)
              .clamp(0.0, 0.14);
      final Paint glintPaint = Paint()
        ..shader = LinearGradient(
          begin: const Alignment(-1.0, -1.0),
          end: const Alignment(0.75, 1.0),
          stops: const <double>[0.0, 0.24, 0.34, 0.44, 1.0],
          colors: <Color>[
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: glintAlpha),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
          ],
        ).createShader(rect);
      canvas.drawRect(rect, glintPaint);
    }

    // 1. Perimeter-only inner refractive bevel ring (keeps interior transparent).
    final double innerRingStroke = (bevelDp * 0.22).clamp(2.0, 4.0);
    final double innerRingInset = innerRingStroke * 0.5 + 0.8;
    if (size.width > innerRingInset * 3.0 &&
        size.height > innerRingInset * 3.0) {
      final Color bevelTint = tintColor != null
          ? Color.lerp(FlumusicColors.glassSpecular, tintColor!, 0.22)!
          : FlumusicColors.glassSpecular;
      final double innerCaustic =
          (preset.innerCausticAlpha *
                  (isClear ? 1.15 : 1.0) *
                  (0.60 + 0.40 * mirrorReflectivity) *
                  clarityFactor)
              .clamp(0.0, 0.26);
      final Paint innerBevelPaint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = innerRingStroke
        ..shader = LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          stops: const <double>[0.0, 0.28, 0.50, 0.74, 1.0],
          colors: <Color>[
            bevelTint.withValues(alpha: innerCaustic),
            bevelTint.withValues(alpha: innerCaustic * 0.18),
            bevelTint.withValues(alpha: 0.0),
            bevelTint.withValues(alpha: innerCaustic * 0.14),
            bevelTint.withValues(alpha: innerCaustic * 0.52),
          ],
        ).createShader(rect);
      canvas.drawRRect(outerRRect.deflate(innerRingInset), innerBevelPaint);
    }

    // 2. Crisp Fresnel specular rim (1.0–1.25 px):
    //    bright white along the top edge & corners (~0.48 Dark, ~0.85 Light),
    //    near-invisible along the mid-sides, subtle bounce on the bottom edge
    //    (~0.18 Dark, ~0.35 Light).
    final double clampedStroke = strokeWidth.clamp(1.0, 1.25);
    final RRect strokeRRect = outerRRect.deflate(clampedStroke * 0.5);

    if (isLight) {
      final Paint darkHairline = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 0.55
        ..color = const Color(0xFF6B7280).withValues(alpha: 0.14);
      canvas.drawRRect(strokeRRect, darkHairline);
    }

    final double rimScale = (effectiveRimIntensity / preset.rimIntensity).clamp(0.4, 1.4);
    final double topRimAlpha =
        ((isLight ? 0.85 : 0.48) * rimScale * (isClear ? 1.05 : 1.0))
            .clamp(0.0, 0.94);
    final double midSideAlpha =
        ((isLight ? 0.08 : 0.04) * rimScale).clamp(0.0, 0.14);
    final double bottomRimAlpha =
        ((isLight ? 0.35 : 0.18) * rimScale).clamp(0.0, 0.45);

    final Paint verticalFresnelRim = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = clampedStroke
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        stops: const <double>[0.0, 0.24, 0.50, 0.78, 1.0],
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(alpha: topRimAlpha),
          FlumusicColors.glassSpecular.withValues(alpha: topRimAlpha * 0.28),
          FlumusicColors.glassSpecular.withValues(alpha: midSideAlpha),
          FlumusicColors.glassSpecular.withValues(alpha: bottomRimAlpha * 0.35),
          FlumusicColors.glassSpecular.withValues(alpha: bottomRimAlpha),
        ],
      ).createShader(rect);
    canvas.drawRRect(strokeRRect, verticalFresnelRim);

    // Subtle angular corner glint along top-left and bottom-right curves.
    final Paint cornerSpecularRim = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = clampedStroke
      ..shader = LinearGradient(
        begin: Alignment.topLeft,
        end: Alignment.bottomRight,
        stops: const <double>[0.0, 0.22, 0.50, 0.78, 1.0],
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(alpha: topRimAlpha * 0.42),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
          FlumusicColors.glassSpecular.withValues(alpha: bottomRimAlpha * 0.38),
        ],
      ).createShader(rect);
    canvas.drawRRect(strokeRRect, cornerSpecularRim);

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _LiquidGlassOpticalRimPainter oldDelegate) {
    return oldDelegate.borderRadius != borderRadius ||
        oldDelegate.tintColor != tintColor ||
        oldDelegate.borderColor != borderColor ||
        oldDelegate.strokeWidth != strokeWidth ||
        oldDelegate.tintLevel != tintLevel ||
        oldDelegate.variant != variant ||
        oldDelegate.preset != preset ||
        oldDelegate.overrides != overrides ||
        oldDelegate.skipPaint != skipPaint;
  }
}
