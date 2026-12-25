import 'package:flutter/widgets.dart';

/// Core color tokens for the Flumusic dark obsidian design system.
abstract final class FlumusicColors {
  static const Color obsidian = Color(0xFF0B0B0F);
  static const Color surface = Color(0xFF0B0B0F);
  static const Color surfaceContainerLow = Color(0xFF14141A);
  static const Color surfaceContainer = Color(0xFF1C1C24);
  static const Color onSurface = Color(0xFFFFFFFF);
  static const Color onSurfaceVariant = Color(0xFFB3B3BE);
  static const Color muted = Color(0xFF71717D);
  static const Color primary = Color(0xFFFFFFFF);
  static const Color onPrimary = Color(0xFF0B0B0F);
  static const Color secondary = Color(0xFFB3B3BE);
  static const Color onSecondary = Color(0xFF0B0B0F);
  static const Color accent = Color(0xFFFF375F);
  static const Color onAccent = Color(0xFF222222);
  static const Color success = Color(0xFF30D158);
  static const Color warning = Color(0xFFFFD60A);
  static const Color error = Color(0xFFFF453A);
  static const Color glassBorder = Color(0x1AFFFFFF);
}

/// Corner radius tokens for Flumusic surfaces and controls.
abstract final class FlumusicRadius {
  static const double sm = 8.0;
  static const double base = 14.0;
  static const double md = 16.0;
  static const double lg = 18.0;
  static const double xl = 22.0;
  static const double full = 9999.0;
}

/// Spacing scale tokens for Flumusic layouts.
abstract final class FlumusicSpacing {
  static const double xs = 4.0;
  static const double sm = 8.0;
  static const double md = 16.0;
  static const double lg = 24.0;
  static const double xl = 32.0;
  static const double section = 48.0;
  static const double pageMargin = 24.0;
}

/// Motion duration and curve tokens for Flumusic transitions.
abstract final class FlumusicMotion {
  static const Duration stateChange = Duration(milliseconds: 120);
  static const Duration surfaceEnter = Duration(milliseconds: 280);
  static const Duration surfaceExit = Duration(milliseconds: 180);
  static const Duration ambient = Duration(milliseconds: 1200);

  static const Curve stateChangeCurve = Curves.easeOut;
  static const Curve surfaceEnterCurve = Cubic(0.2, 0.0, 0.0, 1.0);
  static const Curve surfaceExitCurve = Cubic(0.3, 0.0, 1.0, 1.0);
}

/// Shell and overlay layout constants for Flumusic.
abstract final class FlumusicLayout {
  static const double miniPlayerHeight = 68.0;
  static const double miniPlayerBottomGap = 8.0;
  static const double bottomNavHeight = 64.0;
  static const double bottomOverlayInsetWithMiniPlayer =
      miniPlayerHeight + miniPlayerBottomGap + bottomNavHeight + FlumusicSpacing.md;
  static const double bottomOverlayInsetWithoutMiniPlayer =
      bottomNavHeight + FlumusicSpacing.md;
}
