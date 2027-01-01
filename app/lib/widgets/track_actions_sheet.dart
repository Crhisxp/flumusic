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
  String? sleepTimerLabel,
  ValueChanged<int>? onSetSleepTimerMinutes,
  VoidCallback? onSetSleepTimerEndOfTrack,
  VoidCallback? onCancelSleepTimer,
  VoidCallback? onOpenEqualizer,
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
        sleepTimerLabel: sleepTimerLabel,
        onSetSleepTimerMinutes: onSetSleepTimerMinutes,
        onSetSleepTimerEndOfTrack: onSetSleepTimerEndOfTrack,
        onCancelSleepTimer: onCancelSleepTimer,
        onOpenEqualizer: onOpenEqualizer,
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

/// Shows the reusable Sleep Timer bottom sheet (15/30/45/60 min, end of track,
/// custom minutes, and cancel when active) adapted to Light and Dark themes.
Future<void> showSleepTimerBottomSheet(
  BuildContext context, {
  String? sleepTimerLabel,
  bool isPowerSaveMode = false,
  ValueChanged<int>? onSetSleepTimerMinutes,
  VoidCallback? onSetSleepTimerEndOfTrack,
  VoidCallback? onCancelSleepTimer,
}) {
  final bool isActive =
      sleepTimerLabel != null && sleepTimerLabel.trim().isNotEmpty;
  return showModalBottomSheet<void>(
    context: context,
    backgroundColor: Colors.transparent,
    isScrollControlled: true,
    builder: (BuildContext sheetContext) {
      final ColorScheme scheme = Theme.of(sheetContext).colorScheme;
      return SafeArea(
        top: false,
        child: Padding(
          padding: const EdgeInsets.all(FlumusicSpacing.sm),
          child: GlassSurface(
            borderRadius: FlumusicRadius.xl,
            useBlur: false,
            variant: GlassSurfaceVariant.regular,
            showOuterShadow: true,
            isPowerSaveMode: isPowerSaveMode,
            backgroundColor: scheme.surfaceContainerHigh,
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
                        color: scheme.onSurfaceVariant.withValues(alpha: 0.45),
                        child: const SizedBox(width: 36.0, height: 4.0),
                      ),
                    ),
                  ),
                  const SizedBox(height: FlumusicSpacing.md),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: FlumusicSpacing.md,
                    ),
                    child: Text(
                      'Temporizador de apagado',
                      style: FlumusicTypography.titleMd.copyWith(
                        color: scheme.onSurface,
                      ),
                    ),
                  ),
                  const SizedBox(height: FlumusicSpacing.xs),
                  for (final int minutes in const <int>[15, 30, 45, 60])
                    _ActionRow(
                      key: ValueKey<String>('sleep_timer_preset_$minutes'),
                      icon: CupertinoIcons.clock,
                      label: '$minutes min',
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        onSetSleepTimerMinutes?.call(minutes);
                      },
                    ),
                  if (onSetSleepTimerMinutes != null)
                    _ActionRow(
                      key: const ValueKey<String>('sleep_timer_custom'),
                      icon: CupertinoIcons.slider_horizontal_3,
                      label: 'Personalizado (minutos)',
                      onTap: () async {
                        final NavigatorState nav = Navigator.of(sheetContext);
                        nav.pop();
                        final int? customMinutes =
                            await _showCustomSleepTimerDialog(nav.context);
                        if (customMinutes != null && customMinutes > 0) {
                          onSetSleepTimerMinutes(customMinutes);
                        }
                      },
                    ),
                  if (onSetSleepTimerEndOfTrack != null)
                    _ActionRow(
                      key: const ValueKey<String>('sleep_timer_end_of_track'),
                      icon: CupertinoIcons.music_note,
                      label: 'Al terminar esta canción',
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        onSetSleepTimerEndOfTrack();
                      },
                    ),
                  if (isActive && onCancelSleepTimer != null)
                    _ActionRow(
                      key: const ValueKey<String>('sleep_timer_cancel'),
                      icon: CupertinoIcons.xmark_circle,
                      label: 'Cancelar',
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        onCancelSleepTimer();
                      },
                    ),
                ],
              ),
            ),
          ),
        ),
      );
    },
  );
}

Future<int?> _showCustomSleepTimerDialog(BuildContext context) {
  return showDialog<int>(
    context: context,
    builder: (BuildContext _) => const _CustomSleepTimerDialog(),
  );
}

class _CustomSleepTimerDialog extends StatefulWidget {
  const _CustomSleepTimerDialog();

  @override
  State<_CustomSleepTimerDialog> createState() =>
      _CustomSleepTimerDialogState();
}

class _CustomSleepTimerDialogState extends State<_CustomSleepTimerDialog> {
  final TextEditingController _controller = TextEditingController(text: '20');

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() {
    final int? parsed = int.tryParse(_controller.text.trim());
    if (parsed != null && parsed >= 1 && parsed <= 240) {
      Navigator.of(context).pop(parsed);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      backgroundColor: scheme.surfaceContainerHigh,
      title: Text(
        'Minutos personalizados',
        style: TextStyle(color: scheme.onSurface),
      ),
      content: TextField(
        key: const ValueKey<String>('sleep_timer_custom_field'),
        controller: _controller,
        autofocus: true,
        keyboardType: TextInputType.number,
        decoration: const InputDecoration(
          labelText: 'Minutos (1 - 240)',
          hintText: '20',
        ),
        onSubmitted: (_) => _submit(),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancelar'),
        ),
        FilledButton(
          key: const ValueKey<String>('sleep_timer_custom_confirm'),
          onPressed: _submit,
          child: const Text('Activar'),
        ),
      ],
    );
  }
}

/// Modal action sheet presenting quick actions for a single [Track].
class TrackActionsSheet extends StatelessWidget {
  const TrackActionsSheet({
    super.key,
    required this.track,
    this.isPowerSaveMode = false,
    this.downloadStatus = DownloadStatus.available,
    this.albumId,
    this.sleepTimerLabel,
    this.onSetSleepTimerMinutes,
    this.onSetSleepTimerEndOfTrack,
    this.onCancelSleepTimer,
    this.onOpenEqualizer,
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
  final String? sleepTimerLabel;
  final ValueChanged<int>? onSetSleepTimerMinutes;
  final VoidCallback? onSetSleepTimerEndOfTrack;
  final VoidCallback? onCancelSleepTimer;
  final VoidCallback? onOpenEqualizer;
  final VoidCallback? onToggleDownload;
  final VoidCallback? onPlayNext;
  final VoidCallback? onAddToQueue;
  final VoidCallback? onAddToPlaylist;
  final VoidCallback? onGoToArtist;
  final VoidCallback? onGoToAlbum;
  final VoidCallback? onShare;

  bool get _hasSleepTimerActions =>
      onSetSleepTimerMinutes != null ||
      onSetSleepTimerEndOfTrack != null ||
      onCancelSleepTimer != null;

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
                if (onOpenEqualizer != null)
                  _ActionRow(
                    key: const ValueKey<String>('track_action_equalizer'),
                    icon: CupertinoIcons.slider_horizontal_3,
                    label: 'Ecualizador paramétrico',
                    onTap: () => _handleAction(context, onOpenEqualizer),
                  ),
                if (_hasSleepTimerActions)
                  _ActionRow(
                    key: const ValueKey<String>('track_action_sleep_timer'),
                    icon: (sleepTimerLabel != null &&
                            sleepTimerLabel!.isNotEmpty)
                        ? CupertinoIcons.moon_zzz_fill
                        : CupertinoIcons.moon_zzz,
                    label: 'Temporizador',
                    trailingLabel: sleepTimerLabel,
                    onTap: () => _openSleepTimerSheet(context),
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

  void _openSleepTimerSheet(BuildContext context) {
    final NavigatorState navigator = Navigator.of(context);
    final String? label = sleepTimerLabel;
    final ValueChanged<int>? onMinutes = onSetSleepTimerMinutes;
    final VoidCallback? onEndOfTrack = onSetSleepTimerEndOfTrack;
    final VoidCallback? onCancel = onCancelSleepTimer;
    final bool powerSave = isPowerSaveMode;
    navigator.pop();
    showSleepTimerBottomSheet(
      navigator.context,
      sleepTimerLabel: label,
      isPowerSaveMode: powerSave,
      onSetSleepTimerMinutes: onMinutes,
      onSetSleepTimerEndOfTrack: onEndOfTrack,
      onCancelSleepTimer: onCancel,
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
    this.trailingLabel,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final String? trailingLabel;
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
            if (trailingLabel != null && trailingLabel!.isNotEmpty)
              Text(
                trailingLabel!,
                style: FlumusicTypography.labelSm.copyWith(
                  color: FlumusicColors.accent,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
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
