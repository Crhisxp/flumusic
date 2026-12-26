import 'dart:async';
import 'dart:collection';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

import '../theme/flumusic_tokens.dart';

/// Function that fetches raw RGBA pixel bytes for an artwork [url].
typedef AlbumPixelLoader = Future<Uint8List?> Function(String url);

/// Immutable dark-safe palette derived from track artwork.
class AlbumPalette {
  const AlbumPalette({
    required this.primary,
    required this.secondary,
    required this.accentMuted,
  });

  final Color primary;
  final Color secondary;
  final Color accentMuted;

  /// Safe dark fallback derived from [FlumusicColors.accent].
  static const AlbumPalette fallback = AlbumPalette(
    primary: Color(0xFFA31F39),
    secondary: Color(0xFF732636),
    accentMuted: Color(0xFF57232E),
  );

  /// Builds a clamped dark-safe palette from a single seed [accentColor].
  factory AlbumPalette.fromAccentColor(Color accentColor) {
    final HSLColor hsl = HSLColor.fromColor(accentColor);
    final Color primary = clampForDarkBackdrop(accentColor);
    final Color secondary = clampForDarkBackdrop(
      hsl.withHue((hsl.hue + 24.0) % 360.0).withLightness(0.30).toColor(),
      minLightness: 0.24,
      maxLightness: 0.40,
      minSaturation: 0.24,
      maxSaturation: 0.62,
    );
    final Color accentMuted = clampForDarkBackdrop(
      hsl.withLightness(0.24).withSaturation(0.40).toColor(),
      minLightness: 0.18,
      maxLightness: 0.34,
      minSaturation: 0.20,
      maxSaturation: 0.52,
    );
    return AlbumPalette(
      primary: primary,
      secondary: secondary,
      accentMuted: accentMuted,
    );
  }

  @override
  bool operator ==(Object other) {
    if (identical(this, other)) {
      return true;
    }
    return other is AlbumPalette &&
        other.primary == primary &&
        other.secondary == secondary &&
        other.accentMuted == accentMuted;
  }

  @override
  int get hashCode => Object.hash(primary, secondary, accentMuted);
}

double _linearizeChannel(double channel) {
  if (channel <= 0.03928) {
    return channel / 12.92;
  }
  return math.pow((channel + 0.055) / 1.055, 2.4).toDouble();
}

/// Computes the WCAG 2.1 contrast ratio between two opaque colors.
double wcagContrastRatio(Color a, Color b) {
  final double lumA = 0.2126 * _linearizeChannel(a.r) +
      0.7152 * _linearizeChannel(a.g) +
      0.0722 * _linearizeChannel(a.b);
  final double lumB = 0.2126 * _linearizeChannel(b.r) +
      0.7152 * _linearizeChannel(b.g) +
      0.0722 * _linearizeChannel(b.b);
  final double lighter = math.max(lumA, lumB);
  final double darker = math.min(lumA, lumB);
  return (lighter + 0.05) / (darker + 0.05);
}

/// Clamps [color] saturation and lightness for high-contrast rendering behind
/// white and muted foreground text on [FlumusicColors.obsidian].
Color clampForDarkBackdrop(
  Color color, {
  double minLightness = 0.24,
  double maxLightness = 0.44,
  double minSaturation = 0.26,
  double maxSaturation = 0.72,
  double minWhiteContrast = 4.5,
}) {
  final HSLColor hsl = HSLColor.fromColor(color.withValues(alpha: 1.0));
  double saturation = hsl.saturation.clamp(minSaturation, maxSaturation);
  double lightness = hsl.lightness.clamp(minLightness, maxLightness);
  Color result = hsl
      .withSaturation(saturation)
      .withLightness(lightness)
      .toColor()
      .withValues(alpha: 1.0);

  // High-luminance hues (yellow/lime/cyan) can drop below 4.5:1 against white
  // even at lightness 0.44; step lightness down until contrast is guaranteed.
  while (lightness > minLightness &&
      wcagContrastRatio(FlumusicColors.onSurface, result) < minWhiteContrast) {
    lightness = math.max(minLightness, lightness - 0.02);
    result = hsl
        .withSaturation(saturation)
        .withLightness(lightness)
        .toColor()
        .withValues(alpha: 1.0);
  }

  return result;
}

class _HueBucket {
  double weight = 0.0;
  double hueSinSum = 0.0;
  double hueCosSum = 0.0;
  double satSum = 0.0;
  double lightSum = 0.0;

  void add(HSLColor hsl, double pixelWeight) {
    final double radians = hsl.hue * math.pi / 180.0;
    weight += pixelWeight;
    hueSinSum += math.sin(radians) * pixelWeight;
    hueCosSum += math.cos(radians) * pixelWeight;
    satSum += hsl.saturation * pixelWeight;
    lightSum += hsl.lightness * pixelWeight;
  }

  double get averageHue {
    final double angle = math.atan2(hueSinSum, hueCosSum) * 180.0 / math.pi;
    return (angle + 360.0) % 360.0;
  }

  Color toColor() {
    if (weight <= 0.0) {
      return FlumusicColors.accent;
    }
    return HSLColor.fromAHSL(
      1.0,
      averageHue,
      (satSum / weight).clamp(0.0, 1.0),
      (lightSum / weight).clamp(0.0, 1.0),
    ).toColor();
  }
}

/// Pure quantization routine extracting an [AlbumPalette] from raw RGBA bytes.
///
/// Ignores transparent, near-black, and near-white pixels, buckets chromatic
/// hues across 18 bins (~20 degrees each), and clamps all resulting colors for
/// dark-backdrop contrast.
AlbumPalette extractPaletteFromRgba(Uint8List rgbaBytes) {
  if (rgbaBytes.length < 4) {
    return AlbumPalette.fallback;
  }

  const int bucketCount = 18;
  final List<_HueBucket> chromaticBuckets =
      List<_HueBucket>.generate(bucketCount, (_) => _HueBucket());
  final _HueBucket fallbackBucket = _HueBucket();

  final int pixelLength = rgbaBytes.length - (rgbaBytes.length % 4);
  for (int i = 0; i < pixelLength; i += 4) {
    final int r = rgbaBytes[i];
    final int g = rgbaBytes[i + 1];
    final int b = rgbaBytes[i + 2];
    final int a = rgbaBytes[i + 3];

    if (a < 128) {
      continue;
    }

    final HSLColor hsl = HSLColor.fromColor(Color.fromARGB(255, r, g, b));
    if (hsl.lightness < 0.08 || hsl.lightness > 0.92) {
      continue;
    }

    final double alphaWeight = a / 255.0;
    if (hsl.saturation < 0.14) {
      fallbackBucket.add(hsl, alphaWeight * 0.5);
      continue;
    }

    final int bucketIndex =
        ((hsl.hue / 360.0) * bucketCount).floor().clamp(0, bucketCount - 1);
    final double midtoneBias = 1.0 - (hsl.lightness - 0.5).abs() * 0.9;
    final double weight =
        alphaWeight * (0.45 + hsl.saturation * 0.9) * midtoneBias;
    chromaticBuckets[bucketIndex].add(hsl, weight);
  }

  final List<_HueBucket> ranked = chromaticBuckets
      .where((_HueBucket b) => b.weight > 0.0)
      .toList()
    ..sort((_HueBucket a, _HueBucket b) => b.weight.compareTo(a.weight));

  if (ranked.isEmpty) {
    if (fallbackBucket.weight > 0.0) {
      return AlbumPalette.fromAccentColor(fallbackBucket.toColor());
    }
    return AlbumPalette.fallback;
  }

  final Color rawPrimary = ranked.first.toColor();
  final double primaryHue = ranked.first.averageHue;

  _HueBucket? secondaryBucket;
  for (int i = 1; i < ranked.length; i++) {
    final _HueBucket candidate = ranked[i];
    final double delta = (candidate.averageHue - primaryHue).abs();
    final double circularDelta = math.min(delta, 360.0 - delta);
    if (circularDelta >= 25.0) {
      secondaryBucket = candidate;
      break;
    }
  }

  final HSLColor primaryHsl = HSLColor.fromColor(rawPrimary);
  final Color rawSecondary = secondaryBucket != null
      ? secondaryBucket.toColor()
      : primaryHsl
          .withHue((primaryHsl.hue + 28.0) % 360.0)
          .withLightness((primaryHsl.lightness - 0.08).clamp(0.18, 0.44))
          .toColor();

  final Color rawAccentMuted = primaryHsl
      .withSaturation((primaryHsl.saturation * 0.65).clamp(0.20, 0.52))
      .withLightness((primaryHsl.lightness * 0.62).clamp(0.18, 0.34))
      .toColor();

  return AlbumPalette(
    primary: clampForDarkBackdrop(rawPrimary),
    secondary: clampForDarkBackdrop(
      rawSecondary,
      minLightness: 0.24,
      maxLightness: 0.42,
      minSaturation: 0.26,
      maxSaturation: 0.68,
    ),
    accentMuted: clampForDarkBackdrop(
      rawAccentMuted,
      minLightness: 0.18,
      maxLightness: 0.34,
      minSaturation: 0.20,
      maxSaturation: 0.52,
    ),
  );
}

/// Pure-Dart artwork palette extractor backed by a fixed-size LRU memory cache.
///
/// Uses `ResizeImage(NetworkImage(url), width: 24, height: 24)` so decoding
/// stays lightweight (~576 pixels) even on memory-constrained Android GPUs.
class AlbumPaletteService {
  AlbumPaletteService({
    this.maxEntries = defaultMaxEntries,
    AlbumPixelLoader? pixelLoader,
  }) : _pixelLoader = pixelLoader ?? _defaultPixelLoader;

  static const int defaultMaxEntries = 50;

  final int maxEntries;
  final AlbumPixelLoader _pixelLoader;

  final LinkedHashMap<String, AlbumPalette> _cache =
      LinkedHashMap<String, AlbumPalette>();
  final Map<String, Future<AlbumPalette>> _inFlight =
      <String, Future<AlbumPalette>>{};

  /// Current number of cached entries.
  int get cacheLength => _cache.length;

  /// Returns a cached palette synchronously, promoting it as most-recently-used.
  AlbumPalette? getCached(String key) {
    final AlbumPalette? value = _cache.remove(key);
    if (value != null) {
      _cache[key] = value;
    }
    return value;
  }

  /// Stores [palette] under [key], evicting the least-recently-used entry if
  /// the cache exceeds [maxEntries].
  void _putCache(String key, AlbumPalette palette) {
    if (maxEntries <= 0) {
      return;
    }
    _cache.remove(key);
    _cache[key] = palette;
    while (_cache.length > maxEntries) {
      _cache.remove(_cache.keys.first);
    }
  }

  /// Extracts and caches an [AlbumPalette] for [url].
  Future<AlbumPalette> extractForUrl(
    String url, {
    String? cacheKey,
  }) async {
    final String trimmed = url.trim();
    if (trimmed.isEmpty) {
      return AlbumPalette.fallback;
    }

    final String key = cacheKey ?? trimmed;
    final AlbumPalette? cached = getCached(key);
    if (cached != null) {
      return cached;
    }

    final Future<AlbumPalette>? pending = _inFlight[key];
    if (pending != null) {
      return pending;
    }

    final Future<AlbumPalette> task = _loadAndExtract(trimmed, key);
    _inFlight[key] = task;
    try {
      return await task;
    } finally {
      _inFlight.remove(key);
    }
  }

  Future<AlbumPalette> _loadAndExtract(String url, String key) async {
    try {
      final Uint8List? bytes = await _pixelLoader(url);
      if (bytes == null || bytes.isEmpty) {
        return AlbumPalette.fallback;
      }
      final AlbumPalette palette = extractPaletteFromRgba(bytes);
      _putCache(key, palette);
      return palette;
    } catch (_) {
      return AlbumPalette.fallback;
    }
  }

  void clearCache() {
    _cache.clear();
  }

  static Future<Uint8List?> _defaultPixelLoader(String url) async {
    final ResizeImage provider = ResizeImage(
      NetworkImage(url),
      width: 24,
      height: 24,
    );
    final ImageStream stream = provider.resolve(ImageConfiguration.empty);
    final Completer<ui.Image> completer = Completer<ui.Image>();

    late final ImageStreamListener listener;
    listener = ImageStreamListener(
      (ImageInfo info, bool _) {
        if (!completer.isCompleted) {
          completer.complete(info.image);
        } else {
          info.image.dispose();
        }
        stream.removeListener(listener);
      },
      onError: (Object error, StackTrace? stackTrace) {
        if (!completer.isCompleted) {
          completer.completeError(error, stackTrace);
        }
        stream.removeListener(listener);
      },
    );

    stream.addListener(listener);
    ui.Image? image;
    try {
      image = await completer.future.timeout(const Duration(seconds: 6));
      final ByteData? data =
          await image.toByteData(format: ui.ImageByteFormat.rawRgba);
      return data?.buffer.asUint8List();
    } finally {
      image?.dispose();
    }
  }
}
