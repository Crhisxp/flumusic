// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../state/album_palette_service.dart';
import '../theme/flumusic_tokens.dart';

/// Deep obsidian backdrop with restrained layered radial washes derived from
/// [palette] (or legacy [accentColor]) so foreground text preserves high
/// contrast without using any GPU-heavy `BackdropFilter`.
class AmbientBackground extends StatelessWidget {
  const AmbientBackground({
    super.key,
    required this.child,
    this.accentColor,
    this.palette,
    this.isPowerSaveMode = false,
    this.tonalWash = false,
  });

  static const Duration _transitionDuration = Duration(milliseconds: 550);
  static const Curve _transitionCurve = Curves.easeOutCubic;

  final Widget child;
  final Color? accentColor;
  final AlbumPalette? palette;
  final bool isPowerSaveMode;
  final bool tonalWash;

  @override
  Widget build(BuildContext context) {
    final bool hasPalette = palette != null;
    final Color primaryColor =
        palette?.primary ?? accentColor ?? FlumusicColors.accent;
    final Color secondaryColor =
        palette?.secondary ?? accentColor ?? FlumusicColors.accent;
    final Color accentMutedColor =
        palette?.accentMuted ?? accentColor ?? FlumusicColors.accent;

    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool staticMode = isPowerSaveMode || disableAnimations;

    if (tonalWash) {
      final Color topTone = Color.lerp(
        FlumusicColors.obsidian,
        primaryColor,
        hasPalette ? 0.44 : 0.20,
      )!;
      final Color midTone = Color.lerp(
        FlumusicColors.obsidian,
        accentMutedColor,
        hasPalette ? 0.24 : 0.08,
      )!;

      final BoxDecoration linearWash = BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          colors: <Color>[
            topTone,
            midTone,
            FlumusicColors.obsidian,
          ],
          stops: const <double>[0.0, 0.46, 0.86],
        ),
      );

      final BoxDecoration softRadialGlow = BoxDecoration(
        gradient: RadialGradient(
          center: const Alignment(0.0, -0.58),
          radius: 1.05,
          colors: <Color>[
            primaryColor.withValues(alpha: hasPalette ? 0.24 : 0.10),
            secondaryColor.withValues(alpha: hasPalette ? 0.08 : 0.03),
            const Color(0x00000000),
          ],
          stops: const <double>[0.0, 0.52, 1.0],
        ),
      );

      final Widget washWidget = staticMode
          ? DecoratedBox(
              decoration: linearWash,
              child: DecoratedBox(decoration: softRadialGlow),
            )
          : AnimatedContainer(
              duration: _transitionDuration,
              curve: _transitionCurve,
              decoration: linearWash,
              child: AnimatedContainer(
                duration: _transitionDuration,
                curve: _transitionCurve,
                decoration: softRadialGlow,
              ),
            );

      return ColoredBox(
        color: FlumusicColors.obsidian,
        child: Stack(
          children: <Widget>[
            Positioned.fill(
              child: IgnorePointer(
                child: RepaintBoundary(child: washWidget),
              ),
            ),
            child,
          ],
        ),
      );
    }

    final ThemeData theme = Theme.of(context);
    final bool isLight = !tonalWash && theme.brightness == Brightness.light;
    final Color baseSurfaceColor = isLight
        ? theme.scaffoldBackgroundColor
        : (theme.scaffoldBackgroundColor == FlumusicAmoledColors.surface
            ? FlumusicAmoledColors.surface
            : FlumusicColors.obsidian);

    final BoxDecoration primaryGlow = BoxDecoration(
      gradient: RadialGradient(
        center: const Alignment(-0.45, -0.72),
        radius: 1.15,
        colors: <Color>[
          primaryColor.withValues(
            alpha: isLight
                ? (hasPalette ? 0.09 : 0.05)
                : (hasPalette ? 0.34 : 0.18),
          ),
          primaryColor.withValues(
            alpha: isLight
                ? (hasPalette ? 0.03 : 0.015)
                : (hasPalette ? 0.10 : 0.04),
          ),
          const Color(0x00000000),
        ],
        stops: const <double>[0.0, 0.48, 1.0],
      ),
    );

    final BoxDecoration secondaryGlow = BoxDecoration(
      gradient: RadialGradient(
        center: const Alignment(0.75, 0.65),
        radius: 1.0,
        colors: <Color>[
          secondaryColor.withValues(
            alpha: isLight
                ? (hasPalette ? 0.06 : 0.025)
                : (hasPalette ? 0.24 : 0.08),
          ),
          const Color(0x00000000),
        ],
        stops: const <double>[0.0, 1.0],
      ),
    );

    final BoxDecoration mutedGlow = BoxDecoration(
      gradient: RadialGradient(
        center: const Alignment(0.15, 0.05),
        radius: 0.95,
        colors: <Color>[
          accentMutedColor.withValues(
            alpha: isLight
                ? (hasPalette ? 0.04 : 0.0)
                : (hasPalette ? 0.16 : 0.0),
          ),
          const Color(0x00000000),
        ],
        stops: const <double>[0.0, 1.0],
      ),
    );

    final Widget staticGlow = DecoratedBox(
      decoration: primaryGlow,
      child: DecoratedBox(
        decoration: secondaryGlow,
        child: DecoratedBox(decoration: mutedGlow),
      ),
    );

    final Widget animatedGlow = AnimatedContainer(
      duration: _transitionDuration,
      curve: _transitionCurve,
      decoration: primaryGlow,
      child: AnimatedContainer(
        duration: _transitionDuration,
        curve: _transitionCurve,
        decoration: secondaryGlow,
        child: AnimatedContainer(
          duration: _transitionDuration,
          curve: _transitionCurve,
          decoration: mutedGlow,
        ),
      ),
    );

    return ColoredBox(
      color: baseSurfaceColor,
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: IgnorePointer(
              child: RepaintBoundary(
                child: staticMode ? staticGlow : animatedGlow,
              ),
            ),
          ),
          child,
        ],
      ),
    );
  }
}
