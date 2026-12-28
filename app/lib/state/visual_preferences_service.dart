import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';

/// Three-tier visual surface style selectable in Settings:
/// - [ultra]: Full Liquid Glass (`BackdropFilter` + saturation + 45° `BlendMode.plus`
///   optical rim + clipped outer shadow on floating `regular` and `clear` chrome).
/// - [standard]: Light Gaussian blur (`sigma: 6.0`) only on primary floating chrome
///   (`MiniPlayer` & bottom dock); soft hairline bevel without `BackdropFilter` on
///   secondary controls in `NowPlayingScreen`.
/// - [darkSolid]: Zero `BackdropFilter`, zero specular rim `CustomPainter`, opaque
///   high-contrast dark surfaces for lowest GPU & battery usage.
enum FlumusicVisualStyle {
  ultra('ultra', 'Ultra'),
  standard('standard', 'Estándar'),
  darkSolid('dark_solid', 'Sólido oscuro');

  const FlumusicVisualStyle(this.storageKey, this.label);

  final String storageKey;
  final String label;

  /// Whether this style enables translucent glass chrome (either [ultra] or [standard]).
  bool get usesGlass => this != FlumusicVisualStyle.darkSolid;

  static FlumusicVisualStyle fromStorageKey(Object? raw) {
    if (raw is String) {
      switch (raw) {
        case 'ultra':
        case 'liquid_glass': // Legacy v0.2/M9-A storage key migration.
          return FlumusicVisualStyle.ultra;
        case 'standard':
          return FlumusicVisualStyle.standard;
        case 'dark_solid':
          return FlumusicVisualStyle.darkSolid;
      }
    }
    return FlumusicVisualStyle.ultra;
  }
}

/// Manages persisted lightweight visual preferences ([FlumusicVisualStyle] and
/// dynamic vs static lyrics background).
class VisualPreferencesService extends ChangeNotifier {
  VisualPreferencesService({
    Directory? storageDirectory,
    FlumusicVisualStyle initialVisualStyle = FlumusicVisualStyle.ultra,
    bool initialDynamicLyricsBackground = true,
  })  : _baseDirectory = storageDirectory,
        _visualStyle = initialVisualStyle,
        _dynamicLyricsBackground = initialDynamicLyricsBackground;

  Directory? _baseDirectory;
  FlumusicVisualStyle _visualStyle;
  bool _dynamicLyricsBackground;
  bool _disposed = false;

  FlumusicVisualStyle get visualStyle => _visualStyle;
  bool get dynamicLyricsBackground => _dynamicLyricsBackground;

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
        final Object? rawDynamic = decoded['dynamicLyricsBackground'];
        if (rawDynamic is bool) {
          _dynamicLyricsBackground = rawDynamic;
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

  Future<void> setDynamicLyricsBackground(bool enabled) async {
    if (_dynamicLyricsBackground == enabled) {
      return;
    }
    _dynamicLyricsBackground = enabled;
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
        'dynamicLyricsBackground': _dynamicLyricsBackground,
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

/// Propagates the active [FlumusicVisualStyle] down the widget tree so all
/// [GlassSurface] containers and floating chrome switch cleanly between
/// Ultra, Standard, and Dark Solid without extra plumbing.
class FlumusicVisualStyleScope extends InheritedWidget {
  const FlumusicVisualStyleScope({
    super.key,
    required this.style,
    required super.child,
  });

  final FlumusicVisualStyle style;

  static FlumusicVisualStyle of(BuildContext context) {
    final FlumusicVisualStyleScope? scope =
        context.dependOnInheritedWidgetOfExactType<FlumusicVisualStyleScope>();
    return scope?.style ?? FlumusicVisualStyle.ultra;
  }

  @override
  bool updateShouldNotify(covariant FlumusicVisualStyleScope oldWidget) {
    return style != oldWidget.style;
  }
}
