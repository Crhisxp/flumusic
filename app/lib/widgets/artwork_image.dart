import 'dart:math' as math;

// ignore: deprecated_member_use
import 'package:flutter/material.dart';

final RegExp _googleSizeWhPattern = RegExp(r'=w(\d+)-h(\d+)([^?&/]*)');
final RegExp _googleSizeSPattern = RegExp(r'=s(\d+)([^?&/]*)');

bool _isGoogleArtworkHost(String host) {
  final String normalized = host.toLowerCase();
  return normalized == 'googleusercontent.com' ||
      normalized.endsWith('.googleusercontent.com') ||
      normalized == 'yt3.ggpht.com' ||
      normalized == 'ggpht.com' ||
      normalized.endsWith('.ggpht.com');
}

bool _isYtimgHost(String host) {
  final String normalized = host.toLowerCase();
  return normalized == 'i.ytimg.com' ||
      normalized == 'i9.ytimg.com' ||
      normalized == 'img.youtube.com';
}

int _snapTargetPx(double rawPx) {
  if (rawPx <= 192.0) return 240;
  if (rawPx <= 360.0) return 544;
  if (rawPx <= 640.0) return 800;
  return 1080;
}

/// Upgrades small YouTube / Google artwork thumbnail URLs (`googleusercontent.com`,
/// `yt3.ggpht.com`, `i.ytimg.com`) when displayed larger than the requested variant.
///
/// - Never downgrades URLs that already request a larger resolution (or `=s0`).
/// - Preserves original aspect ratios for non-square `=wX-hY` variants.
/// - Upgrades tiny `ytimg.com` `/default.jpg` and `/mqdefault.jpg` thumbnails to
///   `/hqdefault.jpg` without risking 404s from missing `maxresdefault.jpg`.
String resolveSharpArtworkUrl(
  String url, {
  required double displayWidthPx,
  double? displayHeightPx,
}) {
  final String trimmed = url.trim();
  if (trimmed.isEmpty) {
    return trimmed;
  }

  final Uri? uri = Uri.tryParse(trimmed);
  if (uri == null || (uri.scheme != 'http' && uri.scheme != 'https')) {
    return trimmed;
  }

  final double maxDim = math.max(
    displayWidthPx.isFinite && displayWidthPx > 0 ? displayWidthPx : 240.0,
    (displayHeightPx != null && displayHeightPx.isFinite && displayHeightPx > 0)
        ? displayHeightPx
        : 0.0,
  );
  final int targetPx = _snapTargetPx(maxDim);

  if (_isGoogleArtworkHost(uri.host)) {
    final String path = uri.path;

    final RegExpMatch? whMatch = _googleSizeWhPattern.firstMatch(path);
    if (whMatch != null) {
      final int? w = int.tryParse(whMatch.group(1)!);
      final int? h = int.tryParse(whMatch.group(2)!);
      final String suffix = whMatch.group(3) ?? '';
      if (w != null && h != null && w > 0 && h > 0) {
        final int currentMax = math.max(w, h);
        if (currentMax < targetPx) {
          final double scale = targetPx / currentMax;
          final int nextW = w == h ? targetPx : (w * scale).round();
          final int nextH = w == h ? targetPx : (h * scale).round();
          final String nextPath = path.replaceRange(
            whMatch.start,
            whMatch.end,
            '=w$nextW-h$nextH$suffix',
          );
          return uri.replace(path: nextPath).toString();
        }
      }
      return trimmed;
    }

    final RegExpMatch? sMatch = _googleSizeSPattern.firstMatch(path);
    if (sMatch != null) {
      final int? size = int.tryParse(sMatch.group(1)!);
      final String suffix = sMatch.group(2) ?? '';
      if (size != null && size > 0 && size < targetPx) {
        final String nextPath = path.replaceRange(
          sMatch.start,
          sMatch.end,
          '=s$targetPx$suffix',
        );
        return uri.replace(path: nextPath).toString();
      }
      return trimmed;
    }

    return trimmed;
  }

  if (_isYtimgHost(uri.host)) {
    final String lowerPath = uri.path.toLowerCase();
    if (lowerPath.endsWith('/default.jpg') ||
        lowerPath.endsWith('/mqdefault.jpg')) {
      final int slashIdx = uri.path.lastIndexOf('/');
      if (slashIdx >= 0) {
        final String nextPath = '${uri.path.substring(0, slashIdx)}/hqdefault.jpg';
        return uri.replace(path: nextPath).toString();
      }
    }
  }

  return trimmed;
}

/// Computes an integer decode cache extent (in physical pixels) for Flutter's
/// `Image.cacheWidth` / `Image.cacheHeight`, matching [devicePixelRatio].
int? computeImageCacheExtent(
  double? logicalExtent,
  double devicePixelRatio, {
  int minExtent = 48,
  int maxExtent = 1080,
}) {
  if (logicalExtent == null ||
      !logicalExtent.isFinite ||
      logicalExtent <= 0.0) {
    return null;
  }
  final double safeDpr =
      devicePixelRatio.isFinite && devicePixelRatio > 0.0
          ? devicePixelRatio
          : 2.0;
  return (logicalExtent * safeDpr).round().clamp(minExtent, maxExtent);
}

/// Sharp, GPU-friendly network artwork renderer with automatic YouTube/Google
/// thumbnail resolution upgrade, `FilterQuality.medium`, and DPR-aware
/// `cacheWidth` decoding (preserving source aspect ratios for `BoxFit.cover`).
class FlumusicNetworkImage extends StatelessWidget {
  const FlumusicNetworkImage({
    super.key,
    required this.url,
    this.width,
    this.height,
    this.logicalCacheWidth,
    this.logicalCacheHeight,
    this.fit = BoxFit.cover,
    this.filterQuality = FilterQuality.medium,
    this.maxCacheExtent = 1080,
    required this.errorBuilder,
  });

  final String url;
  final double? width;
  final double? height;
  final double? logicalCacheWidth;
  final double? logicalCacheHeight;
  final BoxFit fit;
  final FilterQuality filterQuality;
  final int maxCacheExtent;
  final ImageErrorWidgetBuilder errorBuilder;

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.maybeDevicePixelRatioOf(context) ?? 2.0;
    final double? targetLogicalW = logicalCacheWidth ?? width;
    final double? targetLogicalH = logicalCacheHeight ?? height;
    final double displayW = (targetLogicalW != null && targetLogicalW > 0)
        ? targetLogicalW * dpr
        : 240.0 * dpr;
    final double? displayH = (targetLogicalH != null && targetLogicalH > 0)
        ? targetLogicalH * dpr
        : null;

    final String resolvedUrl = resolveSharpArtworkUrl(
      url,
      displayWidthPx: displayW,
      displayHeightPx: displayH,
    );
    final int? cacheW = computeImageCacheExtent(
      targetLogicalW,
      dpr,
      maxExtent: maxCacheExtent,
    );

    return Image.network(
      resolvedUrl,
      width: width,
      height: height,
      fit: fit,
      filterQuality: filterQuality,
      cacheWidth: cacheW,
      errorBuilder: errorBuilder,
    );
  }
}
