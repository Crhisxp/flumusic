// ignore: deprecated_member_use
import 'package:flutter/material.dart';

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
    color: FlumusicColors.onSurface,
  );

  static const TextStyle displayLgMobile = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 28.0,
    height: 34.0 / 28.0,
    fontWeight: FontWeight.w700,
    letterSpacing: -0.4,
    color: FlumusicColors.onSurface,
  );

  static const TextStyle headlineLg = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 24.0,
    height: 30.0 / 24.0,
    fontWeight: FontWeight.w700,
    letterSpacing: -0.3,
    color: FlumusicColors.onSurface,
  );

  static const TextStyle headlineMd = TextStyle(
    fontFamily: displayFontFamily,
    fontSize: 20.0,
    height: 26.0 / 20.0,
    fontWeight: FontWeight.w600,
    letterSpacing: -0.2,
    color: FlumusicColors.onSurface,
  );

  static const TextStyle titleMd = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 16.0,
    height: 22.0 / 16.0,
    fontWeight: FontWeight.w600,
    letterSpacing: -0.1,
    color: FlumusicColors.onSurface,
  );

  static const TextStyle bodyMd = TextStyle(
    fontFamily: bodyFontFamily,
    fontSize: 15.0,
    height: 22.0 / 15.0,
    fontWeight: FontWeight.w400,
    letterSpacing: 0.0,
    color: FlumusicColors.onSurface,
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
    color: FlumusicColors.onSurface,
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

/// Material 3 dark theme configuration for Flumusic.
abstract final class FlumusicTheme {
  static ThemeData dark() {
    const ColorScheme colorScheme = ColorScheme.dark(
      primary: FlumusicColors.primary,
      onPrimary: FlumusicColors.onPrimary,
      secondary: FlumusicColors.secondary,
      onSecondary: FlumusicColors.onSecondary,
      tertiary: FlumusicColors.accent,
      onTertiary: FlumusicColors.onAccent,
      error: FlumusicColors.error,
      onError: FlumusicColors.onSurface,
      surface: FlumusicColors.surface,
      onSurface: FlumusicColors.onSurface,
      onSurfaceVariant: FlumusicColors.onSurfaceVariant,
      surfaceContainerLow: FlumusicColors.surfaceContainerLow,
      surfaceContainer: FlumusicColors.surfaceContainer,
      outline: FlumusicColors.glassBorder,
    );

    final TextTheme textTheme = TextTheme(
      displayLarge: FlumusicTypography.displayLg,
      displayMedium: FlumusicTypography.displayLgMobile,
      headlineLarge: FlumusicTypography.headlineLg,
      headlineMedium: FlumusicTypography.headlineMd,
      titleMedium: FlumusicTypography.titleMd,
      bodyLarge: FlumusicTypography.bodyMd,
      bodyMedium: FlumusicTypography.bodyMd,
      bodySmall: FlumusicTypography.bodySm,
      labelLarge: FlumusicTypography.labelMd,
      labelMedium: FlumusicTypography.labelMd,
      labelSmall: FlumusicTypography.labelSm,
    );

    final OutlinedBorder buttonShape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(FlumusicRadius.full),
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.dark,
      colorScheme: colorScheme,
      scaffoldBackgroundColor: FlumusicColors.obsidian,
      fontFamily: FlumusicTypography.bodyFontFamily,
      textTheme: textTheme,
      iconTheme: const IconThemeData(color: FlumusicColors.onSurface),
      dividerTheme: const DividerThemeData(
        color: FlumusicColors.glassBorder,
        thickness: 1.0,
        space: 1.0,
      ),
      cardTheme: CardThemeData(
        color: FlumusicColors.surfaceContainerLow,
        elevation: 0.0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          side: const BorderSide(color: FlumusicColors.glassBorder),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: FlumusicColors.primary,
          foregroundColor: FlumusicColors.onPrimary,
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
          side: const BorderSide(color: FlumusicColors.glassBorder),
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
