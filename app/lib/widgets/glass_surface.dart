import 'dart:ui';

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
/// `0.0` (**Clear**: soft `3–4` sigma) and `1.0` (**Tinted**: denser `12–14` sigma).
double interpolateGlassBlurSigma(
  double tintLevel, {
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  if (style == FlumusicVisualStyle.darkSolid ||
      variant == GlassSurfaceVariant.none) {
    return 0.0;
  }
  if (style == FlumusicVisualStyle.standard) {
    if (variant != GlassSurfaceVariant.regular) {
      return 0.0;
    }
    return lerpDouble(3.0, 9.0, t)!;
  }
  // FlumusicVisualStyle.ultra
  if (variant == GlassSurfaceVariant.clear) {
    return lerpDouble(3.0, 10.0, t)!;
  }
  return lerpDouble(3.5, 13.0, t)!;
}

/// Interpolates dark smoked fill alpha linearly between `0.0` (**Clear**:
/// `0.10–0.16`) and `1.0` (**Tinted**: `0.55–0.65`) for floating glass chrome.
double interpolateGlassFillAlpha(
  double tintLevel, {
  required FlumusicVisualStyle style,
  required GlassSurfaceVariant variant,
}) {
  final double t = tintLevel.clamp(0.0, 1.0);
  if (style == FlumusicVisualStyle.darkSolid) {
    return 0.95;
  }
  if (variant == GlassSurfaceVariant.none) {
    return style == FlumusicVisualStyle.ultra ? 0.78 : 0.86;
  }
  if (style == FlumusicVisualStyle.standard) {
    return variant == GlassSurfaceVariant.regular
        ? lerpDouble(0.16, 0.65, t)!
        : lerpDouble(0.24, 0.58, t)!;
  }
  // FlumusicVisualStyle.ultra
  return variant == GlassSurfaceVariant.clear
      ? lerpDouble(0.10, 0.50, t)!
      : lerpDouble(0.12, 0.60, t)!;
}

ImageFilter _buildGlassBackdropFilter({
  required double sigma,
  required bool withSaturation,
}) {
  final ImageFilter blur = ImageFilter.blur(
    sigmaX: sigma,
    sigmaY: sigma,
    tileMode: TileMode.clamp,
  );
  if (!withSaturation) {
    return blur;
  }
  return ImageFilter.compose(
    outer: const ColorFilter.matrix(kLiquidGlassSaturationMatrix),
    inner: blur,
  );
}

/// Resolves the effective [FlumusicVisualStyle] honoring power-save mode and
/// reduced-motion accessibility settings:
/// - `isPowerSaveMode == true` always degrades to [FlumusicVisualStyle.darkSolid].
/// - `disableAnimations == true` degrades [FlumusicVisualStyle.ultra] to
///   [FlumusicVisualStyle.standard], and [FlumusicVisualStyle.standard] to
///   [FlumusicVisualStyle.darkSolid].
FlumusicVisualStyle resolveEffectiveVisualStyle(
  FlumusicVisualStyle requested, {
  required bool isPowerSaveMode,
  required bool disableAnimations,
}) {
  if (isPowerSaveMode) {
    return FlumusicVisualStyle.darkSolid;
  }
  if (disableAnimations) {
    switch (requested) {
      case FlumusicVisualStyle.ultra:
        return FlumusicVisualStyle.standard;
      case FlumusicVisualStyle.standard:
      case FlumusicVisualStyle.darkSolid:
        return FlumusicVisualStyle.darkSolid;
    }
  }
  return requested;
}

/// Three-tier native Flutter Liquid Glass surface container (zero GLSL
/// `sampler2D`, zero `PlatformView`, 100% coordinate-safe on OpenGL ES and
/// Vulkan / PowerVR GE8322):
///
/// 1. **[FlumusicVisualStyle.ultra]**:
///    - [GlassSurfaceVariant.regular] (`MiniPlayer`, dock): `RepaintBoundary` +
///      `ClipRRect` + `BackdropFilter` (`saturate ~1.35x` + `sigma 11`), 45°
///      directional `BlendMode.plus` rim + clipped exterior-only outer shadow.
///    - [GlassSurfaceVariant.clear] (`NowPlayingScreen` pills/controls): lighter
///      ~24–34% translucent fill + `BackdropFilter` (`saturate` + `sigma 7`) +
///      45° `BlendMode.plus` rim + exterior-only shadow.
///    - [GlassSurfaceVariant.none] (content layer): clean tonal surface, zero
///      `BackdropFilter`, zero heavy glass border.
/// 2. **[FlumusicVisualStyle.standard]**:
///    - [GlassSurfaceVariant.regular]: restrained `BackdropFilter` (`sigma 6.0`,
///      no saturation pass) + hairline border.
///    - [GlassSurfaceVariant.clear]: soft translucent fill + hairline bevel,
///      **zero `BackdropFilter`**.
///    - [GlassSurfaceVariant.none]: clean tonal surface, zero `BackdropFilter`.
/// 3. **[FlumusicVisualStyle.darkSolid]**:
///    - Zero `BackdropFilter`, zero specular rim `CustomPainter`, opaque
///      high-contrast dark surface.
class GlassSurface extends StatelessWidget {
  const GlassSurface({
    super.key,
    required this.child,
    this.borderRadius = FlumusicRadius.base,
    this.blurSigma = 16.0,
    this.useBlur = true,
    this.variant,
    this.useLiquidBackdrop = false,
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

  Widget _wrapMargin(Widget surface) {
    if (margin == null) {
      return surface;
    }
    return Padding(padding: margin!, child: surface);
  }

  Widget _buildDarkSolid(
    BorderRadius resolvedRadius,
    double resolvedBorderWidth,
  ) {
    final Color solidBg = backgroundColor != null
        ? backgroundColor!.withValues(alpha: 0.96)
        : FlumusicColors.surfaceContainer.withValues(alpha: 0.96);
    final Color solidBorder = borderColor == FlumusicColors.glassBorder
        ? FlumusicColors.glassSpecular.withValues(alpha: 0.09)
        : borderColor;

    return Container(
      margin: margin,
      padding: padding,
      decoration: BoxDecoration(
        color: solidBg,
        borderRadius: resolvedRadius,
        border: Border.all(
          color: solidBorder,
          width: resolvedBorderWidth,
        ),
      ),
      child: child,
    );
  }

  Widget _buildContentSurface(
    BorderRadius resolvedRadius, {
    required bool isUltra,
  }) {
    final Color tonalBg = backgroundColor ??
        FlumusicColors.surfaceContainerLow.withValues(
          alpha: isUltra ? 0.78 : 0.86,
        );
    final Color hairline = borderColor == FlumusicColors.glassBorder
        ? FlumusicColors.glassSpecular.withValues(alpha: isUltra ? 0.08 : 0.06)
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

  Widget _buildStandardGlass(
    BorderRadius resolvedRadius, {
    required GlassSurfaceVariant activeVariant,
    required double tintLevel,
  }) {
    final bool isRegular = activeVariant == GlassSurfaceVariant.regular;
    final Color baseColor = backgroundColor ?? FlumusicColors.obsidian;
    final double targetAlpha = interpolateGlassFillAlpha(
      tintLevel,
      style: FlumusicVisualStyle.standard,
      variant: activeVariant,
    );
    final Color effectiveFill = baseColor.withValues(alpha: targetAlpha);
    final Widget content =
        padding != null ? Padding(padding: padding!, child: child) : child;

    final Widget decorated = CustomPaint(
      key: const ValueKey<String>('liquid_glass_optical_rim'),
      foregroundPainter: _LiquidGlassOpticalRimPainter(
        borderRadius: borderRadius,
        tintColor: tintColor,
        borderColor: borderColor,
        strokeWidth: borderWidth ?? 0.75,
        tintLevel: tintLevel,
        variant: activeVariant,
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: effectiveFill,
          borderRadius: resolvedRadius,
        ),
        child: content,
      ),
    );

    if (!isRegular) {
      return _wrapMargin(
        ClipRRect(
          borderRadius: resolvedRadius,
          child: decorated,
        ),
      );
    }

    final double sigma = interpolateGlassBlurSigma(
      tintLevel,
      style: FlumusicVisualStyle.standard,
      variant: activeVariant,
    );
    Widget blurred = RepaintBoundary(
      key: const ValueKey<String>('liquid_glass_backdrop_boundary'),
      child: ClipRRect(
        borderRadius: resolvedRadius,
        child: BackdropFilter(
          filter: _buildGlassBackdropFilter(
            sigma: sigma,
            withSaturation: false,
          ),
          child: decorated,
        ),
      ),
    );
    if (showOuterShadow) {
      blurred = CustomPaint(
        key: const ValueKey<String>('liquid_glass_clipped_shadow'),
        painter: _ClippedOuterShadowPainter(
          borderRadius: borderRadius,
          isClear: false,
        ),
        child: blurred,
      );
    }
    return _wrapMargin(blurred);
  }

  Widget _buildUltraGlass(
    BorderRadius resolvedRadius, {
    required GlassSurfaceVariant activeVariant,
    required double tintLevel,
  }) {
    final bool isClear = activeVariant == GlassSurfaceVariant.clear;
    final Color baseColor = backgroundColor ?? FlumusicColors.obsidian;
    final double targetAlpha = interpolateGlassFillAlpha(
      tintLevel,
      style: FlumusicVisualStyle.ultra,
      variant: activeVariant,
    );
    final Color effectiveFill = baseColor.withValues(alpha: targetAlpha);
    final double sigma = interpolateGlassBlurSigma(
      tintLevel,
      style: FlumusicVisualStyle.ultra,
      variant: activeVariant,
    );

    final Widget content =
        padding != null ? Padding(padding: padding!, child: child) : child;

    final Widget painted = CustomPaint(
      key: const ValueKey<String>('liquid_glass_optical_rim'),
      foregroundPainter: _LiquidGlassOpticalRimPainter(
        borderRadius: borderRadius,
        tintColor: tintColor,
        borderColor: borderColor,
        strokeWidth: borderWidth ?? 0.75,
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
                      tintColor!.withValues(alpha: isClear ? 0.06 : 0.05),
                      effectiveFill,
                    )
                  : effectiveFill,
              Color.alphaBlend(
                FlumusicColors.obsidian.withValues(
                  alpha: isClear ? 0.03 : 0.06 * tintLevel,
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
        child: BackdropFilter(
          filter: _buildGlassBackdropFilter(
            sigma: sigma,
            withSaturation: true,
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

      if (effectiveStyle == FlumusicVisualStyle.darkSolid) {
        return _buildDarkSolid(resolvedRadius, borderWidth ?? 0.75);
      }

      if (activeVariant == GlassSurfaceVariant.none) {
        return _buildContentSurface(
          resolvedRadius,
          isUltra: effectiveStyle == FlumusicVisualStyle.ultra,
        );
      }

      if (effectiveStyle == FlumusicVisualStyle.standard) {
        return _buildStandardGlass(
          resolvedRadius,
          activeVariant: activeVariant,
          tintLevel: resolvedTintLevel,
        );
      }

      return _buildUltraGlass(
        resolvedRadius,
        activeVariant: activeVariant,
        tintLevel: resolvedTintLevel,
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
        ? Color.lerp(FlumusicColors.glassSpecular, tintColor!, 0.28)!
        : FlumusicColors.glassSpecular;
    final Paint upperLensPaint = Paint()
      ..shader = RadialGradient(
        center: const Alignment(-0.58, -1.18),
        radius: 1.35,
        colors: <Color>[
          lensBase.withValues(alpha: (isClear ? 0.11 : 0.085) * clarityFactor),
          lensBase.withValues(alpha: (isClear ? 0.03 : 0.02) * clarityFactor),
          lensBase.withValues(alpha: 0.0),
        ],
        stops: const <double>[0.0, 0.45, 1.0],
      ).createShader(rect);
    canvas.drawRect(rect, upperLensPaint);

    final Paint lowerBouncePaint = Paint()
      ..shader = RadialGradient(
        center: const Alignment(0.72, 1.24),
        radius: 1.05,
        colors: <Color>[
          FlumusicColors.glassSpecular.withValues(
            alpha: (isClear ? 0.06 : 0.045) * clarityFactor,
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
          stops: const <double>[0.0, 0.35, 0.72, 1.0],
          colors: <Color>[
            FlumusicColors.glassSpecular.withValues(alpha: 0.10 * clarityFactor),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: 0.0),
            FlumusicColors.glassSpecular.withValues(alpha: 0.05 * clarityFactor),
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
            alpha: (isClear ? 0.38 : 0.34) * (0.75 + 0.25 * clarityFactor),
          ),
          FlumusicColors.glassSpecular.withValues(alpha: 0.05),
          FlumusicColors.glassSpecular.withValues(alpha: 0.03),
          FlumusicColors.glassSpecular.withValues(alpha: 0.05),
          FlumusicColors.glassSpecular.withValues(
            alpha: (isClear ? 0.22 : 0.18) * (0.75 + 0.25 * clarityFactor),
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
