import 'dart:ui';

import 'package:flutter/widgets.dart';

import '../theme/flumusic_tokens.dart';

/// Frosted glass container that enforces the ADR-001 blur GPU budget and
/// degrades cleanly to a high-opacity dark surface in power-save or reduced-motion modes.
class GlassSurface extends StatelessWidget {
  const GlassSurface({
    super.key,
    required this.child,
    this.borderRadius = FlumusicRadius.base,
    this.blurSigma = 16.0,
    this.useBlur = true,
    this.isPowerSaveMode = false,
    this.backgroundColor,
    this.borderColor = FlumusicColors.glassBorder,
    this.padding,
    this.margin,
  });

  final Widget child;
  final double borderRadius;
  final double blurSigma;
  final bool useBlur;
  final bool isPowerSaveMode;
  final Color? backgroundColor;
  final Color borderColor;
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

    if (useFallback) {
      return Container(
        margin: margin,
        padding: padding,
        decoration: BoxDecoration(
          color: backgroundColor ??
              FlumusicColors.surfaceContainer.withValues(alpha: 0.94),
          borderRadius: resolvedRadius,
          border: Border.all(color: borderColor, width: 1.0),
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
            border: Border.all(color: borderColor, width: 1.0),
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
