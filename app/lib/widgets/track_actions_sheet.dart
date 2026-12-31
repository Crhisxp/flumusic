// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'artwork_image.dart';
import 'glass_surface.dart';

/// Displays [TrackActionsSheet] in a translucent modal bottom sheet.
Future<void> showTrackActionsSheet(
  BuildContext context, {
  required Track track,
  bool isPowerSaveMode = false,
  DownloadStatus downloadStatus = DownloadStatus.available,
  String? albumId,
  VoidCallback? onToggleDownload,
  VoidCallback? onPlayNext,
  VoidCallback? onAddToQueue,
  VoidCallback? onAddToPlaylist,
  VoidCallback? onGoToArtist,
  VoidCallback? onGoToAlbum,
  VoidCallback? onShare,
}) {
  return showModalBottomSheet<void>(
    context: context,
    backgroundColor: Colors.transparent,
    isScrollControlled: true,
    builder: (BuildContext sheetContext) {
      return TrackActionsSheet(
        track: track,
        isPowerSaveMode: isPowerSaveMode,
        downloadStatus: downloadStatus,
        albumId: albumId,
        onToggleDownload: onToggleDownload,
        onPlayNext: onPlayNext,
        onAddToQueue: onAddToQueue,
        onAddToPlaylist: onAddToPlaylist,
        onGoToArtist: onGoToArtist,
        onGoToAlbum: onGoToAlbum,
        onShare: onShare,
      );
    },
  );
}

/// Modal action sheet presenting quick actions for a single [Track].
class TrackActionsSheet extends StatelessWidget {
  const TrackActionsSheet({
    super.key,
    required this.track,
    this.isPowerSaveMode = false,
    this.downloadStatus = DownloadStatus.available,
    this.albumId,
    this.onToggleDownload,
    this.onPlayNext,
    this.onAddToQueue,
    this.onAddToPlaylist,
    this.onGoToArtist,
    this.onGoToAlbum,
    this.onShare,
  });

  final Track track;
  final bool isPowerSaveMode;
  final DownloadStatus downloadStatus;
  final String? albumId;
  final VoidCallback? onToggleDownload;
  final VoidCallback? onPlayNext;
  final VoidCallback? onAddToQueue;
  final VoidCallback? onAddToPlaylist;
  final VoidCallback? onGoToArtist;
  final VoidCallback? onGoToAlbum;
  final VoidCallback? onShare;

  bool get _hasAlbumReference {
    final String? explicitId = albumId?.trim();
    if (explicitId != null && explicitId.isNotEmpty) {
      return true;
    }
    final String? albumName = track.album?.trim();
    return albumName != null && albumName.isNotEmpty;
  }

  @override
  Widget build(BuildContext context) {
    final double bottomInset = MediaQuery.paddingOf(context).bottom;

    return SafeArea(
      top: false,
      child: Padding(
        padding: EdgeInsets.fromLTRB(
          FlumusicSpacing.sm,
          FlumusicSpacing.sm,
          FlumusicSpacing.sm,
          FlumusicSpacing.sm + (bottomInset > 0 ? 0.0 : FlumusicSpacing.xs),
        ),
        child: GlassSurface(
          borderRadius: FlumusicRadius.xl,
          useBlur: false,
          variant: GlassSurfaceVariant.regular,
          showOuterShadow: true,
          isPowerSaveMode: isPowerSaveMode,
          backgroundColor: FlumusicColors.surfaceContainer,
          padding: const EdgeInsets.only(
            top: FlumusicSpacing.smMd,
            bottom: FlumusicSpacing.sm,
          ),
          child: Material(
            type: MaterialType.transparency,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Center(
                  child: ClipRRect(
                    borderRadius: FlumusicRadius.fullRadius,
                    child: ColoredBox(
                      color: FlumusicColors.muted.withValues(alpha: 0.6),
                      child: const SizedBox(width: 36.0, height: 4.0),
                    ),
                  ),
                ),
                const SizedBox(height: FlumusicSpacing.md),
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.md,
                  ),
                  child: Row(
                    children: <Widget>[
                      _TrackArtwork(
                        artworkUrl: track.artworkUrl,
                        size: 48.0,
                      ),
                      const SizedBox(width: FlumusicSpacing.md),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Text(
                              track.title,
                              style: FlumusicTypography.titleMd,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                            const SizedBox(height: 2.0),
                            Text(
                              track.artist,
                              style: FlumusicTypography.bodySm,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: FlumusicSpacing.md),
                const Divider(
                  height: 1.0,
                  thickness: 1.0,
                  color: FlumusicColors.glassBorder,
                ),
                const SizedBox(height: FlumusicSpacing.xs),
                if (onToggleDownload != null)
                  _ActionRow(
                    icon: switch (downloadStatus) {
                      DownloadStatus.downloaded =>
                        CupertinoIcons.checkmark_circle_fill,
                      DownloadStatus.downloading =>
                        CupertinoIcons.xmark_circle,
                      DownloadStatus.available ||
                      DownloadStatus.failed =>
                        CupertinoIcons.arrow_down_circle,
                    },
                    label: switch (downloadStatus) {
                      DownloadStatus.downloaded => 'Eliminar descarga',
                      DownloadStatus.downloading => 'Cancelar descarga',
                      DownloadStatus.available ||
                      DownloadStatus.failed =>
                        'Descargar sin conexión',
                    },
                    onTap: () => _handleAction(context, onToggleDownload),
                  ),
                _ActionRow(
                  icon: CupertinoIcons.text_insert,
                  label: 'Play Next',
                  onTap: () => _handleAction(context, onPlayNext),
                ),
                _ActionRow(
                  icon: CupertinoIcons.music_note_list,
                  label: 'Add to Queue',
                  onTap: () => _handleAction(context, onAddToQueue),
                ),
                _ActionRow(
                  icon: CupertinoIcons.text_badge_plus,
                  label: 'Add to Playlist',
                  onTap: () => _handleAction(context, onAddToPlaylist),
                ),
                _ActionRow(
                  icon: CupertinoIcons.person,
                  label: 'Go to Artist',
                  onTap: () => _handleAction(context, onGoToArtist),
                ),
                if (_hasAlbumReference && onGoToAlbum != null)
                  _ActionRow(
                    key: const ValueKey<String>('track_action_go_to_album'),
                    icon: CupertinoIcons.music_albums,
                    label: 'Ir al álbum',
                    onTap: () => _handleAction(context, onGoToAlbum),
                  ),
                _ActionRow(
                  icon: CupertinoIcons.share,
                  label: 'Share',
                  onTap: () => _handleAction(context, onShare),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  void _handleAction(BuildContext context, VoidCallback? callback) {
    Navigator.of(context).pop();
    callback?.call();
  }
}

class _ActionRow extends StatelessWidget {
  const _ActionRow({
    super.key,
    required this.icon,
    required this.label,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: FlumusicSpacing.md,
          vertical: FlumusicSpacing.sm + 4.0,
        ),
        child: Row(
          children: <Widget>[
            Icon(
              icon,
              size: 22.0,
              color: FlumusicColors.onSurface,
            ),
            const SizedBox(width: FlumusicSpacing.md),
            Expanded(
              child: Text(
                label,
                style: FlumusicTypography.bodyMd.copyWith(
                  fontWeight: FontWeight.w500,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _TrackArtwork extends StatelessWidget {
  const _TrackArtwork({
    required this.artworkUrl,
    required this.size,
  });

  final String? artworkUrl;
  final double size;

  @override
  Widget build(BuildContext context) {
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.sm);
    final Widget fallback = Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainer,
        borderRadius: radius,
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: const Icon(
        CupertinoIcons.music_note,
        size: 22.0,
        color: FlumusicColors.onSurfaceVariant,
      ),
    );

    if (artworkUrl == null || artworkUrl!.isEmpty) {
      return fallback;
    }

    return ClipRRect(
      borderRadius: radius,
      child: FlumusicNetworkImage(
        url: artworkUrl!,
        width: size,
        height: size,
        fit: BoxFit.cover,
        errorBuilder:
            (BuildContext context, Object error, StackTrace? stackTrace) =>
                fallback,
      ),
    );
  }
}
