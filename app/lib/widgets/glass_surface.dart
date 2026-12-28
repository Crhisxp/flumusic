import 'dart:ui';

import 'package:flutter/widgets.dart';

import '../state/visual_preferences_service.dart';
import '../theme/flumusic_tokens.dart';

/// Surface container supporting both zero-blur **Liquid Glass** (specular
/// translucent gradient + hairline border, PowerVR GE8322 friendly) and
/// **Dark Solid** modes, while preserving legacy `BackdropFilter` behavior
/// only when [useBlur] is explicitly `true` outside power-save/reduced-motion.
class GlassSurface extends StatelessWidget {
  const GlassSurface({
    super.key,
    required this.child,
    this.borderRadius = FlumusicRadius.base,
    this.blurSigma = 16.0,
    this.useBlur = true,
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
  final bool isPowerSaveMode;
  final FlumusicVisualStyle? visualStyle;
  final Color? backgroundColor;
  final Color? tintColor;
  final Color borderColor;
  final double? borderWidth;
  final EdgeInsetsGeometry? padding;
  final EdgeInsetsGeometry? margin;

  @override
  Widget build(BuildContext context) {
    final double effectiveSigma = blurSigma.clamp(0.0, 16.0);
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool useFallback =
        !useBlur || isPowerSaveMode || disableAnimations || effectiveSigma <= 0.0;
    final BorderRadius resolvedRadius = BorderRadius.circular(borderRadius);
    final FlumusicVisualStyle effectiveStyle =
        visualStyle ?? FlumusicVisualStyleScope.of(context);

    if (useFallback) {
      final bool renderLiquidGlass =
          effectiveStyle == FlumusicVisualStyle.liquidGlass && !isPowerSaveMode;
      final double resolvedBorderWidth = borderWidth ?? 0.75;

      if (renderLiquidGlass) {
        final Color base = backgroundColor ??
            FlumusicColors.surfaceContainer.withValues(alpha: 0.72);
        final Color topSpecular = Color.alphaBlend(
          (tintColor ?? const Color(0xFFFFFFFF)).withValues(alpha: 0.11),
          base,
        );
        final Color midGlass = Color.alphaBlend(
          (tintColor ?? const Color(0xFFFFFFFF)).withValues(alpha: 0.03),
          base,
        );
        final Color bottomGlass = Color.alphaBlend(
          FlumusicColors.obsidian.withValues(alpha: 0.24),
          base,
        );
        final Color hairlineBorder = borderColor == FlumusicColors.glassBorder
            ? const Color(0x28FFFFFF)
            : borderColor;

        return Container(
          margin: margin,
          padding: padding,
          decoration: BoxDecoration(
            borderRadius: resolvedRadius,
            gradient: LinearGradient(
              begin: Alignment.topLeft,
              end: Alignment.bottomRight,
              colors: <Color>[
                topSpecular,
                midGlass,
                bottomGlass,
              ],
              stops: const <double>[0.0, 0.42, 1.0],
            ),
            border: Border.all(
              color: hairlineBorder,
              width: resolvedBorderWidth,
            ),
          ),
          child: child,
        );
      }

      final Color solidBg = backgroundColor != null
          ? backgroundColor!.withValues(alpha: 0.96)
          : FlumusicColors.surfaceContainer.withValues(alpha: 0.96);
      final Color solidBorder = borderColor == FlumusicColors.glassBorder
          ? const Color(0x14FFFFFF)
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

    if (margin != null) {
      surface = Padding(padding: margin!, child: surface);
    }

    return surface;
  }
}
