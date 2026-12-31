import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';

/// Default Clear ↔ Tinted interpolation level (`0.0` = Clear, `1.0` = Tinted).
const double kDefaultGlassTintLevel = 0.45;

/// Default ISO-3166-1 alpha-2 country code for Home recommendations.
const String kDefaultRecommendationCountryCode = 'PE';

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

/// Supported recommendation regions displayed in Settings → Cuenta y Región.
const List<({String code, String label})> kFlumusicRecommendationRegions =
    <({String code, String label})>[
  (code: 'PE', label: 'Perú'),
  (code: 'MX', label: 'México'),
  (code: 'CO', label: 'Colombia'),
  (code: 'AR', label: 'Argentina'),
  (code: 'CL', label: 'Chile'),
  (code: 'ES', label: 'España'),
  (code: 'US', label: 'EE. UU.'),
];

/// Normalizes an arbitrary region code to a 2-letter uppercase ISO country code,
/// defaulting to [kDefaultRecommendationCountryCode] (`'PE'`).
String normalizeRecommendationCountryCode(Object? raw) {
  if (raw is String) {
    final String upper = raw.trim().toUpperCase();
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
  })  : _baseDirectory = storageDirectory,
        _visualStyle = initialVisualStyle,
        _playerBackgroundStyle = initialPlayerBackgroundStyle ??
            (initialDynamicLyricsBackground == true
                ? PlayerBackgroundStyle.rotating
                : PlayerBackgroundStyle.square),
        _glassTintLevel = initialGlassTintLevel.clamp(0.0, 1.0),
        _scrollLongText = initialScrollLongText,
        _countryCode = normalizeRecommendationCountryCode(initialCountryCode);

  Directory? _baseDirectory;
  FlumusicVisualStyle _visualStyle;
  PlayerBackgroundStyle _playerBackgroundStyle;
  double _glassTintLevel;
  bool _scrollLongText;
  String _countryCode;
  bool _disposed = false;

  FlumusicVisualStyle get visualStyle => _visualStyle;
  PlayerBackgroundStyle get playerBackgroundStyle => _playerBackgroundStyle;
  bool get dynamicLyricsBackground => _playerBackgroundStyle.isRotating;
  double get glassTintLevel => _glassTintLevel;
  bool get scrollLongText => _scrollLongText;
  String get countryCode => _countryCode;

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
    required super.child,
  });

  final FlumusicVisualStyle style;
  final double glassTintLevel;
  final bool scrollLongText;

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

  @override
  bool updateShouldNotify(covariant FlumusicVisualStyleScope oldWidget) {
    return style != oldWidget.style ||
        (glassTintLevel - oldWidget.glassTintLevel).abs() >= 0.001 ||
        scrollLongText != oldWidget.scrollLongText;
  }
}
