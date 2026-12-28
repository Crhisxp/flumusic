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

/// Luminance-preserving saturation boost (~1.35x) used in Ultra Liquid Glass
/// (`ImageFilter.compose(outer: ColorFilter.matrix, inner: ImageFilter.blur)`).
const List<double> _kLiquidGlassSaturationMatrix = <double>[
  1.24535, -0.20545, -0.03990, 0.0, 2.0,
  -0.10465, 1.14455, -0.03990, 0.0, 2.0,
  -0.10465, -0.20545, 1.31010, 0.0, 4.0,
  0.0, 0.0, 0.0, 1.0, 0.0,
];

/// Gaussian blur sigmas for each tier/variant.
const double kLiquidGlassUltraRegularSigma = 11.0;
const double kLiquidGlassUltraClearSigma = 7.0;
const double kLiquidGlassStandardRegularSigma = 6.0;

final ImageFilter _kUltraRegularFilter = ImageFilter.compose(
  outer: const ColorFilter.matrix(_kLiquidGlassSaturationMatrix),
  inner: ImageFilter.blur(
    sigmaX: kLiquidGlassUltraRegularSigma,
    sigmaY: kLiquidGlassUltraRegularSigma,
    tileMode: TileMode.clamp,
  ),
);

final ImageFilter _kUltraClearFilter = ImageFilter.compose(
  outer: const ColorFilter.matrix(_kLiquidGlassSaturationMatrix),
  inner: ImageFilter.blur(
    sigmaX: kLiquidGlassUltraClearSigma,
    sigmaY: kLiquidGlassUltraClearSigma,
    tileMode: TileMode.clamp,
  ),
);

final ImageFilter _kStandardRegularFilter = ImageFilter.blur(
  sigmaX: kLiquidGlassStandardRegularSigma,
  sigmaY: kLiquidGlassStandardRegularSigma,
  tileMode: TileMode.clamp,
);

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
        ? const Color(0x18FFFFFF)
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
        ? Color.fromRGBO(255, 255, 255, isUltra ? 0.08 : 0.06)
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
  }) {
    final bool isRegular = activeVariant == GlassSurfaceVariant.regular;
    final Color baseFill = backgroundColor ??
        (isRegular
            ? FlumusicColors.obsidian.withValues(alpha: 0.58)
            : FlumusicColors.obsidian.withValues(alpha: 0.44));
    final Color effectiveFill = isRegular
        ? baseFill.withValues(alpha: baseFill.a.clamp(0.46, 0.68))
        : baseFill.withValues(alpha: baseFill.a.clamp(0.32, 0.52));
    final Color hairline = borderColor == FlumusicColors.glassBorder
        ? const Color.fromRGBO(255, 255, 255, 0.08)
        : borderColor;

    final Widget decorated = Container(
      padding: padding,
      decoration: BoxDecoration(
        color: effectiveFill,
        borderRadius: resolvedRadius,
        border: Border.all(
          color: hairline,
          width: borderWidth ?? 0.5,
        ),
      ),
      child: child,
    );

    if (!isRegular) {
      return _wrapMargin(
        ClipRRect(
          borderRadius: resolvedRadius,
          child: decorated,
        ),
      );
    }

    Widget blurred = RepaintBoundary(
      key: const ValueKey<String>('liquid_glass_backdrop_boundary'),
      child: ClipRRect(
        borderRadius: resolvedRadius,
        child: BackdropFilter(
          filter: _kStandardRegularFilter,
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
  }) {
    final bool isClear = activeVariant == GlassSurfaceVariant.clear;
    final Color rawTint = backgroundColor ??
        (isClear
            ? FlumusicColors.obsidian.withValues(alpha: 0.26)
            : FlumusicColors.obsidian.withValues(alpha: 0.40));
    // Clear variant stays light (22-34%) so artwork/media shines through;
    // Regular variant stays a clean dark smoked tint (30-46%) so it never
    // reads as milky gray plastic over obsidian.
    final double clampedAlpha = isClear
        ? rawTint.a.clamp(0.22, 0.34)
        : rawTint.a.clamp(0.30, 0.46);
    final Color effectiveFill = rawTint.withValues(alpha: clampedAlpha);

    final Widget content =
        padding != null ? Padding(padding: padding!, child: child) : child;

    final Widget painted = CustomPaint(
      key: const ValueKey<String>('liquid_glass_optical_rim'),
      foregroundPainter: _LiquidGlassOpticalRimPainter(
        borderRadius: borderRadius,
        tintColor: tintColor,
        borderColor: borderColor,
        strokeWidth: borderWidth ?? 0.5,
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
                      tintColor!.withValues(alpha: isClear ? 0.04 : 0.05),
                      effectiveFill,
                    )
                  : effectiveFill,
              Color.alphaBlend(
                FlumusicColors.obsidian.withValues(
                  alpha: isClear ? 0.04 : 0.08,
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
          filter: isClear ? _kUltraClearFilter : _kUltraRegularFilter,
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
        );
      }

      return _buildUltraGlass(
        resolvedRadius,
        activeVariant: activeVariant,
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
      ..color = Color.fromRGBO(0, 0, 0, isClear ? 0.24 : 0.30)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 12.0);
    canvas.drawRRect(innerRRect.shift(const Offset(0.0, 6.0)), ambientPaint);

    // 2. Crisp contact shadow immediately under the glass edge.
    final Paint contactPaint = Paint()
      ..color = Color.fromRGBO(0, 0, 0, isClear ? 0.18 : 0.24)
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

/// Paints a restrained optical hairline rim for Ultra Liquid Glass without
/// `BlendMode.plus` or chalky white outlines: subtle `0.5 px` perimeter
/// highlight (`0.08` top -> `0.03` bottom) plus a whisper-soft top reflection.
class _LiquidGlassOpticalRimPainter extends CustomPainter {
  const _LiquidGlassOpticalRimPainter({
    required this.borderRadius,
    required this.tintColor,
    required this.borderColor,
    required this.strokeWidth,
    required this.variant,
  });

  final double borderRadius;
  final Color? tintColor;
  final Color borderColor;
  final double strokeWidth;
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

    canvas.save();
    canvas.clipRRect(outerRRect);

    // 1. Whisper-soft upper specular hint (no BlendMode.plus).
    final Rect sheenRect = Rect.fromLTWH(
      0.0,
      0.0,
      size.width,
      size.height * 0.34,
    );
    final Paint sheenPaint = Paint()
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        colors: <Color>[
          const Color(0xFFFFFFFF).withValues(alpha: 0.03),
          const Color(0xFFFFFFFF).withValues(alpha: 0.0),
        ],
      ).createShader(sheenRect);
    canvas.drawRect(sheenRect, sheenPaint);

    // 2. Subtle 0.5 px hairline rim (0.08 top -> 0.03 bottom, normal blending).
    final Paint rimStrokePaint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = strokeWidth
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        colors: <Color>[
          const Color(0xFFFFFFFF).withValues(alpha: 0.08),
          const Color(0xFFFFFFFF).withValues(alpha: 0.03),
        ],
      ).createShader(rect);
    canvas.drawRRect(outerRRect.deflate(strokeWidth * 0.5), rimStrokePaint);

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _LiquidGlassOpticalRimPainter oldDelegate) {
    return oldDelegate.borderRadius != borderRadius ||
        oldDelegate.tintColor != tintColor ||
        oldDelegate.borderColor != borderColor ||
        oldDelegate.strokeWidth != strokeWidth ||
        oldDelegate.variant != variant;
  }
}
