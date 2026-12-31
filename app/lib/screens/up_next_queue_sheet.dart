// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/artwork_image.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';

/// Displays [UpNextQueueSheet] (SCR-06) in a translucent modal bottom sheet.
Future<void> showUpNextQueueSheet(
  BuildContext context, {
  FlumusicViewState state = FlumusicViewState.active,
  AudioQueue? queue,
  bool isPlaying = true,
  bool isPowerSaveMode = false,
  bool autoplayEnabled = false,
  bool isLoadingAutoplay = false,
  String errorTitle = 'Unable to load queue',
  String errorMessage = 'There was a problem updating the playback queue.',
  String? errorCode,
  VoidCallback? onRetry,
  VoidCallback? onExplore,
  VoidCallback? onToggleShuffle,
  VoidCallback? onCycleRepeat,
  ValueChanged<bool>? onToggleAutoplay,
  void Function(int oldIndex, int newIndex)? onReorder,
  ValueChanged<int>? onSelectTrack,
  ValueChanged<int>? onRemoveTrack,
}) {
  return showModalBottomSheet<void>(
    context: context,
    backgroundColor: Colors.transparent,
    isScrollControlled: true,
    builder: (BuildContext sheetContext) {
      return FractionallySizedBox(
        heightFactor: 0.85,
        child: UpNextQueueSheet(
          state: state,
          queue: queue,
          isPlaying: isPlaying,
          isPowerSaveMode: isPowerSaveMode,
          autoplayEnabled: autoplayEnabled,
          isLoadingAutoplay: isLoadingAutoplay,
          errorTitle: errorTitle,
          errorMessage: errorMessage,
          errorCode: errorCode,
          onRetry: onRetry,
          onExplore: onExplore,
          onToggleShuffle: onToggleShuffle,
          onCycleRepeat: onCycleRepeat,
          onToggleAutoplay: onToggleAutoplay,
          onReorder: onReorder,
          onSelectTrack: onSelectTrack,
          onRemoveTrack: onRemoveTrack,
        ),
      );
    },
  );
}

/// SCR-06: Up Next Queue sheet supporting loading, empty, error, and active
/// playback queue states with drag-to-reorder upcoming items.
class UpNextQueueSheet extends StatelessWidget {
  const UpNextQueueSheet({
    super.key,
    this.state = FlumusicViewState.active,
    this.queue,
    this.isPlaying = true,
    this.isPowerSaveMode = false,
    this.autoplayEnabled = false,
    this.isLoadingAutoplay = false,
    this.errorTitle = 'Unable to load queue',
    this.errorMessage = 'There was a problem updating the playback queue.',
    this.errorCode,
    this.onRetry,
    this.onExplore,
    this.onToggleShuffle,
    this.onCycleRepeat,
    this.onToggleAutoplay,
    this.onReorder,
    this.onSelectTrack,
    this.onRemoveTrack,
  });

  final FlumusicViewState state;
  final AudioQueue? queue;
  final bool isPlaying;
  final bool isPowerSaveMode;
  final bool autoplayEnabled;
  final bool isLoadingAutoplay;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final VoidCallback? onRetry;
  final VoidCallback? onExplore;
  final VoidCallback? onToggleShuffle;
  final VoidCallback? onCycleRepeat;
  final ValueChanged<bool>? onToggleAutoplay;
  final void Function(int oldIndex, int newIndex)? onReorder;
  final ValueChanged<int>? onSelectTrack;
  final ValueChanged<int>? onRemoveTrack;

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
              mainAxisSize: MainAxisSize.max,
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
                Expanded(
                  child: _buildBody(),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildBody() {
    switch (state) {
      case FlumusicViewState.loading:
        return SingleChildScrollView(
          child: FlumusicSkeletonList(isPowerSaveMode: isPowerSaveMode),
        );
      case FlumusicViewState.empty:
        return _buildEmptyState();
      case FlumusicViewState.error:
        return Center(
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.md,
            ),
            child: FlumusicErrorCard(
              title: errorTitle,
              message: errorMessage,
              errorCode: errorCode,
              onRetry: onRetry ?? () {},
              isPowerSaveMode: isPowerSaveMode,
            ),
          ),
        );
      case FlumusicViewState.active:
        final AudioQueue? currentQueue = queue;
        if (currentQueue == null || currentQueue.items.isEmpty) {
          return _buildEmptyState();
        }
        return _buildActiveQueue(currentQueue);
    }
  }

  Widget _buildEmptyState() {
    return FlumusicEmptyState(
      icon: CupertinoIcons.music_note_list,
      title: 'Your queue is empty',
      subtitle: 'Add tracks from Search or Home to build your Up Next queue.',
      actionLabel: onExplore != null ? 'Explore' : null,
      onAction: onExplore,
    );
  }

  Widget _buildActiveQueue(AudioQueue currentQueue) {
    final List<Track> items = currentQueue.items;
    final int? rawIndex = currentQueue.currentIndex?.toInt();
    final bool hasValidCurrent =
        rawIndex != null && rawIndex >= 0 && rawIndex < items.length;
    final Track? currentTrack = hasValidCurrent ? items[rawIndex] : null;
    final int upcomingOffset = hasValidCurrent ? rawIndex + 1 : 0;
    final List<Track> upcomingTracks = items.sublist(upcomingOffset);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        if (currentTrack != null) ...<Widget>[
          Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.md,
            ),
            child: _CurrentTrackCard(
              track: currentTrack,
              isPlaying: isPlaying,
            ),
          ),
          const SizedBox(height: FlumusicSpacing.lg),
        ],
        Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.md,
          ),
          child: Row(
            children: <Widget>[
              const Expanded(
                child: Text(
                  'Playing Next',
                  style: FlumusicTypography.headlineMd,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              _ModePillButton(
                icon: CupertinoIcons.shuffle,
                label: 'Shuffle',
                isActive: currentQueue.shuffleEnabled,
                onTap: onToggleShuffle,
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              _ModePillButton(
                icon: currentQueue.repeatMode == RepeatMode.one
                    ? CupertinoIcons.repeat_1
                    : CupertinoIcons.repeat,
                label: 'Repeat',
                isActive: currentQueue.repeatMode != RepeatMode.off,
                onTap: onCycleRepeat,
              ),
            ],
          ),
        ),
        const SizedBox(height: FlumusicSpacing.sm + 4.0),
        Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.md,
          ),
          child: _AutoplayBar(
            enabled: autoplayEnabled,
            isLoading: isLoadingAutoplay,
            onToggle: onToggleAutoplay,
          ),
        ),
        const SizedBox(height: FlumusicSpacing.sm + 4.0),
        Expanded(
          child: upcomingTracks.isEmpty
              ? const Center(
                  child: Padding(
                    padding: EdgeInsets.all(FlumusicSpacing.lg),
                    child: Text(
                      'No upcoming tracks in queue.',
                      style: FlumusicTypography.bodySm,
                      textAlign: TextAlign.center,
                    ),
                  ),
                )
              : ReorderableListView.builder(
                  buildDefaultDragHandles: false,
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.sm,
                  ),
                  itemCount: upcomingTracks.length,
                  onReorderItem: (int oldIndex, int newIndex) {
                    onReorder?.call(oldIndex, newIndex);
                  },
                  itemBuilder: (BuildContext context, int index) {
                    final Track track = upcomingTracks[index];
                    final int absoluteIndex = upcomingOffset + index;
                    final Widget row = _QueueTrackTile(
                      key: ValueKey<String>(
                        '${track.id.provider.name}:${track.id.externalId}:$absoluteIndex',
                      ),
                      index: index,
                      track: track,
                      onTap: onSelectTrack != null
                          ? () => onSelectTrack!(absoluteIndex)
                          : null,
                    );

                    if (onRemoveTrack == null) {
                      return row;
                    }

                    return Dismissible(
                      key: ValueKey<String>(
                        'dismiss:${track.id.provider.name}:${track.id.externalId}:$absoluteIndex',
                      ),
                      direction: DismissDirection.endToStart,
                      onDismissed: (DismissDirection direction) {
                        onRemoveTrack!(absoluteIndex);
                      },
                      background: Container(
                        alignment: Alignment.centerRight,
                        padding: const EdgeInsets.only(
                          right: FlumusicSpacing.md,
                        ),
                        color: FlumusicColors.error.withValues(alpha: 0.2),
                        child: const Icon(
                          CupertinoIcons.trash,
                          color: FlumusicColors.error,
                        ),
                      ),
                      child: row,
                    );
                  },
                ),
        ),
      ],
    );
  }
}

class _CurrentTrackCard extends StatelessWidget {
  const _CurrentTrackCard({
    required this.track,
    required this.isPlaying,
  });

  final Track track;
  final bool isPlaying;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(FlumusicSpacing.sm + 4.0),
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.lg),
        border: Border.all(
          color: FlumusicColors.glassBorder,
          width: 1.0,
        ),
      ),
      child: Row(
        children: <Widget>[
          _QueueArtwork(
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
          const SizedBox(width: FlumusicSpacing.sm),
          Icon(
            CupertinoIcons.waveform,
            size: 22.0,
            color: isPlaying
                ? FlumusicColors.accent
                : FlumusicColors.onSurfaceVariant,
          ),
        ],
      ),
    );
  }
}

class _AutoplayBar extends StatelessWidget {
  const _AutoplayBar({
    required this.enabled,
    required this.isLoading,
    this.onToggle,
  });

  final bool enabled;
  final bool isLoading;
  final ValueChanged<bool>? onToggle;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.md,
        vertical: FlumusicSpacing.sm,
      ),
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.lg),
        border: Border.all(
          color: enabled
              ? FlumusicColors.accent.withValues(alpha: 0.4)
              : FlumusicColors.glassBorder,
          width: 1.0,
        ),
      ),
      child: Row(
        children: <Widget>[
          Icon(
            CupertinoIcons.infinite,
            size: 20.0,
            color: enabled
                ? FlumusicColors.accent
                : FlumusicColors.onSurfaceVariant,
          ),
          const SizedBox(width: FlumusicSpacing.sm + 4.0),
          const Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  'Autoplay',
                  style: FlumusicTypography.titleMd,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                Text(
                  'Sugerencias coherentes al final de la cola',
                  style: FlumusicTypography.bodySm,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ],
            ),
          ),
          if (isLoading) ...<Widget>[
            const SizedBox(width: FlumusicSpacing.sm),
            const SizedBox(
              width: 16.0,
              height: 16.0,
              child: CircularProgressIndicator(
                strokeWidth: 2.0,
                color: FlumusicColors.accent,
              ),
            ),
          ],
          const SizedBox(width: FlumusicSpacing.xs),
          Switch(
            value: enabled,
            onChanged: onToggle,
            activeThumbColor: FlumusicColors.accent,
          ),
        ],
      ),
    );
  }
}

class _ModePillButton extends StatelessWidget {
  const _ModePillButton({
    required this.icon,
    required this.label,
    required this.isActive,
    this.onTap,
  });

  final IconData icon;
  final String label;
  final bool isActive;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final Color foreground =
        isActive ? FlumusicColors.accent : FlumusicColors.onSurfaceVariant;
    final Color background = isActive
        ? FlumusicColors.accent.withValues(alpha: 0.16)
        : FlumusicColors.surfaceContainerLow;
    final Color borderColor = isActive
        ? FlumusicColors.accent.withValues(alpha: 0.45)
        : FlumusicColors.glassBorder;

    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(FlumusicRadius.full),
      child: Container(
        padding: const EdgeInsets.symmetric(
          horizontal: FlumusicSpacing.sm + 4.0,
          vertical: FlumusicSpacing.xs + 2.0,
        ),
        decoration: BoxDecoration(
          color: background,
          borderRadius: BorderRadius.circular(FlumusicRadius.full),
          border: Border.all(color: borderColor, width: 1.0),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(icon, size: 16.0, color: foreground),
            const SizedBox(width: FlumusicSpacing.xs),
            Text(
              label,
              style: FlumusicTypography.labelSm.copyWith(
                color: foreground,
                fontWeight: isActive ? FontWeight.w600 : FontWeight.w500,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _QueueTrackTile extends StatelessWidget {
  const _QueueTrackTile({
    super.key,
    required this.index,
    required this.track,
    this.onTap,
  });

  final int index;
  final Track track;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(FlumusicRadius.base),
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: FlumusicSpacing.sm,
          vertical: FlumusicSpacing.sm,
        ),
        child: Row(
          children: <Widget>[
            _QueueArtwork(
              artworkUrl: track.artworkUrl,
              size: 44.0,
            ),
            const SizedBox(width: FlumusicSpacing.sm + 4.0),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    track.title,
                    style: FlumusicTypography.bodyMd.copyWith(
                      fontWeight: FontWeight.w500,
                    ),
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
            const SizedBox(width: FlumusicSpacing.sm),
            Text(
              _formatDuration(track.durationMs),
              style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
            ),
            const SizedBox(width: FlumusicSpacing.xs),
            ReorderableDragStartListener(
              index: index,
              child: const Padding(
                padding: EdgeInsets.all(FlumusicSpacing.xs),
                child: Icon(
                  CupertinoIcons.line_horizontal_3,
                  size: 20.0,
                  color: FlumusicColors.muted,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _QueueArtwork extends StatelessWidget {
  const _QueueArtwork({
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
        size: 20.0,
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

String _formatDuration(BigInt durationMs) {
  final int totalSeconds = (durationMs.toInt() ~/ 1000).clamp(0, 864000);
  final int minutes = totalSeconds ~/ 60;
  final int seconds = totalSeconds % 60;
  final String paddedSeconds = seconds.toString().padLeft(2, '0');
  return '$minutes:$paddedSeconds';
}
