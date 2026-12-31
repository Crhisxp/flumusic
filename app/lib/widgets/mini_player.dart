// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'artwork_image.dart';
import 'glass_surface.dart';
import 'marquee_text.dart';
import 'player_controls.dart';

class MiniPlayer extends StatelessWidget {
  const MiniPlayer({
    super.key,
    required this.playbackState,
    required this.onPlayPause,
    this.positionMsListenable,
    this.ambientPalette,
    this.onTap,
    this.isPowerSaveMode = false,
  });

  final PlaybackState playbackState;
  final VoidCallback onPlayPause;
  final ValueListenable<int>? positionMsListenable;
  final AlbumPalette? ambientPalette;
  final VoidCallback? onTap;
  final bool isPowerSaveMode;

  bool get _isBuffering =>
      playbackState.status == PlaybackStatus.buffering ||
      playbackState.status == PlaybackStatus.loading;

  double? _progressValueFor(int positionMs) {
    if (_isBuffering) {
      return null;
    }
    if (playbackState.durationMs <= BigInt.zero) {
      return 0.0;
    }
    final double ratio =
        positionMs.toDouble() / playbackState.durationMs.toDouble();
    return ratio.clamp(0.0, 1.0);
  }

  @override
  Widget build(BuildContext context) {
    final track = playbackState.currentTrack;
    if (track == null) {
      return const SizedBox.shrink();
    }

    const double capsuleRadius = 26.0;
    final isPlaying = playbackState.status == PlaybackStatus.playing;
    final AlbumPalette? palette = ambientPalette;
    final FlumusicVisualStyle visualStyle = FlumusicVisualStyleScope.of(context);
    final bool scrollLongText =
        FlumusicVisualStyleScope.scrollLongTextOf(context);
    final bool isGlass = visualStyle.usesGlass && !isPowerSaveMode;
    final Color progressColor = palette != null
        ? Color.lerp(palette.primary, Colors.white, 0.35)!
        : FlumusicColors.accent;
    final Color surfaceBase = palette != null
        ? Color.lerp(
            FlumusicColors.obsidian,
            palette.accentMuted,
            isGlass ? 0.22 : 0.26,
          )!
        : FlumusicColors.obsidian;

    return Semantics(
      container: true,
      label: '${track.title} by ${track.artist}',
      button: onTap != null,
      child: GlassSurface(
        borderRadius: capsuleRadius,
        useBlur: false,
        variant: GlassSurfaceVariant.regular,
        showOuterShadow: true,
        isPowerSaveMode: isPowerSaveMode,
        backgroundColor: surfaceBase,
        tintColor: palette?.primary,
        borderColor: FlumusicColors.glassBorder,
        padding: EdgeInsets.zero,
        child: SizedBox(
          height: FlumusicLayout.miniPlayerHeight,
          child: ClipRRect(
            borderRadius: BorderRadius.circular(capsuleRadius),
            child: Material(
              type: MaterialType.transparency,
              child: InkWell(
                onTap: onTap,
                borderRadius: BorderRadius.circular(capsuleRadius),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    if (palette != null)
                      IgnorePointer(
                        child: CustomPaint(
                          painter: _MiniPlayerAmbientPainter(
                            primary: palette.primary
                                .withValues(alpha: isGlass ? 0.16 : 0.14),
                            accentMuted: palette.accentMuted
                                .withValues(alpha: isGlass ? 0.07 : 0.06),
                          ),
                        ),
                      ),
                    Padding(
                      padding: const EdgeInsets.fromLTRB(12.0, 0.0, 10.0, 2.0),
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
                                  isPowerSaveMode: isPowerSaveMode,
                                  style: FlumusicTypography.titleMd.copyWith(
                                    fontSize: 14.5,
                                    height: 1.24,
                                    fontWeight: FontWeight.w600,
                                    letterSpacing: -0.15,
                                    color: FlumusicColors.onSurface,
                                  ),
                                ),
                                const SizedBox(height: 1.5),
                                Text(
                                  track.artist,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: FlumusicTypography.bodySm.copyWith(
                                    fontSize: 12.5,
                                    color: FlumusicColors.onSurface
                                        .withValues(alpha: 0.74),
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
                                      valueColor: AlwaysStoppedAnimation<Color>(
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
                              isPowerSaveMode: isPowerSaveMode,
                              child: SizedBox(
                                key: const ValueKey<String>(
                                  'mini_player_play_pause_button',
                                ),
                                width: 44.0,
                                height: 44.0,
                                child: IconButton(
                                  onPressed: onPlayPause,
                                  tooltip: isPlaying ? 'Pause' : 'Play',
                                  padding: EdgeInsets.zero,
                                  icon: LivelyPlayPauseIcon(
                                    isPlaying: isPlaying,
                                    color: FlumusicColors.onSurface,
                                    size: 25.0,
                                    isPowerSaveMode: isPowerSaveMode,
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
                          child: positionMsListenable != null
                              ? ValueListenableBuilder<int>(
                                  valueListenable: positionMsListenable!,
                                  builder: (
                                    BuildContext context,
                                    int positionMs,
                                    _,
                                  ) {
                                    return LinearProgressIndicator(
                                      value: _progressValueFor(positionMs),
                                      minHeight: 2.0,
                                      valueColor: AlwaysStoppedAnimation<Color>(
                                        progressColor,
                                      ),
                                      backgroundColor:
                                          FlumusicColors.onSurface.withValues(
                                        alpha: 0.12,
                                      ),
                                    );
                                  },
                                )
                              : LinearProgressIndicator(
                                  value: _progressValueFor(
                                    playbackState.positionMs.toInt(),
                                  ),
                                  minHeight: 2.0,
                                  valueColor: AlwaysStoppedAnimation<Color>(
                                    progressColor,
                                  ),
                                  backgroundColor:
                                      FlumusicColors.onSurface.withValues(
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
