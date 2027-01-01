import 'dart:async';
import 'dart:io' show Platform;
import 'dart:ui';

import 'package:flutter/foundation.dart' show kIsWeb, visibleForTesting;
import 'package:flutter/services.dart' show MethodChannel, MissingPluginException, PlatformException;
import 'package:flutter/widgets.dart';

import '../state/visual_preferences_service.dart';
import '../theme/flumusic_tokens.dart';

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

/// Luminance-preserving saturation boost (~1.60x) used in Ultra Liquid Glass
/// (`ImageFilter.compose(outer: ColorFilter.matrix, inner: ImageFilter.blur)`),
/// keeping artwork colors vivid through the translucent glass.
const List<double> kLiquidGlassSaturationMatrix = <double>[
  1.42060, -0.35220, -0.06840, 0.0, 2.0,
  -0.17940, 1.24780, -0.06840, 0.0, 2.0,
  -0.17940, -0.35220, 1.53160, 0.0, 4.0,
  0.0, 0.0, 0.0, 1.0, 0.0,
];

/// Computes the top-edge specular sheen alpha for floating glass surfaces:
/// `0.08` at `0.0` (**Clear**) scaling softly down by `1.0 - tintLevel * 0.4`
/// to `0.048` at `1.0` (**Tinted**).
double computeGlassUpperSheenAlpha(double tintLevel) {
  final double t = tintLevel.clamp(0.0, 1.0);
  return 0.08 * (1.0 - t * 0.4);
}

/// Interpolates floating glass backdrop blur sigma linearly between
/// `0.0` (**Clear**: airy `5–7` sigma) and `1.0` (**Tinted**: richer `12–16`
/// sigma) for [FlumusicVisualStyle.liquidGlass]. Returns `0.0` in
/// [FlumusicVisualStyle.normal] or on content surfaces ([GlassSurfaceVariant.none]).
double interpolateGlassBlurSigma(
  double tintLevel, {
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  if (style == FlumusicVisualStyle.normal ||
      variant == GlassSurfaceVariant.none) {
    return 0.0;
  }
  if (variant == GlassSurfaceVariant.clear) {
    return lerpDouble(5.0, 12.0, t)!;
  }
  return lerpDouble(7.0, 16.0, t)!;
}

/// Interpolates dark smoked fill alpha linearly between `0.0` (**Clear**) and
/// `1.0` (**Tinted**) for floating Liquid Glass chrome, preserving text/icon
/// legibility over bright album art while staying opaque in [FlumusicVisualStyle.normal].
double interpolateGlassFillAlpha(
  double tintLevel, {
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  if (style == FlumusicVisualStyle.normal) {
    return 0.96;
  }
  if (variant == GlassSurfaceVariant.none) {
    return 0.82;
  }
  return variant == GlassSurfaceVariant.clear
      ? lerpDouble(0.14, 0.54, t)!
      : lerpDouble(0.18, 0.64, t)!;
}

/// Strict capability gate for the experimental `liquid_glass.frag` shader:
/// enables the shader ONLY on Android 13+ (`SDK >= 33`) when Impeller/Skia
/// reports `ImageFilter.isShaderFilterSupported`, power-save and reduced-motion
/// are off, visual style is `liquidGlass`, and the surface is primary floating
/// chrome ([GlassSurfaceVariant.regular]).
bool shouldUseLiquidGlassShader({
  required int? androidSdkInt,
  required bool isShaderFilterSupported,
  required bool isPowerSaveMode,
  required bool disableAnimations,
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
}) {
  return androidSdkInt != null &&
      androidSdkInt >= 33 &&
      isShaderFilterSupported &&
      !isPowerSaveMode &&
      !disableAnimations &&
      style == FlumusicVisualStyle.liquidGlass &&
      variant == GlassSurfaceVariant.regular;
}

/// Manages lazy, fault-tolerant loading of `shaders/liquid_glass.frag` and
/// Android SDK probing so unsupported GPUs or Android 10–12 silently fall back
/// to the standard `BackdropFilter`.
abstract final class LiquidGlassShaderSupport {
  static const String shaderAsset = 'shaders/liquid_glass.frag';
  static const MethodChannel _controlChannel =
      MethodChannel('com.flumusic.app/media_control');

  static FragmentProgram? _cachedProgram;
  static bool _loadAttempted = false;
  static bool _sdkProbeAttempted = false;
  static int? _cachedAndroidSdkInt;

  @visibleForTesting
  static int? debugAndroidSdkIntOverride;

  @visibleForTesting
  static bool? debugIsShaderFilterSupportedOverride;

  @visibleForTesting
  static Future<FragmentProgram> Function(String asset)? debugProgramLoader;

  @visibleForTesting
  static void debugReset() {
    _cachedProgram = null;
    _loadAttempted = false;
    _sdkProbeAttempted = false;
    _cachedAndroidSdkInt = null;
    debugAndroidSdkIntOverride = null;
    debugIsShaderFilterSupportedOverride = null;
    debugProgramLoader = null;
  }

  static int? get androidSdkInt =>
      debugAndroidSdkIntOverride ?? _cachedAndroidSdkInt;

  static bool get isShaderFilterSupported =>
      debugIsShaderFilterSupportedOverride ??
      ImageFilter.isShaderFilterSupported;

  static FragmentProgram? get loadedProgram => _cachedProgram;

  static bool get loadAttempted => _loadAttempted;

  /// Lazily queries Android SDK version once via `com.flumusic.app/media_control`.
  static Future<int?> ensureAndroidSdkInt() async {
    if (debugAndroidSdkIntOverride != null) {
      return debugAndroidSdkIntOverride;
    }
    if (_sdkProbeAttempted) {
      return _cachedAndroidSdkInt;
    }
    _sdkProbeAttempted = true;
    if (kIsWeb || !Platform.isAndroid) {
      return null;
    }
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
    return _cachedAndroidSdkInt;
  }

  /// Attempts to load `shaders/liquid_glass.frag` safely inside `try/catch`,
  /// returning `null` on any failure so callers fall back silently to `BackdropFilter`.
  static Future<FragmentProgram?> ensureProgramLoaded() async {
    if (_loadAttempted) {
      return _cachedProgram;
    }
    _loadAttempted = true;
    try {
      final Future<FragmentProgram> Function(String asset) loader =
          debugProgramLoader ?? FragmentProgram.fromAsset;
      _cachedProgram = await loader(shaderAsset);
    } catch (_) {
      _cachedProgram = null;
    }
    return _cachedProgram;
  }
}

ImageFilter _buildGlassBackdropFilter({
  required double sigma,
  required bool withSaturation,
  required bool applyShaderPrototype,
  required double borderRadius,
  required double tintLevel,
  Size? surfaceSize,
}) {
  final ImageFilter blur = ImageFilter.blur(
    sigmaX: sigma,
    sigmaY: sigma,
    tileMode: TileMode.clamp,
  );
  final ImageFilter saturated = withSaturation
      ? ImageFilter.compose(
          outer: const ColorFilter.matrix(kLiquidGlassSaturationMatrix),
          inner: blur,
        )
      : blur;

  if (!applyShaderPrototype) {
    return saturated;
  }

  final FragmentProgram? program = LiquidGlassShaderSupport.loadedProgram;
  if (program == null ||
      surfaceSize == null ||
      surfaceSize.width <= 0.0 ||
      surfaceSize.height <= 0.0) {
    return saturated;
  }

  try {
    final FragmentShader shader = program.fragmentShader();
    shader.setFloat(0, surfaceSize.width);
    shader.setFloat(1, surfaceSize.height);
    shader.setFloat(2, borderRadius);
    shader.setFloat(3, 0.35 + (1.0 - tintLevel) * 0.45);
    return ImageFilter.compose(
      outer: ImageFilter.shader(shader),
      inner: saturated,
    );
  } catch (_) {
    return saturated;
  }
}

/// Resolves the effective [FlumusicVisualStyle] honoring power-save mode and
/// reduced-motion accessibility settings:
/// - `isPowerSaveMode == true` or `disableAnimations == true` degrades
///   [FlumusicVisualStyle.liquidGlass] cleanly to [FlumusicVisualStyle.normal].
FlumusicVisualStyle resolveEffectiveVisualStyle(
  FlumusicVisualStyle requested, {
  required bool isPowerSaveMode,
  required bool disableAnimations,
}) {
  if (isPowerSaveMode || disableAnimations) {
    return FlumusicVisualStyle.normal;
  }
  return requested;
}

/// Two-mode native Flutter Liquid Glass surface container (zero GLSL
/// `sampler2D`, zero `PlatformView`, coordinate-safe on OpenGL ES & Vulkan):
///
/// 1. **[FlumusicVisualStyle.liquidGlass]**:
///    - [GlassSurfaceVariant.regular] (`MiniPlayer`, dock, modal sheets) &
///      [GlassSurfaceVariant.clear] (media switcher pill): `RepaintBoundary` +
///      `ClipRRect` + `BackdropFilter` (luminance-preserving saturation +
///      calibrated blur), internal convex lens glow, 45° diagonal specular rim,
///      and exterior-only clipped outer shadow.
///    - [GlassSurfaceVariant.none] (content layer): clean tonal surface, zero
///      `BackdropFilter`, zero specular rim painter.
/// 2. **[FlumusicVisualStyle.normal]**:
///    - Zero `BackdropFilter`, zero specular rim `CustomPainter`, ultra-clean
///      opaque dark surface.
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

  /// Effective semantic variant, falling back to [GlassSurfaceVariant.regular]
  /// when legacy [useLiquidBackdrop] is true or [GlassSurfaceVariant.none]
  /// otherwise.
  GlassSurfaceVariant get resolvedVariant =>
      variant ??
      (useLiquidBackdrop
          ? GlassSurfaceVariant.regular
          : GlassSurfaceVariant.none);

  /// Whether this surface is eligible for the optional `liquid_glass.frag`
  /// prototype shader (restricted to `MiniPlayer`, bottom dock pill, and the
  /// circular `Search` button unless explicitly overridden).
  bool get isShaderPrototypeTarget {
    final bool? explicit = enableLiquidGlassShader;
    if (explicit != null) {
      return explicit;
    }
    if (key == const ValueKey<String>('app_shell_floating_nav_pill') ||
        key == const ValueKey<String>('app_shell_floating_search_button')) {
      return true;
    }
    return resolvedVariant == GlassSurfaceVariant.regular &&
        showOuterShadow &&
        borderRadius >= 26.0;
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
  ) {
    final Color solidBg = backgroundColor != null
        ? backgroundColor!.withValues(alpha: 0.96)
        : FlumusicColors.surfaceContainer.withValues(alpha: 0.96);
    final Color solidBorder = borderColor == FlumusicColors.glassBorder
        ? FlumusicColors.glassSpecular.withValues(alpha: 0.08)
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

  Widget _buildContentSurface(BorderRadius resolvedRadius) {
    final Color tonalBg = backgroundColor ??
        FlumusicColors.surfaceContainerLow.withValues(alpha: 0.82);
    final Color hairline = borderColor == FlumusicColors.glassBorder
        ? FlumusicColors.glassSpecular.withValues(alpha: 0.07)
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

  Widget _buildLiquidGlass(
    BorderRadius resolvedRadius, {
    required GlassSurfaceVariant activeVariant,
    required double tintLevel,
    required bool disableAnimations,
  }) {
    final bool isClear = activeVariant == GlassSurfaceVariant.clear;
    final Color baseColor = backgroundColor ?? FlumusicColors.obsidian;
    final double targetAlpha = interpolateGlassFillAlpha(
      tintLevel,
      style: FlumusicVisualStyle.liquidGlass,
      variant: activeVariant,
    );
    final Color effectiveFill = baseColor.withValues(alpha: targetAlpha);
    final double sigma = interpolateGlassBlurSigma(
      tintLevel,
      style: FlumusicVisualStyle.liquidGlass,
      variant: activeVariant,
    );
    final bool wantsShader = isShaderPrototypeTarget &&
        shouldUseLiquidGlassShader(
          androidSdkInt: LiquidGlassShaderSupport.androidSdkInt,
          isShaderFilterSupported:
              LiquidGlassShaderSupport.isShaderFilterSupported,
          isPowerSaveMode: isPowerSaveMode,
          disableAnimations: disableAnimations,
          style: FlumusicVisualStyle.liquidGlass,
          variant: activeVariant,
        );
    if (wantsShader && !LiquidGlassShaderSupport.loadAttempted) {
      unawaited(LiquidGlassShaderSupport.ensureProgramLoaded());
    } else if (isShaderPrototypeTarget &&
        LiquidGlassShaderSupport.androidSdkInt == null &&
        !isPowerSaveMode &&
        !disableAnimations) {
      unawaited(LiquidGlassShaderSupport.ensureAndroidSdkInt());
    }

    final Widget content =
        padding != null ? Padding(padding: padding!, child: child) : child;

    final Widget painted = CustomPaint(
      key: const ValueKey<String>('liquid_glass_optical_rim'),
      foregroundPainter: _LiquidGlassOpticalRimPainter(
        borderRadius: borderRadius,
        tintColor: tintColor,
        borderColor: borderColor,
        strokeWidth: borderWidth ?? 0.8,
        tintLevel: tintLevel,
        variant: activeVariant,
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: resolvedRadius,
          gradient: LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: <Color>[
              tintColor != null
                  ? Color.alphaBlend(
                      tintColor!.withValues(alpha: isClear ? 0.08 : 0.06),
                      effectiveFill,
                    )
                  : Color.alphaBlend(
                      FlumusicColors.glassSpecular.withValues(alpha: 0.03),
                      effectiveFill,
                    ),
              Color.alphaBlend(
                FlumusicColors.obsidian.withValues(
                  alpha: isClear ? 0.04 : 0.08 * tintLevel + 0.02,
                ),
                effectiveFill,
              ),
            ],
          ),
        ),
        child: content,
      ),
    );

    Widget surface = RepaintBoundary(
      key: const ValueKey<String>('liquid_glass_backdrop_boundary'),
      child: ClipRRect(
        borderRadius: resolvedRadius,
        child: wantsShader && LiquidGlassShaderSupport.loadedProgram != null
            ? LayoutBuilder(
                builder: (BuildContext context, BoxConstraints constraints) {
                  final Size size = constraints.hasBoundedWidth &&
                          constraints.hasBoundedHeight
                      ? Size(constraints.maxWidth, constraints.maxHeight)
                      : Size.zero;
                  return BackdropFilter(
                    filter: _buildGlassBackdropFilter(
                      sigma: sigma,
                      withSaturation: true,
                      applyShaderPrototype: true,
                      borderRadius: borderRadius,
                      tintLevel: tintLevel,
                      surfaceSize: size,
                    ),
                    child: painted,
                  );
                },
              )
            : BackdropFilter(
                filter: _buildGlassBackdropFilter(
                  sigma: sigma,
                  withSaturation: true,
                  applyShaderPrototype: false,
                  borderRadius: borderRadius,
                  tintLevel: tintLevel,
                ),
                child: painted,
              ),
      ),
    );

    if (showOuterShadow) {
      surface = CustomPaint(
        key: const ValueKey<String>('liquid_glass_clipped_shadow'),
        painter: _ClippedOuterShadowPainter(
          borderRadius: borderRadius,
          isClear: isClear,
        ),
        child: surface,
      );
    }

    return _wrapMargin(surface);
  }

  @override
  Widget build(BuildContext context) {
    final double effectiveSigma = blurSigma.clamp(0.0, 16.0);
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool useLegacyBlur =
        useBlur && !isPowerSaveMode && !disableAnimations && effectiveSigma > 0.0;
    final BorderRadius resolvedRadius = BorderRadius.circular(borderRadius);
    final FlumusicVisualStyle requestedStyle =
        visualStyle ?? FlumusicVisualStyleScope.of(context);
    final double resolvedTintLevel =
        (glassTintLevel ?? FlumusicVisualStyleScope.glassTintLevelOf(context))
            .clamp(0.0, 1.0);

    if (!useLegacyBlur) {
      final FlumusicVisualStyle effectiveStyle = resolveEffectiveVisualStyle(
        requestedStyle,
        isPowerSaveMode: isPowerSaveMode,
        disableAnimations: disableAnimations,
      );
      final GlassSurfaceVariant activeVariant = resolvedVariant;

      if (effectiveStyle == FlumusicVisualStyle.normal) {
        return _buildNormalSurface(resolvedRadius, borderWidth ?? 0.6);
      }

      if (activeVariant == GlassSurfaceVariant.none) {
        return _buildContentSurface(resolvedRadius);
      }

      return _buildLiquidGlass(
        resolvedRadius,
        activeVariant: activeVariant,
        tintLevel: resolvedTintLevel,
        disableAnimations: disableAnimations,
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
}

/// Paints a dual-layer outer shadow (contact + ambient) clipped strictly
/// **outside** the glass rounded rectangle via `PathFillType.evenOdd` so the
/// translucent interior never gets muddied by its own shadow (inspired by
/// `Kyant0/AndroidLiquidGlass`'s `ShadowModifier` without extra offscreen layers).
class _ClippedOuterShadowPainter extends CustomPainter {
  const _ClippedOuterShadowPainter({
    required this.borderRadius,
    required this.isClear,
  });

  final double borderRadius;
  final bool isClear;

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

    canvas.save();
    canvas.clipPath(exteriorClip);

    // 1. Soft ambient lift shadow.
    final Paint ambientPaint = Paint()
      ..color = FlumusicColors.shadowBase.withValues(alpha: isClear ? 0.24 : 0.30)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 12.0);
    canvas.drawRRect(innerRRect.shift(const Offset(0.0, 6.0)), ambientPaint);

    // 2. Crisp contact shadow immediately under the glass edge.
    final Paint contactPaint = Paint()
      ..color = FlumusicColors.shadowBase.withValues(alpha: isClear ? 0.18 : 0.24)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 3.0);
    canvas.drawRRect(innerRRect.shift(const Offset(0.0, 1.0)), contactPaint);

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _ClippedOuterShadowPainter oldDelegate) {
    return oldDelegate.borderRadius != borderRadius ||
        oldDelegate.isClear != isClear;
  }
}

/// Paints vitreous directional corner optics and subtle internal lens glow
/// for floating Liquid Glass surfaces (`regular` and `clear`) in a single
/// lightweight pass (zero extra offscreen layers, safe at 60/120 Hz):
/// 1. Upper specular sheen scaled smoothly across `Clear <-> Tinted`.
/// 2. Soft internal convex lens glow (top-left caustics + faint bottom-right bounce).
/// 3. Directional diagonal `0.5–1 px` specular rim + delicate inner refractive lip.
class _LiquidGlassOpticalRimPainter extends CustomPainter {
  const _LiquidGlassOpticalRimPainter({
    required this.borderRadius,
    required this.tintColor,
    required this.borderColor,
    required this.strokeWidth,
    required this.tintLevel,
    required this.variant,
  });

  final double borderRadius;
  final Color? tintColor;
  final Color borderColor;
  final double strokeWidth;
  final double tintLevel;
  final GlassSurfaceVariant variant;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) {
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
    final double clarityFactor = 1.0 - tintLevel.clamp(0.0, 1.0) * 0.42;

    canvas.save();
    canvas.clipRRect(outerRRect);

    // 1. Subtle upper specular sheen (0% -> 38% height).
    final double sheenAlpha = computeGlassUpperSheenAlpha(tintLevel);
    final Rect sheenRect = Rect.fromLTWH(
      0.0,
      0.0,
      size.width,
      size.height * 0.38,
    );
    final Paint sheenPaint = Paint()
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(alpha: sheenAlpha),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
        ],
      ).createShader(sheenRect);
    canvas.drawRect(sheenRect, sheenPaint);

    // 2. Internal convex lens glow: soft top-left refraction + subtle bottom-right caustic.
    final Color lensBase = tintColor != null
        ? Color.lerp(FlumusicColors.glassSpecular, tintColor!, 0.30)!
        : FlumusicColors.glassSpecular;
    final Paint upperLensPaint = Paint()
      ..shader = RadialGradient(
        center: const Alignment(-0.56, -1.14),
        radius: 1.38,
        colors: <Color>[
          lensBase.withValues(alpha: (isClear ? 0.13 : 0.105) * clarityFactor),
          lensBase.withValues(alpha: (isClear ? 0.038 : 0.028) * clarityFactor),
          lensBase.withValues(alpha: 0.0),
        ],
        stops: const <double>[0.0, 0.45, 1.0],
      ).createShader(rect);
    canvas.drawRect(rect, upperLensPaint);

    final Paint lowerBouncePaint = Paint()
      ..shader = RadialGradient(
        center: const Alignment(0.72, 1.22),
        radius: 1.08,
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(
            alpha: (isClear ? 0.075 : 0.058) * clarityFactor,
          ),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
        ],
      ).createShader(rect);
    canvas.drawRect(rect, lowerBouncePaint);

    // 3. Subtle inner refractive lip (0.5 px) giving curved glass thickness.
    final double innerInset = (strokeWidth + 0.6).clamp(1.0, 2.0);
    if (size.width > innerInset * 4 && size.height > innerInset * 4) {
      final Paint innerLipPaint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 0.5
        ..shader = LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          stops: const <double>[0.0, 0.32, 0.72, 1.0],
          colors: <Color>[
            FlumusicColors.glassSpecular.withValues(alpha: 0.13 * clarityFactor),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: 0.065 * clarityFactor),
          ],
        ).createShader(rect);
      canvas.drawRRect(outerRRect.deflate(innerInset), innerLipPaint);
    }

    // 4. Directional diagonal specular border (0.5–1 px):
    //    crisp top-left catchlight -> quiet mid-edges -> Fresnel bottom-right bounce.
    final double clampedStroke = strokeWidth.clamp(0.5, 1.0);
    final Paint rimStrokePaint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = clampedStroke
      ..shader = LinearGradient(
        begin: Alignment.topLeft,
        end: Alignment.bottomRight,
        stops: const <double>[0.0, 0.22, 0.50, 0.76, 1.0],
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(
            alpha: (isClear ? 0.44 : 0.40) * (0.76 + 0.24 * clarityFactor),
          ),
          FlumusicColors.glassSpecular.withValues(alpha: 0.065),
          FlumusicColors.glassSpecular.withValues(alpha: 0.035),
          FlumusicColors.glassSpecular.withValues(alpha: 0.065),
          FlumusicColors.glassSpecular.withValues(
            alpha: (isClear ? 0.26 : 0.22) * (0.76 + 0.24 * clarityFactor),
          ),
        ],
      ).createShader(rect);
    canvas.drawRRect(outerRRect.deflate(clampedStroke * 0.5), rimStrokePaint);

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _LiquidGlassOpticalRimPainter oldDelegate) {
    return oldDelegate.borderRadius != borderRadius ||
        oldDelegate.tintColor != tintColor ||
        oldDelegate.borderColor != borderColor ||
        oldDelegate.strokeWidth != strokeWidth ||
        oldDelegate.tintLevel != tintLevel ||
        oldDelegate.variant != variant;
  }
}
