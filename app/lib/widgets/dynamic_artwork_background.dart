import 'dart:math' as math;

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart' show Ticker;

import '../state/album_palette_service.dart';
import '../theme/flumusic_tokens.dart';
import 'ambient_background.dart';

/// Physical pixel extent used when pre-downscaling artwork for the rotating
/// dynamic lyrics background (`48×48 px` ≈ 9 KB GPU texture, zero real-time blur).
const int kDynamicArtworkCacheExtent = 48;

/// Rotation period (seconds) of the primary clockwise artwork layer.
const double kDynamicArtworkPrimaryPeriodSec = 28.0;

/// Rotation period (seconds) of the secondary counter-clockwise artwork layer.
const double kDynamicArtworkSecondaryPeriodSec = 44.0;

/// Rotation period (seconds) of the tertiary depth artwork layer.
const double kDynamicArtworkTertiaryPeriodSec = 62.0;

/// Minimum frame interval (~30 fps) for the ultra-slow (28–62 s) ambient drift
/// so 60/120 Hz panels do not spend GPU fill-rate on sub-pixel rotations.
const int _kDynamicArtworkFrameIntervalUs = 33000;

/// Lightweight, PowerVR GE8322-friendly dynamic background for synchronized lyrics.
///
/// Pre-downscales the active album artwork into a tiny cached `48×48 px` texture
/// via [ResizeImage] and paints 3 oversized overlapping copies rotating slowly
/// in opposite directions with subtle scale breathing inside a [RepaintBoundary],
/// topped with a 34–40 % dark contrast veil so foreground lyrics and `ShaderMask`
/// sweeps stay razor-sharp with zero `BackdropFilter` or real-time blur cost.
///
/// Automatically pauses its [Ticker] whenever [isPlaying] is `false`, [isActive]
/// is `false`, [enabled] is `false`, the app is backgrounded, or power-save /
/// reduced-motion mode is active.
class DynamicArtworkBackground extends StatefulWidget {
  const DynamicArtworkBackground({
    super.key,
    required this.child,
    this.artworkUrl,
    this.imageProvider,
    this.palette,
    this.accentColor,
    this.enabled = true,
    this.isPlaying = false,
    this.isActive = true,
    this.isPowerSaveMode = false,
  });

  final Widget child;
  final String? artworkUrl;
  final ImageProvider? imageProvider;
  final AlbumPalette? palette;
  final Color? accentColor;
  final bool enabled;
  final bool isPlaying;
  final bool isActive;
  final bool isPowerSaveMode;

  @override
  State<DynamicArtworkBackground> createState() =>
      _DynamicArtworkBackgroundState();
}

class _DynamicArtworkBackgroundState extends State<DynamicArtworkBackground>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  late final Ticker _ticker;
  final ValueNotifier<double> _phaseSeconds = ValueNotifier<double>(0.0);

  double _accumulatedSeconds = 0.0;
  Duration _lastTickElapsed = Duration.zero;
  Duration _lastEmittedTickElapsed = Duration.zero;
  bool _hasEmittedTick = false;
  bool _isAppResumed = true;
  bool _reduceEffects = false;
  bool _tickerModeEnabled = true;

  String? _cachedArtworkUrl;
  ImageProvider? _cachedLowResProvider;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _ticker = createTicker(_onTick);
    _rebuildCachedImageProvider();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    _reduceEffects = widget.isPowerSaveMode || disableAnimations;
    _tickerModeEnabled = TickerMode.valuesOf(context).enabled;
    _syncTickerState();
  }

  @override
  void didUpdateWidget(covariant DynamicArtworkBackground oldWidget) {
    super.didUpdateWidget(oldWidget);
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    _reduceEffects = widget.isPowerSaveMode || disableAnimations;

    if (oldWidget.artworkUrl != widget.artworkUrl ||
        oldWidget.imageProvider != widget.imageProvider) {
      _rebuildCachedImageProvider();
    }
    _syncTickerState();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final bool resumed = state == AppLifecycleState.resumed;
    if (_isAppResumed != resumed) {
      _isAppResumed = resumed;
      _syncTickerState();
    }
  }

  void _rebuildCachedImageProvider() {
    if (widget.imageProvider != null) {
      _cachedArtworkUrl = widget.artworkUrl;
      _cachedLowResProvider = ResizeImage(
        widget.imageProvider!,
        width: kDynamicArtworkCacheExtent,
        height: kDynamicArtworkCacheExtent,
      );
      return;
    }

    final String? trimmed = widget.artworkUrl?.trim();
    if (trimmed == null || trimmed.isEmpty) {
      _cachedArtworkUrl = null;
      _cachedLowResProvider = null;
      return;
    }

    final Uri? parsed = Uri.tryParse(trimmed);
    if (parsed == null ||
        (parsed.scheme != 'http' && parsed.scheme != 'https')) {
      _cachedArtworkUrl = null;
      _cachedLowResProvider = null;
      return;
    }

    if (_cachedArtworkUrl == trimmed && _cachedLowResProvider != null) {
      return;
    }
    _cachedArtworkUrl = trimmed;
    _cachedLowResProvider = ResizeImage(
      NetworkImage(trimmed),
      width: kDynamicArtworkCacheExtent,
      height: kDynamicArtworkCacheExtent,
    );
  }

  bool get _shouldAnimate =>
      mounted &&
      widget.enabled &&
      widget.isPlaying &&
      widget.isActive &&
      _isAppResumed &&
      _tickerModeEnabled &&
      !_reduceEffects;

  void _syncTickerState() {
    if (_shouldAnimate) {
      if (!_ticker.isActive) {
        _lastTickElapsed = Duration.zero;
        _lastEmittedTickElapsed = Duration.zero;
        _hasEmittedTick = false;
        _ticker.start();
      }
    } else {
      _stopTickerPreservingPhase();
    }
  }

  void _stopTickerPreservingPhase() {
    if (_ticker.isActive) {
      _accumulatedSeconds += _lastTickElapsed.inMicroseconds / 1000000.0;
      _lastTickElapsed = Duration.zero;
      _lastEmittedTickElapsed = Duration.zero;
      _hasEmittedTick = false;
      _ticker.stop();
    }
  }

  void _onTick(Duration elapsed) {
    if (!_shouldAnimate) {
      _stopTickerPreservingPhase();
      return;
    }
    _lastTickElapsed = elapsed;
    if (_hasEmittedTick &&
        (elapsed - _lastEmittedTickElapsed).inMicroseconds <
            _kDynamicArtworkFrameIntervalUs) {
      return;
    }
    _hasEmittedTick = true;
    _lastEmittedTickElapsed = elapsed;
    _phaseSeconds.value =
        _accumulatedSeconds + (elapsed.inMicroseconds / 1000000.0);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _stopTickerPreservingPhase();
    _ticker.dispose();
    _phaseSeconds.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (!widget.enabled) {
      return KeyedSubtree(
        key: const ValueKey<String>('dynamic_artwork_background_static'),
        child: AmbientBackground(
          accentColor: widget.accentColor,
          palette: widget.palette,
          isPowerSaveMode: widget.isPowerSaveMode,
          tonalWash: true,
          child: widget.child,
        ),
      );
    }

    final Color primaryColor =
        widget.palette?.primary ?? widget.accentColor ?? FlumusicColors.accent;
    final Color secondaryColor = widget.palette?.secondary ??
        widget.accentColor ??
        FlumusicColors.ambientFallbackSecondary;
    final Color accentMuted =
        widget.palette?.accentMuted ?? FlumusicColors.surfaceContainer;

    final ImageProvider? lowResProvider = _cachedLowResProvider;
    final String layerKey = _cachedArtworkUrl ??
        (widget.imageProvider != null ? 'custom_provider' : 'palette_fallback');

    Widget buildTextureLayer(
      Color fallbackA,
      Color fallbackB,
      double layerOpacity,
    ) {
      final Widget paletteFallback = DecoratedBox(
        decoration: BoxDecoration(
          gradient: RadialGradient(
            center: const Alignment(-0.2, -0.2),
            radius: 0.95,
            colors: <Color>[
              fallbackA.withValues(alpha: 0.85 * layerOpacity),
              fallbackB.withValues(alpha: 0.45 * layerOpacity),
              FlumusicColors.obsidian.withValues(alpha: layerOpacity),
            ],
            stops: const <double>[0.0, 0.55, 1.0],
          ),
        ),
      );

      if (lowResProvider == null) {
        return paletteFallback;
      }

      // Apply layer alpha directly via Image.opacity instead of wrapping the
      // transformed layer in an Opacity widget (which triggers a full-screen
      // offscreen saveLayer allocation every frame).
      return Image(
        image: lowResProvider,
        fit: BoxFit.cover,
        opacity: AlwaysStoppedAnimation<double>(layerOpacity),
        filterQuality: FilterQuality.medium,
        gaplessPlayback: true,
        errorBuilder:
            (BuildContext context, Object error, StackTrace? stackTrace) =>
                paletteFallback,
      );
    }

    final Widget layer1Child = buildTextureLayer(primaryColor, accentMuted, 0.78);
    final Widget layer2Child =
        buildTextureLayer(secondaryColor, primaryColor, 0.56);
    final Widget layer3Child =
        buildTextureLayer(accentMuted, secondaryColor, 0.36);

    final Widget animatedLayers = ClipRect(
      child: AnimatedSwitcher(
        duration: _reduceEffects
            ? Duration.zero
            : const Duration(milliseconds: 520),
        switchInCurve: Curves.easeOutCubic,
        switchOutCurve: Curves.easeInCubic,
        child: ValueListenableBuilder<double>(
          key: ValueKey<String>('dynamic_artwork_layers_$layerKey'),
          valueListenable: _phaseSeconds,
          builder: (BuildContext context, double seconds, _) {
            final double angle1 =
                (seconds / kDynamicArtworkPrimaryPeriodSec) * 2.0 * math.pi;
            final double angle2 =
                -(seconds / kDynamicArtworkSecondaryPeriodSec) * 2.0 * math.pi +
                    0.85;
            final double angle3 =
                (seconds / kDynamicArtworkTertiaryPeriodSec) * 2.0 * math.pi +
                    2.15;

            final double scale1 =
                1.72 + 0.09 * math.sin(seconds * 2.0 * math.pi / 19.0);
            final double scale2 =
                1.86 + 0.10 * math.cos(seconds * 2.0 * math.pi / 31.0);
            final double scale3 =
                1.58 + 0.08 * math.sin(seconds * 2.0 * math.pi / 37.0 + 1.2);

            return Stack(
              fit: StackFit.expand,
              children: <Widget>[
                ColoredBox(
                  color: Color.lerp(
                    FlumusicColors.obsidian,
                    accentMuted,
                    0.28,
                  )!,
                ),
                // Layer 1: clockwise slow drift (28 s)
                Transform.translate(
                  offset: const Offset(-46.0, -58.0),
                  child: Transform(
                    alignment: Alignment.center,
                    transform: Matrix4.identity()
                      ..rotateZ(angle1)
                      ..multiply(Matrix4.diagonal3Values(scale1, scale1, 1.0)),
                    child: layer1Child,
                  ),
                ),
                // Layer 2: counter-clockwise slow drift (44 s)
                Transform.translate(
                  offset: const Offset(54.0, 62.0),
                  child: Transform(
                    alignment: Alignment.center,
                    transform: Matrix4.identity()
                      ..rotateZ(angle2)
                      ..multiply(Matrix4.diagonal3Values(scale2, scale2, 1.0)),
                    child: layer2Child,
                  ),
                ),
                // Layer 3: subtle opposing ambient depth (62 s)
                Transform.translate(
                  offset: const Offset(-28.0, 84.0),
                  child: Transform(
                    alignment: Alignment.center,
                    transform: Matrix4.identity()
                      ..rotateZ(angle3)
                      ..multiply(Matrix4.diagonal3Values(scale3, scale3, 1.0)),
                    child: layer3Child,
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );

    return ColoredBox(
      key: const ValueKey<String>('dynamic_artwork_background_active'),
      color: FlumusicColors.obsidian,
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: IgnorePointer(
              child: RepaintBoundary(
                key: const ValueKey<String>(
                  'dynamic_artwork_repaint_boundary',
                ),
                child: Stack(
                  fit: StackFit.expand,
                  children: <Widget>[
                    animatedLayers,
                    // Subtle 34–40% dark contrast veil so white lyrics and
                    // ShaderMask sweeps remain crisp on bright album covers.
                    const DecoratedBox(
                      key: ValueKey<String>('dynamic_artwork_veil'),
                      decoration: BoxDecoration(
                        gradient: LinearGradient(
                          begin: Alignment.topCenter,
                          end: Alignment.bottomCenter,
                          colors: <Color>[
                            FlumusicColors.artworkVeilTop, // ~34%
                            FlumusicColors.artworkVeilMid, // ~37%
                            FlumusicColors.artworkVeilBottom, // ~40%
                          ],
                          stops: <double>[0.0, 0.5, 1.0],
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          widget.child,
        ],
      ),
    );
  }
}
