// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show SystemUiOverlayStyle;

import '../state/visual_preferences_service.dart' show AppThemeMode;
import 'flumusic_tokens.dart';

/// Typography scale and font feature helpers for Flumusic.
///
/// Bundled offline-first via SIL OFL static `.ttf` weights in `assets/fonts/`
/// (`Red Hat Text` for display/headlines, `Instrument Sans` for body/chrome).
abstract final class FlumusicTypography {
  static const String displayFontFamily = 'Red Hat Text';
  static const String bodyFontFamily = 'Instrument Sans';

  static const List<FontFeature> tabularFigures = <FontFeature>[
    FontFeature.tabularFigures(),
  ];

  /// Returns [base] with tabular figure numerals enabled for aligned counters.
  static TextStyle tabular(TextStyle base) =>
      base.copyWith(fontFeatures: tabularFigures);

  static const TextStyle displayLg = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 34.0,
    height: 40.0 / 34.0,
    fontWeight: FontWeight.w700,
    letterSpacing: -0.5,
  );

  static const TextStyle displayLgMobile = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 28.0,
    height: 34.0 / 28.0,
    fontWeight: FontWeight.w700,
    letterSpacing: -0.4,
  );

  static const TextStyle headlineLg = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 24.0,
    height: 30.0 / 24.0,
    fontWeight: FontWeight.w700,
    letterSpacing: -0.3,
  );

  static const TextStyle headlineMd = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 20.0,
    height: 26.0 / 20.0,
    fontWeight: FontWeight.w600,
    letterSpacing: -0.2,
  );

  static const TextStyle titleMd = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 16.0,
    height: 22.0 / 16.0,
    fontWeight: FontWeight.w600,
    letterSpacing: -0.1,
  );

  static const TextStyle bodyMd = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 15.0,
    height: 22.0 / 15.0,
    fontWeight: FontWeight.w400,
    letterSpacing: 0.0,
  );

  static const TextStyle bodySm = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 13.0,
    height: 18.0 / 13.0,
    fontWeight: FontWeight.w500,
    letterSpacing: 0.0,
    color: FlumusicColors.onSurfaceVariant,
  );

  static const TextStyle labelMd = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 12.0,
    height: 16.0 / 12.0,
    fontWeight: FontWeight.w600,
    letterSpacing: 0.2,
  );

  static const TextStyle labelSm = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 12.0,
    height: 14.0 / 12.0,
    fontWeight: FontWeight.w500,
    letterSpacing: 0.3,
    color: FlumusicColors.onSurfaceVariant,
  );
}

/// Material 3 theme configurations for Flumusic (`dark`, `amoled`, `light`).
abstract final class FlumusicTheme {
  /// Returns the status/navigation bar [SystemUiOverlayStyle] matching [brightness]:
  /// - [Brightness.light]: dark icons over transparent light surfaces.
  /// - [Brightness.dark]: white icons over dark/AMOLED or immersive artwork surfaces.
  static SystemUiOverlayStyle overlayStyleFor(Brightness brightness) {
    if (brightness == Brightness.light) {
      return const SystemUiOverlayStyle(
        statusBarColor: Colors.transparent,
        statusBarIconBrightness: Brightness.dark,
        statusBarBrightness: Brightness.light,
        systemNavigationBarColor: Colors.transparent,
        systemNavigationBarIconBrightness: Brightness.dark,
      );
    }
    return const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.light,
      statusBarBrightness: Brightness.dark,
      systemNavigationBarColor: Colors.transparent,
      systemNavigationBarIconBrightness: Brightness.light,
    );
  }

  static ThemeData dark({Color accent = FlumusicColors.accent}) => _buildDark(
        surface: FlumusicColors.surface,
        surfaceContainerLow: FlumusicColors.surfaceContainerLow,
        surfaceContainer: FlumusicColors.surfaceContainer,
        outline: FlumusicColors.glassBorder,
        accent: accent,
      );

  static ThemeData amoled({Color accent = FlumusicColors.accent}) => _buildDark(
        surface: FlumusicAmoledColors.surface,
        surfaceContainerLow: FlumusicAmoledColors.surfaceContainerLow,
        surfaceContainer: FlumusicAmoledColors.surfaceContainer,
        outline: FlumusicAmoledColors.outline,
        accent: accent,
      );

  static ThemeData light({Color accent = FlumusicColors.accent}) {
    const ColorScheme baseLight = ColorScheme.light(
      primary: FlumusicLightColors.onSurface,
      onPrimary: FlumusicLightColors.surfaceContainerLow,
      secondary: FlumusicLightColors.onSurfaceVariant,
      onSecondary: FlumusicLightColors.surfaceContainerLow,
      error: FlumusicColors.error,
      onError: FlumusicColors.onSurface,
      surface: FlumusicLightColors.surface,
      onSurface: FlumusicLightColors.onSurface,
      onSurfaceVariant: FlumusicLightColors.onSurfaceVariant,
      surfaceContainerLow: FlumusicLightColors.surfaceContainerLow,
      surfaceContainer: FlumusicLightColors.surfaceContainer,
      outline: FlumusicLightColors.outline,
    );
    final ColorScheme colorScheme = baseLight.copyWith(tertiary: accent);

    final TextTheme textTheme = TextTheme(
      displayLarge: FlumusicTypography.displayLg
          .copyWith(color: FlumusicLightColors.onSurface),
      displayMedium: FlumusicTypography.displayLgMobile
          .copyWith(color: FlumusicLightColors.onSurface),
      headlineLarge: FlumusicTypography.headlineLg
          .copyWith(color: FlumusicLightColors.onSurface),
      headlineMedium: FlumusicTypography.headlineMd
          .copyWith(color: FlumusicLightColors.onSurface),
      titleMedium: FlumusicTypography.titleMd
          .copyWith(color: FlumusicLightColors.onSurface),
      bodyLarge: FlumusicTypography.bodyMd
          .copyWith(color: FlumusicLightColors.onSurface),
      bodyMedium: FlumusicTypography.bodyMd
          .copyWith(color: FlumusicLightColors.onSurface),
      bodySmall: FlumusicTypography.bodySm
          .copyWith(color: FlumusicLightColors.onSurfaceVariant),
      labelLarge: FlumusicTypography.labelMd
          .copyWith(color: FlumusicLightColors.onSurface),
      labelMedium: FlumusicTypography.labelMd
          .copyWith(color: FlumusicLightColors.onSurface),
      labelSmall: FlumusicTypography.labelSm
          .copyWith(color: FlumusicLightColors.onSurfaceVariant),
    );

    final OutlinedBorder buttonShape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(FlumusicRadius.full),
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.light,
      colorScheme: colorScheme,
      scaffoldBackgroundColor: FlumusicLightColors.surface,
      fontFamily: FlumusicTypography.bodyFontFamily,
      textTheme: textTheme,
      iconTheme: const IconThemeData(color: FlumusicLightColors.onSurface),
      dividerTheme: const DividerThemeData(
        color: FlumusicLightColors.outline,
        thickness: 1.0,
        space: 1.0,
      ),
      cardTheme: CardThemeData(
        color: FlumusicLightColors.surfaceContainerLow,
        elevation: 0.0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          side: const BorderSide(color: FlumusicLightColors.outline),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: accent,
          foregroundColor: FlumusicColors.onSurface,
          textStyle: FlumusicTypography.labelMd,
          shape: buttonShape,
          elevation: 0.0,
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.lg,
            vertical: FlumusicSpacing.smMd,
          ),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          foregroundColor: FlumusicLightColors.onSurface,
          textStyle: FlumusicTypography.labelMd,
          side: const BorderSide(color: FlumusicLightColors.outline),
          shape: buttonShape,
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.lg,
            vertical: FlumusicSpacing.smMd,
          ),
        ),
      ),
      textButtonTheme: TextButtonThemeData(
        style: TextButton.styleFrom(
          foregroundColor: FlumusicLightColors.onSurfaceVariant,
          textStyle: FlumusicTypography.labelMd,
          shape: buttonShape,
        ),
      ),
    );
  }

  static ThemeData resolve({
    required AppThemeMode mode,
    required Brightness platformBrightness,
    Color accent = FlumusicColors.accent,
  }) {
    return switch (mode) {
      AppThemeMode.amoled => amoled(accent: accent),
      AppThemeMode.light => light(accent: accent),
      AppThemeMode.dark => dark(accent: accent),
      AppThemeMode.system => platformBrightness == Brightness.light
          ? light(accent: accent)
          : dark(accent: accent),
    };
  }

  static ThemeData _buildDark({
    required Color surface,
    required Color surfaceContainerLow,
    required Color surfaceContainer,
    required Color outline,
    required Color accent,
  }) {
    final ColorScheme colorScheme = ColorScheme.dark(
      primary: FlumusicColors.primary,
      onPrimary: surface,
      secondary: FlumusicColors.secondary,
      onSecondary: surface,
      tertiary: accent,
      onTertiary: FlumusicColors.onAccent,
      error: FlumusicColors.error,
      onError: FlumusicColors.onSurface,
      surface: surface,
      onSurface: FlumusicColors.onSurface,
      onSurfaceVariant: FlumusicColors.onSurfaceVariant,
      surfaceContainerLow: surfaceContainerLow,
      surfaceContainer: surfaceContainer,
      outline: outline,
    );

    final TextTheme textTheme = TextTheme(
      displayLarge: FlumusicTypography.displayLg
          .copyWith(color: FlumusicColors.onSurface),
      displayMedium: FlumusicTypography.displayLgMobile
          .copyWith(color: FlumusicColors.onSurface),
      headlineLarge: FlumusicTypography.headlineLg
          .copyWith(color: FlumusicColors.onSurface),
      headlineMedium: FlumusicTypography.headlineMd
          .copyWith(color: FlumusicColors.onSurface),
      titleMedium: FlumusicTypography.titleMd
          .copyWith(color: FlumusicColors.onSurface),
      bodyLarge: FlumusicTypography.bodyMd
          .copyWith(color: FlumusicColors.onSurface),
      bodyMedium: FlumusicTypography.bodyMd
          .copyWith(color: FlumusicColors.onSurface),
      bodySmall: FlumusicTypography.bodySm
          .copyWith(color: FlumusicColors.onSurfaceVariant),
      labelLarge: FlumusicTypography.labelMd
          .copyWith(color: FlumusicColors.onSurface),
      labelMedium: FlumusicTypography.labelMd
          .copyWith(color: FlumusicColors.onSurface),
      labelSmall: FlumusicTypography.labelSm
          .copyWith(color: FlumusicColors.onSurfaceVariant),
    );

    final OutlinedBorder buttonShape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(FlumusicRadius.full),
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.dark,
      colorScheme: colorScheme,
      scaffoldBackgroundColor: surface,
      fontFamily: FlumusicTypography.bodyFontFamily,
      textTheme: textTheme,
      iconTheme: const IconThemeData(color: FlumusicColors.onSurface),
      dividerTheme: DividerThemeData(
        color: outline,
        thickness: 1.0,
        space: 1.0,
      ),
      cardTheme: CardThemeData(
        color: surfaceContainerLow,
        elevation: 0.0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          side: BorderSide(color: outline),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: FlumusicColors.primary,
          foregroundColor: surface,
          textStyle: FlumusicTypography.labelMd,
          shape: buttonShape,
          elevation: 0.0,
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.lg,
            vertical: FlumusicSpacing.smMd,
          ),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          foregroundColor: FlumusicColors.onSurface,
          textStyle: FlumusicTypography.labelMd,
          side: BorderSide(color: outline),
          shape: buttonShape,
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.lg,
            vertical: FlumusicSpacing.smMd,
          ),
        ),
      ),
      textButtonTheme: TextButtonThemeData(
        style: TextButton.styleFrom(
          foregroundColor: FlumusicColors.onSurfaceVariant,
          textStyle: FlumusicTypography.labelMd,
          shape: buttonShape,
        ),
      ),
    );
  }
}

/// Forces dark Material theme and light status bar icons on immersive artwork
/// surfaces (`NowPlayingScreen`, `SyncedLyricsScreen`) even when the global
/// app theme is [AppThemeMode.light].
class ForceDarkContent extends StatelessWidget {
  const ForceDarkContent({
    super.key,
    this.accent,
    required this.child,
  });

  final Color? accent;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final Color resolvedAccent = accent ?? Theme.of(context).colorScheme.tertiary;
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: FlumusicTheme.overlayStyleFor(Brightness.dark),
      child: Theme(
        data: FlumusicTheme.dark(accent: resolvedAccent),
        child: child,
      ),
    );
  }
}
