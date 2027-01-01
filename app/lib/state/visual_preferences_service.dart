import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';

/// Default Clear ↔ Tinted interpolation level (`0.0` = Clear, `1.0` = Tinted).
const double kDefaultGlassTintLevel = 0.45;

/// Default ARGB accent color (matches `FlumusicColors.accent`).
const int kDefaultAccentColorArgb = 0xFFFF375F;

/// Curated accent color swatches selectable in Settings.
const List<({String id, String label, int argb})> kFlumusicAccentSwatches =
    <({String id, String label, int argb})>[
  (id: 'coral', label: 'Coral', argb: 0xFFFF375F),
  (id: 'green', label: 'Verde', argb: 0xFF1ED760),
  (id: 'blue', label: 'Azul', argb: 0xFF3B82F6),
  (id: 'violet', label: 'Violeta', argb: 0xFFA855F7),
  (id: 'orange', label: 'Naranja', argb: 0xFFF97316),
  (id: 'teal', label: 'Turquesa', argb: 0xFF14B8A6),
  (id: 'amber', label: 'Ámbar', argb: 0xFFEAB308),
  (id: 'rose', label: 'Rosa', argb: 0xFFE11D48),
];

/// Global theme brightness & surface mode selectable in Settings.
enum AppThemeMode {
  system('system', 'Sistema'),
  dark('dark', 'Oscuro'),
  amoled('amoled', 'AMOLED (Negro puro)'),
  light('light', 'Claro');

  const AppThemeMode(this.storageKey, this.label);

  final String storageKey;
  final String label;

  static AppThemeMode fromStorageKey(Object? raw) {
    if (raw is String) {
      switch (raw) {
        case 'system':
          return AppThemeMode.system;
        case 'dark':
          return AppThemeMode.dark;
        case 'amoled':
        case 'pure_black':
          return AppThemeMode.amoled;
        case 'light':
          return AppThemeMode.light;
      }
    }
    return AppThemeMode.dark;
  }
}

/// Empty string means follow the device system language for lyrics translation.
const String kSystemLyricsTranslationLang = '';

/// Display mode for romanized lyrics inside `SyncedLyricsScreen`:
/// - [stacked]: Shows original lyric line with romanization underneath.
/// - [romanizedOnly]: Replaces the main synchronized line with the romanized
///   text for direct singing while preserving active-line synchronization.
enum LyricsRomanizationDisplayMode {
  stacked('stacked', 'Original + Romanizado'),
  romanizedOnly('romanized_only', 'Solo Romanizado');

  const LyricsRomanizationDisplayMode(this.storageKey, this.label);

  final String storageKey;
  final String label;

  static LyricsRomanizationDisplayMode fromStorageKey(Object? raw) {
    if (raw is String) {
      switch (raw) {
        case 'romanized_only':
        case 'romanizedOnly':
          return LyricsRomanizationDisplayMode.romanizedOnly;
        case 'stacked':
          return LyricsRomanizationDisplayMode.stacked;
      }
    }
    return LyricsRomanizationDisplayMode.stacked;
  }
}

/// Curated target languages for lyrics translation.
const List<({String code, String label})> kFlumusicLyricsTranslationLanguages =
    <({String code, String label})>[
  (code: '', label: 'Seguir idioma del sistema'),
  (code: 'es', label: 'Español'),
  (code: 'en', label: 'Inglés'),
  (code: 'pt', label: 'Portugués'),
  (code: 'fr', label: 'Francés'),
  (code: 'de', label: 'Alemán'),
  (code: 'it', label: 'Italiano'),
  (code: 'ja', label: 'Japonés'),
  (code: 'ko', label: 'Coreano'),
  (code: 'zh-CN', label: 'Chino'),
];

/// Returns a human-readable label for a lyrics translation language code.
String lyricsTranslationLangLabel(String code) {
  for (final ({String code, String label}) item
      in kFlumusicLyricsTranslationLanguages) {
    if (item.code == code) {
      return item.label;
    }
  }
  return code.isEmpty ? 'Seguir idioma del sistema' : code.toUpperCase();
}

/// Default content region code (`'ZZ'` = Global discovery & charts).
const String kDefaultRecommendationCountryCode = 'ZZ';

/// Two-mode visual surface style selectable in Settings:
/// - [liquidGlass]: Apple Music / iOS 26-inspired Liquid Glass applied strictly
///   to floating chrome (`MiniPlayer`, bottom dock, modal sheets, and the active
///   media switcher) with calibrated blur, luminance-preserving saturation,
///   diagonal specular rim, and subtle internal lens glow.
/// - [normal]: Ultra-clean opaque dark surfaces with zero `BackdropFilter` and
///   zero specular rim painter for crisp clarity and lowest GPU usage.
enum FlumusicVisualStyle {
  liquidGlass('liquid_glass', 'Liquid Glass'),
  normal('normal', 'Normal');

  const FlumusicVisualStyle(this.storageKey, this.label);

  final String storageKey;
  final String label;

  /// Whether this style enables translucent Liquid Glass on floating chrome.
  bool get usesGlass => this == FlumusicVisualStyle.liquidGlass;

  static FlumusicVisualStyle fromStorageKey(Object? raw) {
    if (raw is String) {
      switch (raw) {
        case 'liquid_glass':
        case 'ultra': // Legacy v0.2/M9-A storage key migration.
          return FlumusicVisualStyle.liquidGlass;
        case 'normal':
        case 'dark_solid': // Legacy storage key migration.
        case 'standard': // Removed intermediate blur mode migrates to normal.
        case 'motion_blur':
          return FlumusicVisualStyle.normal;
      }
    }
    return FlumusicVisualStyle.liquidGlass;
  }
}

/// Two-mode backdrop selectable in Settings for Now Playing & Synced Lyrics:
/// - [square]: Clean static tonal wash derived from the album palette with the
///   square artwork as the focal anchor.
/// - [rotating]: Apple Music-inspired oversized (`~2.0x`), softly blurred cover
///   art rotating very slowly inside a `ClipRect` + `RepaintBoundary` so corners
///   and edges are never visible.
enum PlayerBackgroundStyle {
  square('square', 'Cuadrado'),
  rotating('rotating', 'Rotativo (Apple Music)');

  const PlayerBackgroundStyle(this.storageKey, this.label);

  final String storageKey;
  final String label;

  bool get isRotating => this == PlayerBackgroundStyle.rotating;

  static PlayerBackgroundStyle fromStorageKey(Object? raw) {
    if (raw is String) {
      switch (raw) {
        case 'square':
        case 'static':
          return PlayerBackgroundStyle.square;
        case 'rotating':
        case 'dynamic':
        case 'apple_music':
          return PlayerBackgroundStyle.rotating;
      }
    }
    return PlayerBackgroundStyle.square;
  }
}

/// Supported content regions displayed in Settings → Fuentes y Cuenta.
const List<({String code, String label})> kFlumusicRecommendationRegions =
    <({String code, String label})>[
  (code: 'ZZ', label: 'Global'),
  (code: 'PE', label: 'Perú'),
  (code: 'JP', label: 'Japón'),
  (code: 'KR', label: 'Corea del Sur'),
  (code: 'US', label: 'Estados Unidos'),
  (code: 'MX', label: 'México'),
  (code: 'ES', label: 'España'),
  (code: 'AR', label: 'Argentina'),
  (code: 'CO', label: 'Colombia'),
  (code: 'CL', label: 'Chile'),
  (code: 'GB', label: 'Reino Unido'),
  (code: 'BR', label: 'Brasil'),
  (code: 'FR', label: 'Francia'),
  (code: 'DE', label: 'Alemania'),
];

/// Normalizes an arbitrary region code to `'ZZ'` (Global) or a 2-letter
/// uppercase ISO country code, defaulting to [kDefaultRecommendationCountryCode] (`'ZZ'`).
String normalizeRecommendationCountryCode(Object? raw) {
  if (raw is String) {
    final String upper = raw.trim().toUpperCase();
    if (upper == 'GLOBAL' || upper == 'ZZ') {
      return kDefaultRecommendationCountryCode;
    }
    if (upper.length == 2 && RegExp(r'^[A-Z]{2}$').hasMatch(upper)) {
      return upper;
    }
  }
  return kDefaultRecommendationCountryCode;
}

/// Manages persisted lightweight visual & UX preferences ([FlumusicVisualStyle],
/// [PlayerBackgroundStyle], `glassTintLevel` Clear ↔ Tinted, `scrollLongText`,
/// and `countryCode` for regional Home recommendations).
class VisualPreferencesService extends ChangeNotifier {
  VisualPreferencesService({
    Directory? storageDirectory,
    FlumusicVisualStyle initialVisualStyle = FlumusicVisualStyle.liquidGlass,
    PlayerBackgroundStyle? initialPlayerBackgroundStyle,
    bool? initialDynamicLyricsBackground,
    double initialGlassTintLevel = kDefaultGlassTintLevel,
    bool initialScrollLongText = true,
    String initialCountryCode = kDefaultRecommendationCountryCode,
    AppThemeMode initialThemeMode = AppThemeMode.dark,
    bool initialDynamicAccentFromArtwork = false,
    int initialAccentColorArgb = kDefaultAccentColorArgb,
    bool initialAutoRomanizeLyrics = false,
    bool initialAutoTranslateLyrics = false,
    String initialLyricsTranslationLang = kSystemLyricsTranslationLang,
    LyricsRomanizationDisplayMode initialLyricsRomanizationDisplayMode =
        LyricsRomanizationDisplayMode.stacked,
  })  : _baseDirectory = storageDirectory,
        _visualStyle = initialVisualStyle,
        _playerBackgroundStyle = initialPlayerBackgroundStyle ??
            (initialDynamicLyricsBackground == true
                ? PlayerBackgroundStyle.rotating
                : PlayerBackgroundStyle.square),
        _glassTintLevel = initialGlassTintLevel.clamp(0.0, 1.0),
        _scrollLongText = initialScrollLongText,
        _countryCode = normalizeRecommendationCountryCode(initialCountryCode),
        _themeMode = initialThemeMode,
        _dynamicAccentFromArtwork = initialDynamicAccentFromArtwork,
        _accentColorArgb = initialAccentColorArgb,
        _autoRomanizeLyrics = initialAutoRomanizeLyrics,
        _autoTranslateLyrics = initialAutoTranslateLyrics,
        _lyricsTranslationLang = initialLyricsTranslationLang.trim(),
        _lyricsRomanizationDisplayMode = initialLyricsRomanizationDisplayMode;

  Directory? _baseDirectory;
  FlumusicVisualStyle _visualStyle;
  PlayerBackgroundStyle _playerBackgroundStyle;
  double _glassTintLevel;
  bool _scrollLongText;
  String _countryCode;
  AppThemeMode _themeMode;
  bool _dynamicAccentFromArtwork;
  int _accentColorArgb;
  bool _autoRomanizeLyrics;
  bool _autoTranslateLyrics;
  String _lyricsTranslationLang;
  LyricsRomanizationDisplayMode _lyricsRomanizationDisplayMode;
  bool _disposed = false;

  FlumusicVisualStyle get visualStyle => _visualStyle;
  PlayerBackgroundStyle get playerBackgroundStyle => _playerBackgroundStyle;
  bool get dynamicLyricsBackground => _playerBackgroundStyle.isRotating;
  double get glassTintLevel => _glassTintLevel;
  bool get scrollLongText => _scrollLongText;
  String get countryCode => _countryCode;
  AppThemeMode get themeMode => _themeMode;
  bool get dynamicAccentFromArtwork => _dynamicAccentFromArtwork;
  int get accentColorArgb => _accentColorArgb;
  Color get accentColor => Color(_accentColorArgb);
  bool get autoRomanizeLyrics => _autoRomanizeLyrics;
  bool get autoTranslateLyrics => _autoTranslateLyrics;
  String get lyricsTranslationLang => _lyricsTranslationLang;
  LyricsRomanizationDisplayMode get lyricsRomanizationDisplayMode =>
      _lyricsRomanizationDisplayMode;

  File? get _prefsFile {
    final Directory? base = _baseDirectory;
    if (base == null) {
      return null;
    }
    return File('${base.path}${Platform.pathSeparator}visual_prefs.json');
  }

  /// Loads previously persisted preferences from [storageDir] if available.
  Future<void> initialize({Directory? storageDir}) async {
    if (storageDir != null) {
      _baseDirectory = storageDir;
    }
    final File? file = _prefsFile;
    if (file == null || !file.existsSync()) {
      return;
    }
    try {
      final Object? decoded = jsonDecode(file.readAsStringSync());
      if (decoded is Map<Object?, Object?>) {
        _visualStyle =
            FlumusicVisualStyle.fromStorageKey(decoded['visualStyle']);
        final Object? rawBgStyle = decoded['playerBackgroundStyle'];
        if (rawBgStyle is String) {
          _playerBackgroundStyle =
              PlayerBackgroundStyle.fromStorageKey(rawBgStyle);
        } else {
          final Object? rawDynamic = decoded['dynamicLyricsBackground'];
          if (rawDynamic is bool) {
            _playerBackgroundStyle = rawDynamic
                ? PlayerBackgroundStyle.rotating
                : PlayerBackgroundStyle.square;
          }
        }
        final Object? rawTint = decoded['glassTintLevel'];
        if (rawTint is num && rawTint.isFinite) {
          _glassTintLevel = rawTint.toDouble().clamp(0.0, 1.0);
        }
        final Object? rawScroll = decoded['scrollLongText'];
        if (rawScroll is bool) {
          _scrollLongText = rawScroll;
        }
        final Object? rawCountry = decoded['countryCode'];
        if (rawCountry is String) {
          _countryCode = normalizeRecommendationCountryCode(rawCountry);
        }
        final Object? rawThemeMode = decoded['themeMode'];
        if (rawThemeMode is String) {
          _themeMode = AppThemeMode.fromStorageKey(rawThemeMode);
        }
        final Object? rawDynamicAccent = decoded['dynamicAccentFromArtwork'];
        if (rawDynamicAccent is bool) {
          _dynamicAccentFromArtwork = rawDynamicAccent;
        }
        final Object? rawAccentArgb = decoded['accentColorArgb'];
        if (rawAccentArgb is int) {
          _accentColorArgb = rawAccentArgb;
        }
        final Object? rawAutoRom = decoded['autoRomanizeLyrics'];
        if (rawAutoRom is bool) {
          _autoRomanizeLyrics = rawAutoRom;
        }
        final Object? rawAutoTr = decoded['autoTranslateLyrics'];
        if (rawAutoTr is bool) {
          _autoTranslateLyrics = rawAutoTr;
        }
        final Object? rawTrLang = decoded['lyricsTranslationLang'];
        if (rawTrLang is String) {
          _lyricsTranslationLang = rawTrLang.trim();
        }
        final Object? rawRomMode = decoded['lyricsRomanizationDisplayMode'];
        if (rawRomMode is String) {
          _lyricsRomanizationDisplayMode =
              LyricsRomanizationDisplayMode.fromStorageKey(rawRomMode);
        }
      }
    } catch (error) {
      debugPrint('[Flumusic] VisualPreferencesService load failed: $error');
    }
    _safeNotify();
  }

  Future<void> setVisualStyle(FlumusicVisualStyle style) async {
    if (_visualStyle == style) {
      return;
    }
    _visualStyle = style;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setPlayerBackgroundStyle(PlayerBackgroundStyle style) async {
    if (_playerBackgroundStyle == style) {
      return;
    }
    _playerBackgroundStyle = style;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setDynamicLyricsBackground(bool enabled) {
    return setPlayerBackgroundStyle(
      enabled ? PlayerBackgroundStyle.rotating : PlayerBackgroundStyle.square,
    );
  }

  Future<void> setGlassTintLevel(double level) async {
    final double clamped = level.clamp(0.0, 1.0);
    if ((_glassTintLevel - clamped).abs() < 0.001) {
      return;
    }
    _glassTintLevel = clamped;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setScrollLongText(bool enabled) async {
    if (_scrollLongText == enabled) {
      return;
    }
    _scrollLongText = enabled;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setCountryCode(String code) async {
    final String normalized = normalizeRecommendationCountryCode(code);
    if (_countryCode == normalized) {
      return;
    }
    _countryCode = normalized;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setThemeMode(AppThemeMode mode) async {
    if (_themeMode == mode) {
      return;
    }
    _themeMode = mode;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setDynamicAccentFromArtwork(bool enabled) async {
    if (_dynamicAccentFromArtwork == enabled) {
      return;
    }
    _dynamicAccentFromArtwork = enabled;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setAccentColorArgb(int argb) async {
    if (_accentColorArgb == argb && !_dynamicAccentFromArtwork) {
      return;
    }
    _accentColorArgb = argb;
    _dynamicAccentFromArtwork = false;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setAutoRomanizeLyrics(bool enabled) async {
    if (_autoRomanizeLyrics == enabled) {
      return;
    }
    _autoRomanizeLyrics = enabled;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setAutoTranslateLyrics(bool enabled) async {
    if (_autoTranslateLyrics == enabled) {
      return;
    }
    _autoTranslateLyrics = enabled;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setLyricsTranslationLang(String code) async {
    final String trimmed = code.trim();
    if (_lyricsTranslationLang == trimmed) {
      return;
    }
    _lyricsTranslationLang = trimmed;
    _persistBestEffort();
    _safeNotify();
  }

  Future<void> setLyricsRomanizationDisplayMode(
    LyricsRomanizationDisplayMode mode,
  ) async {
    if (_lyricsRomanizationDisplayMode == mode) {
      return;
    }
    _lyricsRomanizationDisplayMode = mode;
    _persistBestEffort();
    _safeNotify();
  }

  void _persistBestEffort() {
    final File? file = _prefsFile;
    if (file == null) {
      return;
    }
    try {
      file.parent.createSync(recursive: true);
      final Map<String, Object?> payload = <String, Object?>{
        'visualStyle': _visualStyle.storageKey,
        'playerBackgroundStyle': _playerBackgroundStyle.storageKey,
        'dynamicLyricsBackground': _playerBackgroundStyle.isRotating,
        'glassTintLevel': _glassTintLevel,
        'scrollLongText': _scrollLongText,
        'countryCode': _countryCode,
        'themeMode': _themeMode.storageKey,
        'dynamicAccentFromArtwork': _dynamicAccentFromArtwork,
        'accentColorArgb': _accentColorArgb,
        'autoRomanizeLyrics': _autoRomanizeLyrics,
        'autoTranslateLyrics': _autoTranslateLyrics,
        'lyricsTranslationLang': _lyricsTranslationLang,
        'lyricsRomanizationDisplayMode':
            _lyricsRomanizationDisplayMode.storageKey,
      };
      file.writeAsStringSync(jsonEncode(payload), flush: true);
    } catch (error) {
      debugPrint('[Flumusic] VisualPreferencesService save failed: $error');
    }
  }

  void _safeNotify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// Propagates the active [FlumusicVisualStyle], `glassTintLevel` (`0.0` Clear →
/// `1.0` Tinted), and `scrollLongText` preference down the widget tree without
/// extra plumbing.
class FlumusicVisualStyleScope extends InheritedWidget {
  const FlumusicVisualStyleScope({
    super.key,
    required this.style,
    this.glassTintLevel = kDefaultGlassTintLevel,
    this.scrollLongText = true,
    this.themeMode = AppThemeMode.dark,
    this.accentColor = const Color(kDefaultAccentColorArgb),
    required super.child,
  });

  final FlumusicVisualStyle style;
  final double glassTintLevel;
  final bool scrollLongText;
  final AppThemeMode themeMode;
  final Color accentColor;

  static FlumusicVisualStyle of(BuildContext context) {
    final FlumusicVisualStyleScope? scope =
        context.dependOnInheritedWidgetOfExactType<FlumusicVisualStyleScope>();
    return scope?.style ?? FlumusicVisualStyle.liquidGlass;
  }

  static double glassTintLevelOf(BuildContext context) {
    final FlumusicVisualStyleScope? scope =
        context.dependOnInheritedWidgetOfExactType<FlumusicVisualStyleScope>();
    return (scope?.glassTintLevel ?? kDefaultGlassTintLevel).clamp(0.0, 1.0);
  }

  static bool scrollLongTextOf(BuildContext context) {
    final FlumusicVisualStyleScope? scope =
        context.dependOnInheritedWidgetOfExactType<FlumusicVisualStyleScope>();
    return scope?.scrollLongText ?? true;
  }

  static AppThemeMode themeModeOf(BuildContext context) {
    final FlumusicVisualStyleScope? scope =
        context.dependOnInheritedWidgetOfExactType<FlumusicVisualStyleScope>();
    return scope?.themeMode ?? AppThemeMode.dark;
  }

  static Color accentColorOf(BuildContext context) {
    final FlumusicVisualStyleScope? scope =
        context.dependOnInheritedWidgetOfExactType<FlumusicVisualStyleScope>();
    return scope?.accentColor ?? const Color(kDefaultAccentColorArgb);
  }

  @override
  bool updateShouldNotify(covariant FlumusicVisualStyleScope oldWidget) {
    return style != oldWidget.style ||
        (glassTintLevel - oldWidget.glassTintLevel).abs() >= 0.001 ||
        scrollLongText != oldWidget.scrollLongText ||
        themeMode != oldWidget.themeMode ||
        accentColor != oldWidget.accentColor;
  }
}
