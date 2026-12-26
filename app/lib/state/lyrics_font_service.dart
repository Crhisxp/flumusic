import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Minimum allowed text scale factor for lyrics rendering.
const double kLyricsFontScaleMin = 0.80;

/// Maximum allowed text scale factor for lyrics rendering.
const double kLyricsFontScaleMax = 1.40;

/// Default text scale factor for lyrics rendering.
const double kLyricsFontScaleDefault = 1.0;

/// Prefix used when registering custom lyrics font families in [FontLoader].
const String kLyricsFontFamilyPrefix = 'flumusic_lyrics_';

/// A single downloadable font binary file belonging to a catalog entry.
class LyricsFontAsset {
  const LyricsFontAsset({
    required this.fileName,
    required this.url,
  });

  final String fileName;
  final String url;
}

/// Curated SIL OFL 1.1 font entry available for on-demand download.
class CatalogLyricsFont {
  const CatalogLyricsFont({
    required this.id,
    required this.displayName,
    required this.license,
    required this.weightsLabel,
    required this.assets,
    this.styleNote,
  });

  final String id;
  final String displayName;
  final String license;
  final String weightsLabel;
  final List<LyricsFontAsset> assets;
  final String? styleNote;

  String get familyName => '$kLyricsFontFamilyPrefix$id';
}

/// Metadata for a user-imported local `.ttf` or `.otf` font file.
class ImportedLyricsFont {
  const ImportedLyricsFont({
    required this.id,
    required this.displayName,
    required this.fileName,
    required this.extension,
  });

  final String id;
  final String displayName;
  final String fileName;
  final String extension;

  String get familyName => '$kLyricsFontFamilyPrefix$id';

  Map<String, Object?> toJson() => <String, Object?>{
        'id': id,
        'displayName': displayName,
        'fileName': fileName,
        'extension': extension,
      };

  static ImportedLyricsFont? fromJson(Object? raw) {
    if (raw is! Map<Object?, Object?>) {
      return null;
    }
    final Object? id = raw['id'];
    final Object? displayName = raw['displayName'];
    final Object? fileName = raw['fileName'];
    final Object? extension = raw['extension'];
    if (id is! String ||
        id.isEmpty ||
        displayName is! String ||
        displayName.isEmpty ||
        fileName is! String ||
        fileName.isEmpty ||
        extension is! String ||
        extension.isEmpty) {
      return null;
    }
    return ImportedLyricsFont(
      id: id,
      displayName: displayName,
      fileName: fileName,
      extension: extension,
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ImportedLyricsFont &&
          runtimeType == other.runtimeType &&
          id == other.id &&
          displayName == other.displayName &&
          fileName == other.fileName &&
          extension == other.extension;

  @override
  int get hashCode => Object.hash(id, displayName, fileName, extension);
}

/// Returns `true` when [bytes] starts with a recognized TrueType/OpenType
/// magic header (`0x00 0x01 0x00 0x00`, `OTTO`, `true`, or `ttcf`).
bool isValidFontMagicBytes(Uint8List bytes) {
  if (bytes.length < 4) {
    return false;
  }
  final int b0 = bytes[0];
  final int b1 = bytes[1];
  final int b2 = bytes[2];
  final int b3 = bytes[3];

  // TrueType (0x00 0x01 0x00 0x00)
  if (b0 == 0x00 && b1 == 0x01 && b2 == 0x00 && b3 == 0x00) {
    return true;
  }
  // OpenType CFF ('OTTO')
  if (b0 == 0x4F && b1 == 0x54 && b2 == 0x54 && b3 == 0x4F) {
    return true;
  }
  // Apple TrueType ('true')
  if (b0 == 0x74 && b1 == 0x72 && b2 == 0x75 && b3 == 0x65) {
    return true;
  }
  // TrueType Collection ('ttcf')
  if (b0 == 0x74 && b1 == 0x74 && b2 == 0x63 && b3 == 0x66) {
    return true;
  }
  return false;
}

/// Infers normalized file extension (`ttf` or `otf`) from [fileName] or
/// font magic bytes.
String detectFontExtension(String fileName, Uint8List bytes) {
  final String lower = fileName.toLowerCase();
  if (lower.endsWith('.otf')) {
    return 'otf';
  }
  if (lower.endsWith('.ttf')) {
    return 'ttf';
  }
  if (bytes.length >= 4 &&
      bytes[0] == 0x4F &&
      bytes[1] == 0x54 &&
      bytes[2] == 0x54 &&
      bytes[3] == 0x4F) {
    return 'otf';
  }
  return 'ttf';
}

/// Curated SIL OFL 1.1 catalog (GPL-3.0 compatible, full Spanish diacritic
/// coverage: `áéíóúüñÁÉÍÓÚÜÑ¿¡`).
///
/// Fonts are NEVER bundled in the APK or downloaded automatically; downloads
/// occur strictly when the user explicitly requests one.
const List<CatalogLyricsFont> kCuratedLyricsFontCatalog = <CatalogLyricsFont>[
  CatalogLyricsFont(
    id: 'inter',
    displayName: 'Inter',
    license: 'SIL OFL 1.1',
    weightsLabel: 'Regular · Bold',
    styleNote: 'Sans limpia',
    assets: <LyricsFontAsset>[
      LyricsFontAsset(
        fileName: 'regular.ttf',
        url:
            'https://github.com/google/fonts/raw/main/ofl/inter/Inter%5Bopsz%2Cwght%5D.ttf',
      ),
    ],
  ),
  CatalogLyricsFont(
    id: 'plus_jakarta_sans',
    displayName: 'Plus Jakarta Sans',
    license: 'SIL OFL 1.1',
    weightsLabel: 'Medium · Bold',
    styleNote: 'Geométrica',
    assets: <LyricsFontAsset>[
      LyricsFontAsset(
        fileName: 'regular.ttf',
        url:
            'https://github.com/google/fonts/raw/main/ofl/plusjakartasans/PlusJakartaSans%5Bwght%5D.ttf',
      ),
    ],
  ),
  CatalogLyricsFont(
    id: 'lora',
    displayName: 'Lora',
    license: 'SIL OFL 1.1',
    weightsLabel: 'Regular · Bold',
    styleNote: 'Serif editorial',
    assets: <LyricsFontAsset>[
      LyricsFontAsset(
        fileName: 'regular.ttf',
        url: 'https://github.com/google/fonts/raw/main/ofl/lora/Lora%5Bwght%5D.ttf',
      ),
    ],
  ),
  CatalogLyricsFont(
    id: 'playfair_display',
    displayName: 'Playfair Display',
    license: 'SIL OFL 1.1',
    weightsLabel: 'Regular · Bold',
    styleNote: 'Serif expresiva',
    assets: <LyricsFontAsset>[
      LyricsFontAsset(
        fileName: 'regular.ttf',
        url:
            'https://github.com/google/fonts/raw/main/ofl/playfairdisplay/PlayfairDisplay%5Bwght%5D.ttf',
      ),
    ],
  ),
  CatalogLyricsFont(
    id: 'space_grotesk',
    displayName: 'Space Grotesk',
    license: 'SIL OFL 1.1',
    weightsLabel: 'Regular · Bold',
    styleNote: 'Neo-grotesca',
    assets: <LyricsFontAsset>[
      LyricsFontAsset(
        fileName: 'regular.ttf',
        url:
            'https://github.com/google/fonts/raw/main/ofl/spacegrotesk/SpaceGrotesk%5Bwght%5D.ttf',
      ),
    ],
  ),
];

/// Signature for downloading raw font bytes from a URL.
typedef LyricsFontBytesFetcher = Future<Uint8List> Function(Uri url);

/// Signature for registering font binaries under a Flutter font family name.
typedef LyricsFontRegistrar = Future<void> Function(
  String family,
  List<Uint8List> fontBytes,
);

/// Manages on-demand SIL OFL lyrics font downloads, local `.ttf`/`.otf`
/// imports, `FontLoader` registration, and persisted appearance preferences.
class LyricsFontService extends ChangeNotifier {
  LyricsFontService({
    List<CatalogLyricsFont> catalog = kCuratedLyricsFontCatalog,
    LyricsFontBytesFetcher? httpBytesFetcher,
    LyricsFontRegistrar? fontRegistrar,
    Directory? storageDirectory,
  })  : _catalog = catalog,
        _httpBytesFetcher = httpBytesFetcher ?? _defaultHttpBytesFetcher,
        _fontRegistrar = fontRegistrar ?? _defaultFontRegistrar,
        _baseDirectory = storageDirectory;

  final List<CatalogLyricsFont> _catalog;
  final LyricsFontBytesFetcher _httpBytesFetcher;
  final LyricsFontRegistrar _fontRegistrar;
  Directory? _baseDirectory;

  bool _disposed = false;
  bool _initialized = false;
  String? _selectedFontId;
  double _fontScale = kLyricsFontScaleDefault;
  final Set<String> _downloadedCatalogIds = <String>{};
  final Set<String> _downloadingFontIds = <String>{};
  final Set<String> _loadedFamilyNames = <String>{};
  final List<ImportedLyricsFont> _importedFonts = <ImportedLyricsFont>[];
  String? _lastError;

  List<CatalogLyricsFont> get catalog => List<CatalogLyricsFont>.unmodifiable(_catalog);
  List<ImportedLyricsFont> get importedFonts =>
      List<ImportedLyricsFont>.unmodifiable(_importedFonts);
  Set<String> get downloadedCatalogIds =>
      Set<String>.unmodifiable(_downloadedCatalogIds);
  Set<String> get downloadingFontIds =>
      Set<String>.unmodifiable(_downloadingFontIds);
  String? get selectedFontId => _selectedFontId;
  double get fontScale => _fontScale;
  bool get isInitialized => _initialized;
  String? get lastError => _lastError;

  /// Returns the registered Flutter font family name for the currently active
  /// lyrics font, or `null` when using the default system font.
  String? get activeFontFamily {
    final String? id = _selectedFontId;
    if (id == null || id.isEmpty) {
      return null;
    }
    return '$kLyricsFontFamilyPrefix$id';
  }

  /// Human-readable display name of the currently active font.
  String get activeFontDisplayName {
    final String? id = _selectedFontId;
    if (id == null || id.isEmpty) {
      return 'Predeterminada';
    }
    for (final CatalogLyricsFont font in _catalog) {
      if (font.id == id) {
        return font.displayName;
      }
    }
    for (final ImportedLyricsFont font in _importedFonts) {
      if (font.id == id) {
        return font.displayName;
      }
    }
    return 'Predeterminada';
  }

  bool isCatalogFontDownloaded(String fontId) =>
      _downloadedCatalogIds.contains(fontId);

  bool isDownloading(String fontId) => _downloadingFontIds.contains(fontId);

  Directory get _fontsRootDir {
    final Directory base = _baseDirectory ?? Directory.systemTemp;
    return Directory('${base.path}${Platform.pathSeparator}lyrics_fonts');
  }

  Directory get _catalogRootDir =>
      Directory('${_fontsRootDir.path}${Platform.pathSeparator}catalog');

  Directory get _importedRootDir =>
      Directory('${_fontsRootDir.path}${Platform.pathSeparator}imported');

  File get _stateFile =>
      File('${_fontsRootDir.path}${Platform.pathSeparator}state.json');

  Directory _catalogFontDir(String fontId) =>
      Directory('${_catalogRootDir.path}${Platform.pathSeparator}$fontId');

  File _importedFontFile(String fileName) =>
      File('${_importedRootDir.path}${Platform.pathSeparator}$fileName');

  /// Reads persisted state, verifies locally cached font files, and registers
  /// ONLY the currently selected font with [FontLoader] (100% offline).
  Future<void> initialize({Directory? storageDir}) async {
    if (storageDir != null) {
      _baseDirectory = storageDir;
    }

    _downloadedCatalogIds.clear();
    _importedFonts.clear();
    _loadedFamilyNames.clear();
    _selectedFontId = null;
    _fontScale = kLyricsFontScaleDefault;
    _lastError = null;

    if (_stateFile.existsSync()) {
      try {
        final String raw = _stateFile.readAsStringSync();
        final Object? decoded = jsonDecode(raw);
        if (decoded is Map<Object?, Object?>) {
          final Object? rawSelected = decoded['selectedFontId'];
          if (rawSelected is String && rawSelected.isNotEmpty) {
            _selectedFontId = rawSelected;
          }
          final Object? rawScale = decoded['fontScale'];
          if (rawScale is num) {
            _fontScale =
                rawScale.toDouble().clamp(kLyricsFontScaleMin, kLyricsFontScaleMax);
          }
          final Object? rawImported = decoded['importedFonts'];
          if (rawImported is List<Object?>) {
            for (final Object? entry in rawImported) {
              final ImportedLyricsFont? parsed =
                  ImportedLyricsFont.fromJson(entry);
              if (parsed == null) continue;
              if (_importedFontFile(parsed.fileName).existsSync()) {
                _importedFonts.add(parsed);
              }
            }
          }
        }
      } catch (error) {
        _lastError = 'No se pudo leer la configuración de fuentes.';
        debugPrint('[Flumusic] LyricsFontService state load failed: $error');
      }
    }

    // Verify which curated catalog fonts are already present on disk.
    for (final CatalogLyricsFont font in _catalog) {
      if (_catalogFontExistsOnDisk(font)) {
        _downloadedCatalogIds.add(font.id);
      }
    }

    // Ensure the selected font is still available locally; otherwise fall back.
    final String? selected = _selectedFontId;
    if (selected != null) {
      final bool isAvailableCatalog = _downloadedCatalogIds.contains(selected);
      final bool isAvailableImported =
          _importedFonts.any((ImportedLyricsFont f) => f.id == selected);
      if (!isAvailableCatalog && !isAvailableImported) {
        _selectedFontId = null;
      } else {
        await _ensureFontLoaded(selected);
      }
    }

    _initialized = true;
    _safeNotify();
  }

  /// Downloads a curated catalog font on demand, validates TTF/OTF headers,
  /// saves to disk, registers with [FontLoader], and selects it.
  Future<void> downloadCatalogFont(String fontId) async {
    final CatalogLyricsFont? font = _findCatalogFont(fontId);
    if (font == null) {
      throw ArgumentError.value(fontId, 'fontId', 'Unknown catalog font');
    }
    if (_downloadingFontIds.contains(fontId)) {
      return;
    }

    _downloadingFontIds.add(fontId);
    _lastError = null;
    _safeNotify();

    try {
      final List<Uint8List> downloadedBytes = <Uint8List>[];
      for (final LyricsFontAsset asset in font.assets) {
        final Uint8List bytes = await _httpBytesFetcher(Uri.parse(asset.url));
        if (!isValidFontMagicBytes(bytes)) {
          throw const FormatException(
            'El archivo descargado no es una fuente TTF/OTF válida.',
          );
        }
        downloadedBytes.add(bytes);
      }

      final Directory targetDir = _catalogFontDir(font.id);
      targetDir.createSync(recursive: true);
      for (int i = 0; i < font.assets.length; i++) {
        final File outFile = File(
          '${targetDir.path}${Platform.pathSeparator}${font.assets[i].fileName}',
        );
        outFile.writeAsBytesSync(downloadedBytes[i], flush: true);
      }

      await _fontRegistrar(font.familyName, downloadedBytes);
      _loadedFamilyNames.add(font.familyName);
      _downloadedCatalogIds.add(font.id);
      _selectedFontId = font.id;
      await _persistState();
    } catch (error) {
      _lastError = error is FormatException
          ? error.message
          : 'No se pudo descargar ${font.displayName}.';
      rethrow;
    } finally {
      _downloadingFontIds.remove(fontId);
      _safeNotify();
    }
  }

  /// Deletes local files for a downloaded catalog font. Reverts to default if
  /// it was currently active.
  Future<void> deleteCatalogFont(String fontId) async {
    final Directory targetDir = _catalogFontDir(fontId);
    if (targetDir.existsSync()) {
      targetDir.deleteSync(recursive: true);
    }
    _downloadedCatalogIds.remove(fontId);
    _loadedFamilyNames.remove('$kLyricsFontFamilyPrefix$fontId');
    if (_selectedFontId == fontId) {
      _selectedFontId = null;
    }
    await _persistState();
    _safeNotify();
  }

  /// Validates and imports a local `.ttf`/`.otf` font from [path].
  /// Returns `null` if the file does not exist or has invalid font bytes.
  Future<ImportedLyricsFont?> importFontFromFile({
    required String name,
    required String path,
  }) async {
    final File source = File(path);
    if (!source.existsSync()) {
      _lastError = 'No se encontró el archivo de fuente.';
      _safeNotify();
      return null;
    }
    final Uint8List bytes = source.readAsBytesSync();
    if (!isValidFontMagicBytes(bytes)) {
      _lastError = 'Archivo inválido: solo se admiten fuentes .ttf o .otf.';
      _safeNotify();
      return null;
    }
    return importFontBytes(name: name, bytes: bytes);
  }

  /// Validates and persists raw `.ttf`/`.otf` font [bytes], registers it with
  /// [FontLoader], and activates it for lyrics rendering.
  Future<ImportedLyricsFont> importFontBytes({
    required String name,
    required Uint8List bytes,
  }) async {
    if (!isValidFontMagicBytes(bytes)) {
      _lastError = 'Archivo inválido: solo se admiten fuentes .ttf o .otf.';
      _safeNotify();
      throw const FormatException(
        'Archivo inválido: solo se admiten fuentes .ttf o .otf.',
      );
    }

    final String trimmedName = name.trim();
    final String extension = detectFontExtension(trimmedName, bytes);
    final String baseName = _stripFontExtension(
      trimmedName.isEmpty ? 'Fuente importada' : trimmedName,
    );
    final String slug = _slugify(baseName);
    final String id = 'imp_${slug}_${DateTime.now().microsecondsSinceEpoch}';
    final String fileName = '$id.$extension';

    _importedRootDir.createSync(recursive: true);
    final File target = _importedFontFile(fileName);
    target.writeAsBytesSync(bytes, flush: true);

    final ImportedLyricsFont imported = ImportedLyricsFont(
      id: id,
      displayName: baseName,
      fileName: fileName,
      extension: extension,
    );

    await _fontRegistrar(imported.familyName, <Uint8List>[bytes]);
    _loadedFamilyNames.add(imported.familyName);
    _importedFonts.add(imported);
    _selectedFontId = imported.id;
    _lastError = null;
    await _persistState();
    _safeNotify();
    return imported;
  }

  /// Deletes an imported font from disk and persisted state. Reverts to the
  /// default font if it was currently selected.
  Future<void> deleteImportedFont(String fontId) async {
    final int idx =
        _importedFonts.indexWhere((ImportedLyricsFont f) => f.id == fontId);
    if (idx < 0) {
      return;
    }
    final ImportedLyricsFont removed = _importedFonts.removeAt(idx);
    final File file = _importedFontFile(removed.fileName);
    if (file.existsSync()) {
      file.deleteSync();
    }
    _loadedFamilyNames.remove(removed.familyName);
    if (_selectedFontId == fontId) {
      _selectedFontId = null;
    }
    await _persistState();
    _safeNotify();
  }

  /// Selects the default font (`null`) or a locally available downloaded or
  /// imported font, loading it via [FontLoader] if needed.
  Future<void> selectFont(String? fontId) async {
    if (fontId == null || fontId.isEmpty) {
      _selectedFontId = null;
      await _persistState();
      _safeNotify();
      return;
    }

    final bool isCatalog = _downloadedCatalogIds.contains(fontId);
    final bool isImported =
        _importedFonts.any((ImportedLyricsFont f) => f.id == fontId);
    if (!isCatalog && !isImported) {
      return;
    }

    final bool loaded = await _ensureFontLoaded(fontId);
    if (!loaded) {
      return;
    }
    _selectedFontId = fontId;
    await _persistState();
    _safeNotify();
  }

  /// Updates the lyrics font scale factor, clamped to `[0.80, 1.40]`.
  Future<void> setFontScale(double scale) async {
    final double clamped = scale.clamp(kLyricsFontScaleMin, kLyricsFontScaleMax);
    if ((_fontScale - clamped).abs() < 0.0001) {
      return;
    }
    _fontScale = clamped;
    await _persistState();
    _safeNotify();
  }

  CatalogLyricsFont? _findCatalogFont(String fontId) {
    for (final CatalogLyricsFont font in _catalog) {
      if (font.id == fontId) {
        return font;
      }
    }
    return null;
  }

  bool _catalogFontExistsOnDisk(CatalogLyricsFont font) {
    final Directory dir = _catalogFontDir(font.id);
    if (!dir.existsSync()) {
      return false;
    }
    for (final LyricsFontAsset asset in font.assets) {
      final File file =
          File('${dir.path}${Platform.pathSeparator}${asset.fileName}');
      if (!file.existsSync()) {
        return false;
      }
    }
    return true;
  }

  Future<bool> _ensureFontLoaded(String fontId) async {
    final String family = '$kLyricsFontFamilyPrefix$fontId';
    if (_loadedFamilyNames.contains(family)) {
      return true;
    }

    final CatalogLyricsFont? catalogFont = _findCatalogFont(fontId);
    if (catalogFont != null) {
      final Directory dir = _catalogFontDir(catalogFont.id);
      final List<Uint8List> buffers = <Uint8List>[];
      for (final LyricsFontAsset asset in catalogFont.assets) {
        final File file =
            File('${dir.path}${Platform.pathSeparator}${asset.fileName}');
        if (!file.existsSync()) {
          return false;
        }
        final Uint8List bytes = file.readAsBytesSync();
        if (!isValidFontMagicBytes(bytes)) {
          return false;
        }
        buffers.add(bytes);
      }
      await _fontRegistrar(family, buffers);
      _loadedFamilyNames.add(family);
      return true;
    }

    for (final ImportedLyricsFont imported in _importedFonts) {
      if (imported.id == fontId) {
        final File file = _importedFontFile(imported.fileName);
        if (!file.existsSync()) {
          return false;
        }
        final Uint8List bytes = file.readAsBytesSync();
        if (!isValidFontMagicBytes(bytes)) {
          return false;
        }
        await _fontRegistrar(family, <Uint8List>[bytes]);
        _loadedFamilyNames.add(family);
        return true;
      }
    }

    return false;
  }

  Future<void> _persistState() async {
    _fontsRootDir.createSync(recursive: true);
    final Map<String, Object?> payload = <String, Object?>{
      'selectedFontId': _selectedFontId,
      'fontScale': _fontScale,
      'importedFonts': _importedFonts
          .map((ImportedLyricsFont f) => f.toJson())
          .toList(growable: false),
    };
    _stateFile.writeAsStringSync(jsonEncode(payload), flush: true);
  }

  String _stripFontExtension(String name) {
    final String lower = name.toLowerCase();
    if (lower.endsWith('.ttf') || lower.endsWith('.otf')) {
      return name.substring(0, name.length - 4);
    }
    return name;
  }

  String _slugify(String value) {
    final String normalized = value
        .toLowerCase()
        .replaceAll(RegExp(r'[^a-z0-9]+'), '_')
        .replaceAll(RegExp(r'^_+|_+$'), '');
    if (normalized.isEmpty) {
      return 'font';
    }
    return normalized.length > 24 ? normalized.substring(0, 24) : normalized;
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

  static Future<Uint8List> _defaultHttpBytesFetcher(Uri url) async {
    final HttpClient client = HttpClient()
      ..connectionTimeout = const Duration(seconds: 15);
    try {
      final HttpClientRequest request = await client
          .getUrl(url)
          .timeout(const Duration(seconds: 15));
      final HttpClientResponse response =
          await request.close().timeout(const Duration(seconds: 30));
      if (response.statusCode != HttpStatus.ok) {
        throw HttpException(
          'HTTP ${response.statusCode} al descargar fuente',
          uri: url,
        );
      }
      final BytesBuilder builder = BytesBuilder(copy: false);
      await for (final List<int> chunk
          in response.timeout(const Duration(seconds: 30))) {
        builder.add(chunk);
      }
      return builder.takeBytes();
    } finally {
      client.close(force: true);
    }
  }

  static Future<void> _defaultFontRegistrar(
    String family,
    List<Uint8List> fontBytes,
  ) async {
    final FontLoader loader = FontLoader(family);
    for (final Uint8List bytes in fontBytes) {
      loader.addFont(Future<ByteData>.value(ByteData.sublistView(bytes)));
    }
    await loader.load();
  }
}
