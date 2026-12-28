// ignore: deprecated_member_use
import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'artwork_image.dart';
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
    final Color surfaceBase = palette != null
        ? Color.lerp(FlumusicColors.surfaceContainerLow, palette.accentMuted, 0.22)!
        : FlumusicColors.surfaceContainer;

    return Semantics(
      container: true,
      label: '${track.title} by ${track.artist}',
      button: onTap != null,
      child: DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(FlumusicRadius.lg),
          boxShadow: <BoxShadow>[
            BoxShadow(
              color: Colors.black.withValues(alpha: 0.36),
              blurRadius: 18.0,
              offset: const Offset(0.0, 6.0),
            ),
          ],
        ),
        child: GlassSurface(
          borderRadius: FlumusicRadius.lg,
          useBlur: false,
          isPowerSaveMode: isPowerSaveMode,
          backgroundColor: surfaceBase.withValues(alpha: 0.96),
          borderColor: Colors.white.withValues(alpha: 0.10),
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
                                  palette.primary.withValues(alpha: 0.20),
                                  palette.accentMuted.withValues(alpha: 0.10),
                                  const Color(0x00000000),
                                ],
                                stops: const <double>[0.0, 0.55, 1.0],
                              ),
                            ),
                          ),
                        ),
                      Padding(
                        padding: const EdgeInsets.fromLTRB(10.0, 0.0, 8.0, 2.0),
                        child: Row(
                          children: [
                            _ArtworkThumbnail(artworkUrl: track.artworkUrl),
                            const SizedBox(width: 12.0),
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
                                      fontSize: 14.5,
                                      height: 1.25,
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
                                          .withValues(alpha: 0.68),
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
                              Container(
                                width: 42.0,
                                height: 42.0,
                                decoration: BoxDecoration(
                                  color: Colors.white.withValues(alpha: 0.08),
                                  shape: BoxShape.circle,
                                ),
                                child: IconButton(
                                  onPressed: onPlayPause,
                                  tooltip: isPlaying ? 'Pause' : 'Play',
                                  padding: EdgeInsets.zero,
                                  icon: Icon(
                                    isPlaying
                                        ? Icons.pause_rounded
                                        : Icons.play_arrow_rounded,
                                    color: FlumusicColors.onSurface,
                                    size: 25,
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      Positioned(
                        left: 0,
                        right: 0,
                        bottom: 0,
                        child: RepaintBoundary(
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
                                        alpha: 0.09,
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
                                    alpha: 0.09,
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
        borderRadius: BorderRadius.circular(10.0),
        border: Border.all(
          color: Colors.white.withValues(alpha: 0.08),
        ),
      ),
      child: const Icon(
        Icons.music_note_rounded,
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

    return Container(
      width: 46,
      height: 46,
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(10.0),
        border: Border.all(
          color: Colors.white.withValues(alpha: 0.08),
        ),
      ),
      clipBehavior: Clip.antiAlias,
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
