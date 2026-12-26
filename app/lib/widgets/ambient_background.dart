import 'package:flutter/widgets.dart';

import '../theme/flumusic_tokens.dart';

/// Deep obsidian backdrop with a restrained radial chromatic wash derived from
/// [accentColor] so foreground text preserves high contrast.
class AmbientBackground extends StatelessWidget {
  const AmbientBackground({
    super.key,
    required this.child,
    this.accentColor,
    this.isPowerSaveMode = false,
  });

  final Widget child;
  final Color? accentColor;
  final bool isPowerSaveMode;

  @override
  Widget build(BuildContext context) {
    final Color resolvedAccent = accentColor ?? FlumusicColors.accent;
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool staticMode = isPowerSaveMode || disableAnimations;

    final BoxDecoration primaryGlow = BoxDecoration(
      gradient: RadialGradient(
        center: const Alignment(-0.4, -0.7),
        radius: 1.1,
        colors: <Color>[
          resolvedAccent.withValues(alpha: 0.18),
          resolvedAccent.withValues(alpha: 0.04),
          const Color(0x00000000),
        ],
        stops: const <double>[0.0, 0.45, 1.0],
      ),
    );

    final BoxDecoration secondaryGlow = BoxDecoration(
      gradient: RadialGradient(
        center: const Alignment(0.75, 0.65),
        radius: 0.9,
        colors: <Color>[
          resolvedAccent.withValues(alpha: 0.08),
          const Color(0x00000000),
        ],
        stops: const <double>[0.0, 1.0],
      ),
    );

    return ColoredBox(
      color: FlumusicColors.obsidian,
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: IgnorePointer(
              child: RepaintBoundary(
                child: staticMode
                    ? DecoratedBox(decoration: primaryGlow)
                    : AnimatedContainer(
                        duration: FlumusicMotion.ambient,
                        curve: FlumusicMotion.surfaceEnterCurve,
                        decoration: primaryGlow,
                        child: AnimatedContainer(
                          duration: FlumusicMotion.ambient,
                          curve: FlumusicMotion.surfaceEnterCurve,
                          decoration: secondaryGlow,
                        ),
                      ),
              ),
            ),
          ),
          child,
        ],
      ),
    );
  }
}
