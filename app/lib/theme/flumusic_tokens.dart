import 'dart:ui' show Brightness, lerpDouble;

import 'package:flutter/widgets.dart';

import '../state/visual_preferences_service.dart' show AppThemeMode;

/// Core color tokens for the Flumusic dark obsidian design system.
abstract final class FlumusicColors {
  static const Color obsidian = Color(0xFF0B0B0F);
  static const Color surface = Color(0xFF0B0B0F);
  static const Color surfaceContainerLow = Color(0xFF14141A);
  static const Color surfaceContainer = Color(0xFF1C1C24);
  static const Color onSurface = Color(0xFFFFFFFF);
  static const Color onSurfaceVariant = Color(0xFFB3B3BE);

  /// WCAG AA (>= 4.5:1) muted cool-slate text token across all dark surfaces:
  /// 5.25:1 on [surface], 4.90:1 on [surfaceContainerLow], 4.52:1 on
  /// [surfaceContainer].
  static const Color muted = Color(0xFF83838F);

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

  // Optical & scrim tokens for Liquid Glass chrome, artwork veils, and masks.
  static const Color glassSpecular = onSurface;
  static const Color shadowBase = Color(0xFF000000);
  static const Color maskOpaque = onSurface;
  static const Color maskTransparent = Color(0x00FFFFFF);
  static const Color bannerScrimTop = Color(0x550B0B0F);
  static const Color bannerScrimMid = Color(0xAA0B0B0F);
  static const Color artistBannerFallback = Color(0xFF281924);
  static const Color ambientFallbackSecondary = Color(0xFF4338CA);
  static const Color artworkVeilTop = Color(0x57000000);
  static const Color artworkVeilMid = Color(0x5E000000);
  static const Color artworkVeilBottom = Color(0x66000000);
  static const Color iconPreviewPaper = Color(0xFFF4F1EA);
  static const Color iconPreviewGlyph = Color(0xFF161513);
}

/// Pure-black AMOLED surface tokens (`#000000` base).
abstract final class FlumusicAmoledColors {
  static const Color surface = Color(0xFF000000);
  static const Color surfaceContainerLow = Color(0xFF0A0A0E);
  static const Color surfaceContainer = Color(0xFF121218);
  static const Color onSurface = Color(0xFFFFFFFF);
  static const Color onSurfaceVariant = Color(0xFFB3B3BE);
  static const Color outline = Color(0x1FFFFFFF);
}

/// High-contrast neutral light surface tokens.
abstract final class FlumusicLightColors {
  static const Color surface = Color(0xFFFAFAFC);
  static const Color surfaceContainerLow = Color(0xFFFFFFFF);
  static const Color surfaceContainer = Color(0xFFF0F0F5);
  static const Color onSurface = Color(0xFF111116);
  static const Color onSurfaceVariant = Color(0xFF52525E);
  static const Color muted = Color(0xFF6E6E7A);
  static const Color outline = Color(0x1F000000);
}

/// Disciplined 6-tone obsidian-tinted palette for Search genre browse surfaces.
/// Replaces ad-hoc per-card hex literals while preserving atmospheric variety.
abstract final class FlumusicGenreTones {
  static const Color roseStart = Color(0xFF4A1B3A);
  static const Color roseEnd = Color(0xFF1E121E);
  static const List<Color> rose = <Color>[roseStart, roseEnd];

  static const Color crimsonStart = Color(0xFF4B1E1F);
  static const Color crimsonEnd = Color(0xFF201315);
  static const List<Color> crimson = <Color>[crimsonStart, crimsonEnd];

  static const Color amberStart = Color(0xFF453017);
  static const Color amberEnd = Color(0xFF1E1813);
  static const List<Color> amber = <Color>[amberStart, amberEnd];

  static const Color tealStart = Color(0xFF163B47);
  static const Color tealEnd = Color(0xFF111C22);
  static const List<Color> teal = <Color>[tealStart, tealEnd];

  static const Color emeraldStart = Color(0xFF1B3F30);
  static const Color emeraldEnd = Color(0xFF121D19);
  static const List<Color> emerald = <Color>[emeraldStart, emeraldEnd];

  static const Color indigoStart = Color(0xFF2B244A);
  static const Color indigoEnd = Color(0xFF161523);
  static const List<Color> indigo = <Color>[indigoStart, indigoEnd];
}

/// Corner radius tokens for Flumusic surfaces and controls (8, 14, 16, 18, 22, full).
abstract final class FlumusicRadius {
  static const double sm = 8.0;
  static const double base = 14.0;
  static const double md = 16.0;
  static const double lg = 18.0;
  static const double xl = 22.0;
  static const double full = 9999.0;

  static const BorderRadius smRadius = BorderRadius.all(Radius.circular(8.0));
  static const BorderRadius baseRadius = BorderRadius.all(Radius.circular(14.0));
  static const BorderRadius mdRadius = BorderRadius.all(Radius.circular(16.0));
  static const BorderRadius lgRadius = BorderRadius.all(Radius.circular(18.0));
  static const BorderRadius xlRadius = BorderRadius.all(Radius.circular(22.0));
  static const BorderRadius fullRadius = BorderRadius.all(Radius.circular(9999.0));
}

/// 4dp-based spacing scale tokens for Flumusic layouts.
abstract final class FlumusicSpacing {
  static const double xs = 4.0;
  static const double sm = 8.0;
  static const double smMd = 12.0;
  static const double md = 16.0;
  static const double mdLg = 20.0;
  static const double lg = 24.0;
  static const double xl = 32.0;
  static const double xxl = 40.0;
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

/// Calibrated Liquid Glass v2 optical lens preset for a given theme appearance
/// (`dark`, `amoled`, or `light`).
@immutable
class LiquidGlassThemePreset {
  const LiquidGlassThemePreset({
    required this.name,
    required this.isLightTheme,
    required this.tintColor,
    required this.minTintAlpha,
    required this.maxTintAlpha,
    required this.minBlurSigma,
    required this.maxBlurSigma,
    required this.saturation,
    required this.vibrance,
    required this.bevelWidthDp,
    required this.clearRefractDp,
    required this.tintedRefractDp,
    required this.clearChromaDp,
    required this.tintedChromaDp,
    required this.magnification,
    required this.mirrorReflectivity,
    required this.rimIntensity,
    required this.secondaryRimRatio,
    required this.innerCausticAlpha,
    required this.ambientShadowAlpha,
    required this.contactShadowAlpha,
    required this.ambientShadowBlur,
    required this.ambientShadowOffsetY,
    required this.contactShadowBlur,
    required this.scrollEdgeFadeColor,
    required this.scrollEdgeFadeMaxAlpha,
    required this.foregroundPrimaryColor,
    required this.foregroundSecondaryColor,
    required this.normalSurfaceColor,
    required this.normalBorderColor,
  });

  final String name;
  final bool isLightTheme;
  final Color tintColor;
  final double minTintAlpha;
  final double maxTintAlpha;
  final double minBlurSigma;
  final double maxBlurSigma;
  final double saturation;
  final double vibrance;
  final double bevelWidthDp;
  final double clearRefractDp;
  final double tintedRefractDp;
  final double clearChromaDp;
  final double tintedChromaDp;
  final double magnification;
  final double mirrorReflectivity;
  final double rimIntensity;
  final double secondaryRimRatio;
  final double innerCausticAlpha;
  final double ambientShadowAlpha;
  final double contactShadowAlpha;
  final double ambientShadowBlur;
  final double ambientShadowOffsetY;
  final double contactShadowBlur;
  final Color scrollEdgeFadeColor;
  final double scrollEdgeFadeMaxAlpha;
  final Color foregroundPrimaryColor;
  final Color foregroundSecondaryColor;
  final Color normalSurfaceColor;
  final Color normalBorderColor;

  /// Subtle legibility shadows for text and icons sitting over transparent
  /// optical glass (dark contact drop shadow on Dark/AMOLED; luminous halo on
  /// Light) so foreground chrome stays crisp over bright or dark artwork.
  List<Shadow> get contentShadows => isLightTheme
      ? FlumusicGlassPresets.lightContentShadows
      : FlumusicGlassPresets.darkContentShadows;

  /// Interpolates optical backdrop blur sigma across `tintLevel` (`0.0` Clear → `1.0` Tinted).
  double blurSigmaFor(double tintLevel) =>
      lerpDouble(minBlurSigma, maxBlurSigma, tintLevel.clamp(0.0, 1.0))!;

  /// Interpolates tint fill alpha across `tintLevel` (`0.0` Clear → `1.0` Tinted).
  double tintAlphaFor(double tintLevel) =>
      lerpDouble(minTintAlpha, maxTintAlpha, tintLevel.clamp(0.0, 1.0))!;

  /// Interpolates lens refraction strength (dp) across `tintLevel`.
  double refractDpFor(double tintLevel) =>
      lerpDouble(clearRefractDp, tintedRefractDp, tintLevel.clamp(0.0, 1.0))!;

  /// Interpolates bevel chromatic dispersion offset (dp) across `tintLevel`.
  double chromaDpFor(double tintLevel) =>
      lerpDouble(clearChromaDp, tintedChromaDp, tintLevel.clamp(0.0, 1.0))!;
}

/// Curated Liquid Glass v2 optical presets for Dark, AMOLED, and Light themes.
/// Calibrated for crystal-clear lens transparency (minimal blur & tint veil),
/// convex micro-magnification, Snell bevel refraction, and mirror-like grazing
/// Fresnel reflections.
abstract final class FlumusicGlassPresets {
  /// Subtle dark legibility shadows for white text/icons over clear dark glass.
  static const List<Shadow> darkContentShadows = <Shadow>[
    Shadow(
      color: Color(0x8C000000),
      blurRadius: 4.0,
      offset: Offset(0.0, 1.0),
    ),
    Shadow(
      color: Color(0x47000000),
      blurRadius: 10.0,
      offset: Offset(0.0, 2.0),
    ),
  ];

  /// Subtle luminous halo shadows for dark text/icons over clear light glass.
  static const List<Shadow> lightContentShadows = <Shadow>[
    Shadow(
      color: Color(0xB3FFFFFF),
      blurRadius: 3.5,
      offset: Offset(0.0, 0.5),
    ),
    Shadow(
      color: Color(0x59FFFFFF),
      blurRadius: 8.0,
      offset: Offset(0.0, 1.0),
    ),
  ];

  static const LiquidGlassThemePreset dark = LiquidGlassThemePreset(
    name: 'dark',
    isLightTheme: false,
    tintColor: Color(0xFF0D0D14),
    minTintAlpha: 0.03,
    maxTintAlpha: 0.08,
    minBlurSigma: 0.0,
    maxBlurSigma: 1.60,
    saturation: 1.36,
    vibrance: 0.24,
    bevelWidthDp: 18.5,
    clearRefractDp: 14.0,
    tintedRefractDp: 9.5,
    clearChromaDp: 1.45,
    tintedChromaDp: 0.85,
    magnification: 0.045,
    mirrorReflectivity: 0.88,
    rimIntensity: 0.74,
    secondaryRimRatio: 0.58,
    innerCausticAlpha: 0.13,
    ambientShadowAlpha: 0.34,
    contactShadowAlpha: 0.24,
    ambientShadowBlur: 14.0,
    ambientShadowOffsetY: 6.0,
    contactShadowBlur: 3.0,
    scrollEdgeFadeColor: FlumusicColors.obsidian,
    scrollEdgeFadeMaxAlpha: 0.30,
    foregroundPrimaryColor: FlumusicColors.onSurface,
    foregroundSecondaryColor: FlumusicColors.onSurfaceVariant,
    normalSurfaceColor: FlumusicColors.surfaceContainer,
    normalBorderColor: Color(0x14FFFFFF),
  );

  static const LiquidGlassThemePreset amoled = LiquidGlassThemePreset(
    name: 'amoled',
    isLightTheme: false,
    tintColor: Color(0xFF050508),
    minTintAlpha: 0.035,
    maxTintAlpha: 0.08,
    minBlurSigma: 0.0,
    maxBlurSigma: 1.50,
    saturation: 1.40,
    vibrance: 0.26,
    bevelWidthDp: 19.5,
    clearRefractDp: 14.8,
    tintedRefractDp: 10.0,
    clearChromaDp: 1.55,
    tintedChromaDp: 0.90,
    magnification: 0.050,
    mirrorReflectivity: 0.94,
    rimIntensity: 0.80,
    secondaryRimRatio: 0.62,
    innerCausticAlpha: 0.14,
    ambientShadowAlpha: 0.42,
    contactShadowAlpha: 0.30,
    ambientShadowBlur: 12.0,
    ambientShadowOffsetY: 5.0,
    contactShadowBlur: 2.5,
    scrollEdgeFadeColor: FlumusicAmoledColors.surface,
    scrollEdgeFadeMaxAlpha: 0.36,
    foregroundPrimaryColor: FlumusicAmoledColors.onSurface,
    foregroundSecondaryColor: FlumusicAmoledColors.onSurfaceVariant,
    normalSurfaceColor: FlumusicAmoledColors.surfaceContainer,
    normalBorderColor: FlumusicAmoledColors.outline,
  );

  static const LiquidGlassThemePreset light = LiquidGlassThemePreset(
    name: 'light',
    isLightTheme: true,
    tintColor: Color(0xFFFFFFFF),
    minTintAlpha: 0.05,
    maxTintAlpha: 0.11,
    minBlurSigma: 0.25,
    maxBlurSigma: 1.50,
    saturation: 1.22,
    vibrance: 0.16,
    bevelWidthDp: 18.0,
    clearRefractDp: 12.8,
    tintedRefractDp: 8.6,
    clearChromaDp: 1.10,
    tintedChromaDp: 0.60,
    magnification: 0.042,
    mirrorReflectivity: 0.86,
    rimIntensity: 0.90,
    secondaryRimRatio: 0.54,
    innerCausticAlpha: 0.16,
    ambientShadowAlpha: 0.07,
    contactShadowAlpha: 0.04,
    ambientShadowBlur: 18.0,
    ambientShadowOffsetY: 5.0,
    contactShadowBlur: 2.5,
    scrollEdgeFadeColor: FlumusicLightColors.surface,
    scrollEdgeFadeMaxAlpha: 0.22,
    foregroundPrimaryColor: FlumusicLightColors.onSurface,
    foregroundSecondaryColor: FlumusicLightColors.onSurfaceVariant,
    normalSurfaceColor: FlumusicLightColors.surfaceContainerLow,
    normalBorderColor: FlumusicLightColors.outline,
  );

  static LiquidGlassThemePreset resolve({
    required AppThemeMode themeMode,
    required Brightness brightness,
  }) {
    return switch (themeMode) {
      AppThemeMode.amoled => amoled,
      AppThemeMode.light => light,
      AppThemeMode.dark => dark,
      AppThemeMode.system =>
        brightness == Brightness.light ? light : dark,
    };
  }
}
