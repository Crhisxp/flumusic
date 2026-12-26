// ignore: deprecated_member_use
import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'glass_surface.dart';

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

    final isPlaying = playbackState.status == PlaybackStatus.playing;
    final AlbumPalette? palette = ambientPalette;
    final Color progressColor = palette != null
        ? Color.lerp(palette.primary, Colors.white, 0.35)!
        : FlumusicColors.accent;

    return Semantics(
      container: true,
      label: '${track.title} by ${track.artist}',
      button: onTap != null,
      child: GlassSurface(
        borderRadius: FlumusicRadius.lg,
        useBlur: false,
        isPowerSaveMode: isPowerSaveMode,
        padding: EdgeInsets.zero,
        child: SizedBox(
          height: FlumusicLayout.miniPlayerHeight,
          child: ClipRRect(
            borderRadius: BorderRadius.circular(FlumusicRadius.lg),
            child: Material(
              type: MaterialType.transparency,
              child: InkWell(
                onTap: onTap,
                borderRadius: BorderRadius.circular(FlumusicRadius.lg),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    if (palette != null)
                      IgnorePointer(
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            gradient: LinearGradient(
                              begin: Alignment.centerLeft,
                              end: Alignment.centerRight,
                              colors: <Color>[
                                palette.primary.withValues(alpha: 0.16),
                                palette.accentMuted.withValues(alpha: 0.18),
                                palette.secondary.withValues(alpha: 0.12),
                              ],
                            ),
                          ),
                        ),
                      ),
                    Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.sm + 4,
                      ),
                      child: Row(
                        children: [
                          _ArtworkThumbnail(artworkUrl: track.artworkUrl),
                          const SizedBox(width: FlumusicSpacing.sm + 4),
                          Expanded(
                            child: Column(
                              mainAxisAlignment: MainAxisAlignment.center,
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  track.title,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: FlumusicTypography.titleMd.copyWith(
                                    color: FlumusicColors.onSurface,
                                  ),
                                ),
                                const SizedBox(height: 2),
                                Text(
                                  track.artist,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: FlumusicTypography.bodySm.copyWith(
                                    color: FlumusicColors.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          const SizedBox(width: FlumusicSpacing.sm),
                          if (_isBuffering)
                            SizedBox(
                              width: 48,
                              height: 48,
                              child: Center(
                                child: Semantics(
                                  label: 'Buffering',
                                  child: SizedBox(
                                    width: 20,
                                    height: 20,
                                    child: CircularProgressIndicator(
                                      strokeWidth: 2.2,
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
                            IconButton(
                              onPressed: onPlayPause,
                              tooltip: isPlaying ? 'Pause' : 'Play',
                              icon: Icon(
                                isPlaying
                                    ? Icons.pause_rounded
                                    : Icons.play_arrow_rounded,
                                color: FlumusicColors.onSurface,
                                size: 28,
                              ),
                            ),
                        ],
                      ),
                    ),
                    Positioned(
                      left: 0,
                      right: 0,
                      bottom: 0,
                      child: positionMsListenable != null
                          ? ValueListenableBuilder<int>(
                              valueListenable: positionMsListenable!,
                              builder: (BuildContext context, int positionMs, _) {
                                return LinearProgressIndicator(
                                  value: _progressValueFor(positionMs),
                                  minHeight: 2,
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
                              minHeight: 2,
                              valueColor: AlwaysStoppedAnimation<Color>(
                                progressColor,
                              ),
                              backgroundColor:
                                  FlumusicColors.onSurface.withValues(
                                alpha: 0.12,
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
      width: 44,
      height: 44,
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainer,
        borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      ),
      child: const Icon(
        Icons.music_note_rounded,
        color: FlumusicColors.onSurfaceVariant,
        size: 22,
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
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: Image.network(
        url,
        width: 44,
        height: 44,
        fit: BoxFit.cover,
        errorBuilder: (context, error, stackTrace) => _buildPlaceholder(),
      ),
    );
  }
}
