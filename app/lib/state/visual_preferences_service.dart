import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';

/// Visual surface style selectable in Settings.
enum FlumusicVisualStyle {
  liquidGlass('liquid_glass', 'Liquid Glass'),
  darkSolid('dark_solid', 'Sólido oscuro');

  const FlumusicVisualStyle(this.storageKey, this.label);

  final String storageKey;
  final String label;

  static FlumusicVisualStyle fromStorageKey(Object? raw) {
    if (raw is String && raw == FlumusicVisualStyle.darkSolid.storageKey) {
      return FlumusicVisualStyle.darkSolid;
    }
    return FlumusicVisualStyle.liquidGlass;
  }
}

/// Manages persisted lightweight visual preferences (`Liquid Glass` vs
/// `Sólido oscuro`, and dynamic vs static lyrics background).
class VisualPreferencesService extends ChangeNotifier {
  VisualPreferencesService({
    Directory? storageDirectory,
    FlumusicVisualStyle initialVisualStyle = FlumusicVisualStyle.liquidGlass,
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
/// [GlassSurface] containers and cards switch cleanly between Liquid Glass and
/// Dark Solid without extra plumbing.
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
    return scope?.style ?? FlumusicVisualStyle.liquidGlass;
  }

  @override
  bool updateShouldNotify(covariant FlumusicVisualStyleScope oldWidget) {
    return style != oldWidget.style;
  }
}
