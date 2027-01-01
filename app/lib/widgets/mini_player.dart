// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show HapticFeedback;

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'artwork_image.dart';
import 'glass_surface.dart';
import 'marquee_text.dart';
import 'player_controls.dart';

class MiniPlayer extends StatefulWidget {
  const MiniPlayer({
    super.key,
    required this.playbackState,
    required this.onPlayPause,
    this.positionMsListenable,
    this.ambientPalette,
    this.onTap,
    this.onNextTrack,
    this.onPreviousTrack,
    this.isPowerSaveMode = false,
  });

  final PlaybackState playbackState;
  final VoidCallback onPlayPause;
  final ValueListenable<int>? positionMsListenable;
  final AlbumPalette? ambientPalette;
  final VoidCallback? onTap;
  final VoidCallback? onNextTrack;
  final VoidCallback? onPreviousTrack;
  final bool isPowerSaveMode;

  @override
  State<MiniPlayer> createState() => _MiniPlayerState();
}

class _MiniPlayerState extends State<MiniPlayer> {
  static const double _kHorizontalSkipThreshold = 72.0;
  static const double _kVerticalOpenThreshold = 48.0;
  static const double _kVerticalOpenVelocity = 300.0;

  double _dragDx = 0.0;
  double _dragDy = 0.0;

  bool get _isBuffering =>
      widget.playbackState.status == PlaybackStatus.buffering ||
      widget.playbackState.status == PlaybackStatus.loading;

  double? _progressValueFor(int positionMs) {
    if (_isBuffering) {
      return null;
    }
    if (widget.playbackState.durationMs <= BigInt.zero) {
      return 0.0;
    }
    final double ratio =
        positionMs.toDouble() / widget.playbackState.durationMs.toDouble();
    return ratio.clamp(0.0, 1.0);
  }

  void _handleHorizontalDragEnd(DragEndDetails details) {
    final double dx = _dragDx;
    _dragDx = 0.0;
    if (dx <= -_kHorizontalSkipThreshold && widget.onNextTrack != null) {
      HapticFeedback.lightImpact();
      widget.onNextTrack!.call();
    } else if (dx >= _kHorizontalSkipThreshold &&
        widget.onPreviousTrack != null) {
      HapticFeedback.lightImpact();
      widget.onPreviousTrack!.call();
    }
  }

  void _handleVerticalDragEnd(DragEndDetails details) {
    final double dy = _dragDy;
    final double velocity = details.primaryVelocity ?? 0.0;
    _dragDy = 0.0;
    if ((dy <= -_kVerticalOpenThreshold || velocity <= -_kVerticalOpenVelocity) &&
        widget.onTap != null) {
      widget.onTap!.call();
    }
  }

  @override
  Widget build(BuildContext context) {
    final track = widget.playbackState.currentTrack;
    if (track == null) {
      return const SizedBox.shrink();
    }

    const double capsuleRadius = 26.0;
    final isPlaying = widget.playbackState.status == PlaybackStatus.playing;
    final AlbumPalette? palette = widget.ambientPalette;
    final FlumusicVisualStyle visualStyle = FlumusicVisualStyleScope.of(context);
    final bool scrollLongText =
        FlumusicVisualStyleScope.scrollLongTextOf(context);
    final bool isGlass = visualStyle.usesGlass && !widget.isPowerSaveMode;
    final ThemeData theme = Theme.of(context);
    final AppThemeMode scopeMode = FlumusicVisualStyleScope.themeModeOf(context);
    final AppThemeMode resolvedMode = theme.brightness == Brightness.light
        ? AppThemeMode.light
        : (scopeMode == AppThemeMode.amoled ||
                theme.scaffoldBackgroundColor == FlumusicAmoledColors.surface
            ? AppThemeMode.amoled
            : scopeMode);
    final LiquidGlassThemePreset glassPreset = FlumusicGlassPresets.resolve(
      themeMode: resolvedMode,
      brightness: theme.brightness,
    );
    final Color progressColor = palette != null
        ? Color.lerp(
            palette.primary,
            glassPreset.isLightTheme
                ? FlumusicLightColors.onSurface
                : Colors.white,
            glassPreset.isLightTheme ? 0.22 : 0.35,
          )!
        : theme.colorScheme.tertiary;
    final Color baseSurface = isGlass
        ? glassPreset.tintColor
        : glassPreset.normalSurfaceColor;
    final Color surfaceBase = palette != null
        ? Color.lerp(
            baseSurface,
            palette.accentMuted,
            glassPreset.isLightTheme
                ? (isGlass ? 0.05 : 0.09)
                : (isGlass ? 0.11 : 0.22),
          )!
        : baseSurface;
    final Color primaryInk = glassPreset.foregroundPrimaryColor;
    final Color secondaryInk = glassPreset.isLightTheme
        ? glassPreset.foregroundSecondaryColor
        : primaryInk.withValues(alpha: 0.86);
    final List<Shadow>? glassContentShadows =
        isGlass ? glassPreset.contentShadows : null;

    return Semantics(
      container: true,
      label: '${track.title} by ${track.artist}',
      button: widget.onTap != null,
      child: GestureDetector(
        key: const ValueKey<String>('mini_player_gesture_surface'),
        behavior: HitTestBehavior.translucent,
        onHorizontalDragStart: (widget.onNextTrack != null ||
                widget.onPreviousTrack != null)
            ? (_) => _dragDx = 0.0
            : null,
        onHorizontalDragUpdate: (widget.onNextTrack != null ||
                widget.onPreviousTrack != null)
            ? (DragUpdateDetails details) => _dragDx += details.delta.dx
            : null,
        onHorizontalDragEnd: (widget.onNextTrack != null ||
                widget.onPreviousTrack != null)
            ? _handleHorizontalDragEnd
            : null,
        onHorizontalDragCancel: () => _dragDx = 0.0,
        onVerticalDragStart:
            widget.onTap != null ? (_) => _dragDy = 0.0 : null,
        onVerticalDragUpdate: widget.onTap != null
            ? (DragUpdateDetails details) => _dragDy += details.delta.dy
            : null,
        onVerticalDragEnd:
            widget.onTap != null ? _handleVerticalDragEnd : null,
        onVerticalDragCancel: () => _dragDy = 0.0,
        child: SizedBox(
          height: FlumusicLayout.miniPlayerHeight,
          child: GlassSurface(
            key: const ValueKey<String>('mini_player_glass_surface'),
            borderRadius: capsuleRadius,
            useBlur: false,
            variant: GlassSurfaceVariant.regular,
            showOuterShadow: true,
            isPowerSaveMode: widget.isPowerSaveMode,
            backgroundColor: surfaceBase,
            tintColor: palette?.primary,
            borderColor: FlumusicColors.glassBorder,
            padding: EdgeInsets.zero,
            child: ClipRRect(
              borderRadius: BorderRadius.circular(capsuleRadius),
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(
                  onTap: widget.onTap,
                  borderRadius: BorderRadius.circular(capsuleRadius),
                  child: Stack(
                    fit: StackFit.expand,
                    children: [
                      if (palette != null)
                        IgnorePointer(
                          child: CustomPaint(
                            painter: _MiniPlayerAmbientPainter(
                              primary: palette.primary.withValues(
                                alpha: glassPreset.isLightTheme
                                    ? (isGlass ? 0.04 : 0.08)
                                    : (isGlass ? 0.06 : 0.14),
                              ),
                              accentMuted: palette.accentMuted.withValues(
                                alpha: glassPreset.isLightTheme
                                    ? (isGlass ? 0.02 : 0.04)
                                    : (isGlass ? 0.025 : 0.06),
                              ),
                            ),
                          ),
                        ),
                      Padding(
                        padding:
                            const EdgeInsets.fromLTRB(12.0, 0.0, 10.0, 2.0),
                        child: Row(
                          children: [
                            _ArtworkThumbnail(artworkUrl: track.artworkUrl),
                            const SizedBox(width: 12.0),
                            Expanded(
                              child: Column(
                                mainAxisAlignment: MainAxisAlignment.center,
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  MarqueeText(
                                    track.title,
                                    enabled: scrollLongText,
                                    isPowerSaveMode: widget.isPowerSaveMode,
                                    style: FlumusicTypography.titleMd.copyWith(
                                      fontSize: 14.5,
                                      height: 1.24,
                                      fontWeight: FontWeight.w600,
                                      letterSpacing: -0.15,
                                      color: primaryInk,
                                      shadows: glassContentShadows,
                                    ),
                                  ),
                                  const SizedBox(height: 1.5),
                                  Text(
                                    track.artist,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: FlumusicTypography.bodySm.copyWith(
                                      fontSize: 12.5,
                                      color: secondaryInk,
                                      shadows: glassContentShadows,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            const SizedBox(width: FlumusicSpacing.xs),
                            if (_isBuffering)
                              SizedBox(
                                width: 44,
                                height: 44,
                                child: Center(
                                  child: Semantics(
                                    label: 'Buffering',
                                    child: SizedBox(
                                      width: 18,
                                      height: 18,
                                      child: CircularProgressIndicator(
                                        strokeWidth: 2.0,
                                        valueColor:
                                            AlwaysStoppedAnimation<Color>(
                                          progressColor,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              )
                            else
                              LivelyPressButton(
                                heavyHaptic: true,
                                pressedScale: 0.92,
                                isPowerSaveMode: widget.isPowerSaveMode,
                                child: SizedBox(
                                  key: const ValueKey<String>(
                                    'mini_player_play_pause_button',
                                  ),
                                  width: 44.0,
                                  height: 44.0,
                                  child: IconButton(
                                    onPressed: widget.onPlayPause,
                                    tooltip: isPlaying ? 'Pause' : 'Play',
                                    padding: EdgeInsets.zero,
                                    icon: LivelyPlayPauseIcon(
                                      isPlaying: isPlaying,
                                      color: primaryInk,
                                      size: 25.0,
                                      isPowerSaveMode: widget.isPowerSaveMode,
                                      shadows: glassContentShadows,
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      Positioned(
                        left: 20,
                        right: 20,
                        bottom: 2,
                        child: RepaintBoundary(
                          child: ClipRRect(
                            borderRadius: FlumusicRadius.fullRadius,
                            child: widget.positionMsListenable != null
                                ? ValueListenableBuilder<int>(
                                    valueListenable:
                                        widget.positionMsListenable!,
                                    builder: (
                                      BuildContext context,
                                      int positionMs,
                                      _,
                                    ) {
                                      return LinearProgressIndicator(
                                        value: _progressValueFor(positionMs),
                                        minHeight: 2.0,
                                        valueColor:
                                            AlwaysStoppedAnimation<Color>(
                                          progressColor,
                                        ),
                                        backgroundColor: primaryInk.withValues(
                                          alpha: 0.12,
                                        ),
                                      );
                                    },
                                  )
                                : LinearProgressIndicator(
                                    value: _progressValueFor(
                                      widget.playbackState.positionMs.toInt(),
                                    ),
                                    minHeight: 2.0,
                                    valueColor: AlwaysStoppedAnimation<Color>(
                                      progressColor,
                                    ),
                                    backgroundColor: primaryInk.withValues(
                                      alpha: 0.12,
                                    ),
                                  ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _ArtworkThumbnail extends StatelessWidget {
  const _ArtworkThumbnail({required this.artworkUrl});

  final String? artworkUrl;

  Widget _buildPlaceholder() {
    return Container(
      width: 46,
      height: 46,
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainer,
        borderRadius: BorderRadius.circular(14.0),
      ),
      child: const Icon(
        CupertinoIcons.music_note,
        color: FlumusicColors.onSurfaceVariant,
        size: 21,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final url = artworkUrl;
    if (url == null || url.isEmpty) {
      return _buildPlaceholder();
    }

    return ClipRRect(
      borderRadius: FlumusicRadius.baseRadius,
      child: FlumusicNetworkImage(
        url: url,
        width: 46,
        height: 46,
        fit: BoxFit.cover,
        errorBuilder: (context, error, stackTrace) => _buildPlaceholder(),
      ),
    );
  }
}

class _MiniPlayerAmbientPainter extends CustomPainter {
  const _MiniPlayerAmbientPainter({
    required this.primary,
    required this.accentMuted,
  });

  final Color primary;
  final Color accentMuted;

  @override
  void paint(Canvas canvas, Size size) {
    final Rect bounds = Offset.zero & size;
    final Paint paint = Paint()
      ..shader = LinearGradient(
        begin: Alignment.centerLeft,
        end: Alignment.centerRight,
        colors: <Color>[
          primary,
          accentMuted,
          const Color(0x00000000),
        ],
        stops: const <double>[0.0, 0.55, 1.0],
      ).createShader(bounds);
    canvas.drawRect(bounds, paint);
  }

  @override
  bool shouldRepaint(covariant _MiniPlayerAmbientPainter oldDelegate) {
    return oldDelegate.primary != primary ||
        oldDelegate.accentMuted != accentMuted;
  }
}
