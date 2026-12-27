import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';
import '../widgets/track_actions_sheet.dart';
import 'synced_lyrics_screen.dart';
import 'up_next_queue_sheet.dart';

/// Full-screen Now Playing modal (`SCR-04`).
///
/// Pure presentation layer driven by canonical Rust FFI domain types.
/// Keeps at most 1 [GlassSurface] active simultaneously to stay well within
/// the ADR-001 GPU blur budget.
class NowPlayingScreen extends StatefulWidget {
  const NowPlayingScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.playbackState,
    this.positionMsListenable,
    this.queue,
    this.lyrics = const <LyricsLine>[],
    this.lyricsSource = LyricsSource.lrclib,
    this.lyricsKind,
    this.lyricsOffsetMs = 0,
    this.lyricsFontFamily,
    this.lyricsFontScale = 1.0,
    this.lyricsState = FlumusicViewState.active,
    this.queueState = FlumusicViewState.active,
    this.isFavorite = false,
    this.autoplayEnabled = false,
    this.isLoadingAutoplay = false,
    this.mediaMode = PlaybackMediaMode.song,
    this.isSwitchingMediaMode = false,
    this.videoThumbnailUrl,
    this.mediaModeNotice,
    this.onSwitchMediaMode,
    this.qualityBadgeOverride,
    this.ambientColor,
    this.ambientPalette,
    this.isPowerSaveMode = false,
    this.errorTitle = 'Playback error',
    this.errorMessage = 'Unable to play this track right now.',
    this.errorCode,
    this.onRetry,
    this.onNextTrack,
    this.onPreviousTrack,
    this.onPlayPause,
    this.onToggleShuffle,
    this.onCycleRepeat,
    this.onToggleAutoplay,
    this.onToggleFavorite,
    this.onSeek,
    this.onOpenLyrics,
    this.onOpenLyricsAppearance,
    this.onOpenQueue,
    this.onExplore,
    this.onClose,
    this.onPlayNext,
    this.onAddToQueue,
    this.onAddToPlaylist,
    this.onGoToArtist,
    this.onShare,
  });

  final FlumusicViewState state;
  final PlaybackState? playbackState;
  final ValueListenable<int>? positionMsListenable;
  final AudioQueue? queue;
  final List<LyricsLine> lyrics;
  final LyricsSource lyricsSource;
  final LyricsKind? lyricsKind;
  final int lyricsOffsetMs;
  final String? lyricsFontFamily;
  final double lyricsFontScale;
  final FlumusicViewState lyricsState;
  final FlumusicViewState queueState;
  final bool isFavorite;
  final bool autoplayEnabled;
  final bool isLoadingAutoplay;
  final PlaybackMediaMode mediaMode;
  final bool isSwitchingMediaMode;
  final String? videoThumbnailUrl;
  final String? mediaModeNotice;
  final ValueChanged<PlaybackMediaMode>? onSwitchMediaMode;
  final String? qualityBadgeOverride;
  final Color? ambientColor;
  final AlbumPalette? ambientPalette;
  final bool isPowerSaveMode;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final VoidCallback? onRetry;
  final VoidCallback? onNextTrack;
  final VoidCallback? onPreviousTrack;
  final VoidCallback? onPlayPause;
  final VoidCallback? onToggleShuffle;
  final VoidCallback? onCycleRepeat;
  final ValueChanged<bool>? onToggleAutoplay;
  final VoidCallback? onToggleFavorite;
  final ValueChanged<BigInt>? onSeek;
  final VoidCallback? onOpenLyrics;
  final VoidCallback? onOpenLyricsAppearance;
  final VoidCallback? onOpenQueue;
  final VoidCallback? onExplore;
  final VoidCallback? onClose;
  final VoidCallback? onPlayNext;
  final VoidCallback? onAddToQueue;
  final VoidCallback? onAddToPlaylist;
  final VoidCallback? onGoToArtist;
  final VoidCallback? onShare;

  @override
  State<NowPlayingScreen> createState() => _NowPlayingScreenState();
}

class _NowPlayingScreenState extends State<NowPlayingScreen> {
  double? _dragPositionMs;

  @override
  void didUpdateWidget(covariant NowPlayingScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.playbackState?.currentTrack?.id !=
        widget.playbackState?.currentTrack?.id) {
      _dragPositionMs = null;
    }
  }

  void _handleClose(BuildContext context) {
    if (widget.onClose != null) {
      widget.onClose!();
    } else {
      Navigator.of(context).maybePop();
    }
  }

  void _handleOpenLyrics(BuildContext context) {
    if (widget.onOpenLyrics != null) {
      widget.onOpenLyrics!();
      return;
    }
    final PlaybackState? playback = widget.playbackState;
    Navigator.of(context).push<void>(
      PageRouteBuilder<void>(
        transitionDuration: FlumusicMotion.surfaceEnter,
        reverseTransitionDuration: FlumusicMotion.surfaceExit,
        pageBuilder: (
          BuildContext routeContext,
          Animation<double> animation,
          Animation<double> secondaryAnimation,
        ) {
          return SyncedLyricsScreen(
            state: widget.lyricsState,
            track: playback?.currentTrack,
            lines: widget.lyrics,
            source: widget.lyricsSource,
            lyricsKind: widget.lyricsKind,
            positionMs: playback?.positionMs,
            positionMsListenable: widget.positionMsListenable,
            playbackStatus: playback?.status ?? PlaybackStatus.paused,
            outputLatencyMs: playback?.outputLatencyMs ?? 0,
            lyricsOffsetMs: widget.lyricsOffsetMs,
            lyricsFontFamily: widget.lyricsFontFamily,
            lyricsFontScale: widget.lyricsFontScale,
            ambientColor: widget.ambientColor,
            ambientPalette: widget.ambientPalette,
            isPowerSaveMode: widget.isPowerSaveMode,
            onRetry: widget.onRetry,
            onClose: () => Navigator.of(routeContext).maybePop(),
            onLineTap: widget.onSeek != null
                ? (LyricsLine line) => widget.onSeek!(line.startMs)
                : null,
            onOpenAppearance: widget.onOpenLyricsAppearance,
          );
        },
        transitionsBuilder: (
          BuildContext routeContext,
          Animation<double> animation,
          Animation<double> secondaryAnimation,
          Widget child,
        ) {
          final CurvedAnimation curved = CurvedAnimation(
            parent: animation,
            curve: FlumusicMotion.surfaceEnterCurve,
            reverseCurve: FlumusicMotion.surfaceExitCurve,
          );
          return FadeTransition(opacity: curved, child: child);
        },
      ),
    );
  }

  void _handleOpenQueue(BuildContext context) {
    if (widget.onOpenQueue != null) {
      widget.onOpenQueue!();
      return;
    }
    final bool isPlaying =
        widget.playbackState?.status == PlaybackStatus.playing;
    showUpNextQueueSheet(
      context,
      state: widget.queueState,
      queue: widget.queue,
      isPlaying: isPlaying,
      isPowerSaveMode: widget.isPowerSaveMode,
      autoplayEnabled: widget.autoplayEnabled,
      isLoadingAutoplay: widget.isLoadingAutoplay,
      onRetry: widget.onRetry,
      onExplore: widget.onExplore,
      onToggleShuffle: widget.onToggleShuffle,
      onCycleRepeat: widget.onCycleRepeat,
      onToggleAutoplay: widget.onToggleAutoplay,
    );
  }

  String? _resolveQualityBadge(PlaybackState playback) {
    final String? override = widget.qualityBadgeOverride;
    if (override != null && override.trim().isNotEmpty) {
      return override;
    }
    final AudioCodec? codec = playback.activeCodec;
    final AudioQuality? quality = playback.activeQuality;
    if (codec == null && quality == null) {
      return null;
    }
    final List<String> parts = <String>[
      if (codec != null) _formatCodec(codec),
      if (quality != null) _formatQuality(quality),
    ];
    return parts.join(' · ');
  }

  static String _formatCodec(AudioCodec codec) {
    switch (codec) {
      case AudioCodec.opus:
        return 'Opus';
      case AudioCodec.aac:
        return 'AAC';
      case AudioCodec.flac:
        return 'FLAC';
      case AudioCodec.mp3:
        return 'MP3';
      case AudioCodec.pcm:
        return 'PCM';
    }
  }

  static String _formatQuality(AudioQuality quality) {
    switch (quality) {
      case AudioQuality.standard:
        return 'Standard';
      case AudioQuality.high:
        return 'High';
      case AudioQuality.lossless:
        return 'Lossless';
    }
  }

  static String _formatDuration(int ms) {
    final int totalSeconds = (ms < 0 ? 0 : ms) ~/ 1000;
    final int minutes = totalSeconds ~/ 60;
    final int seconds = totalSeconds % 60;
    final String paddedSeconds = seconds.toString().padLeft(2, '0');
    return '$minutes:$paddedSeconds';
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: FlumusicColors.obsidian,
      body: AmbientBackground(
        accentColor: widget.ambientColor,
        palette: widget.ambientPalette,
        isPowerSaveMode: widget.isPowerSaveMode,
        child: SafeArea(
          child: Column(
            children: <Widget>[
              _TopBar(onClose: () => _handleClose(context)),
              Expanded(child: _buildBody(context)),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildBody(BuildContext context) {
    switch (widget.state) {
      case FlumusicViewState.loading:
        return const _LoadingView();
      case FlumusicViewState.empty:
        return _buildEmptyState();
      case FlumusicViewState.error:
        return Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.pageMargin,
              vertical: FlumusicSpacing.md,
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 420.0),
              child: FlumusicErrorCard(
                title: widget.errorTitle,
                message: widget.errorMessage,
                errorCode: widget.errorCode,
                onRetry: widget.onRetry ?? () {},
                onNextTrack: widget.onNextTrack,
                isPowerSaveMode: widget.isPowerSaveMode,
              ),
            ),
          ),
        );
      case FlumusicViewState.active:
        final PlaybackState? playback = widget.playbackState;
        final Track? track = playback?.currentTrack;
        if (playback == null || track == null) {
          return _buildEmptyState();
        }
        return _buildActiveView(context, playback, track);
    }
  }

  Widget _buildEmptyState() {
    return FlumusicEmptyState(
      icon: Icons.music_note_rounded,
      title: 'Nothing playing',
      subtitle: 'Select a track from Search or Library to start listening.',
      actionLabel: widget.onExplore != null ? 'Explore' : null,
      onAction: widget.onExplore,
    );
  }

  Widget _buildActiveView(
    BuildContext context,
    PlaybackState playback,
    Track track,
  ) {
    final bool isPlaying = playback.status == PlaybackStatus.playing;
    final bool isBuffering = playback.status == PlaybackStatus.buffering ||
        playback.status == PlaybackStatus.loading;
    final double rawDurationMs = playback.durationMs > BigInt.zero
        ? playback.durationMs.toDouble()
        : track.durationMs.toDouble();
    final double maxDurationMs = rawDurationMs > 0.0 ? rawDurationMs : 1.0;
    final String? qualityBadge = _resolveQualityBadge(playback);

    Widget buildScrubber(int livePositionMs) {
      final double displayedPositionMs =
          (_dragPositionMs ?? livePositionMs.toDouble())
              .clamp(0.0, maxDurationMs);
      final int remainingMs =
          (rawDurationMs - displayedPositionMs).round().clamp(0, 1 << 30);
      return _ProgressScrubber(
        isBuffering: isBuffering,
        positionMs: displayedPositionMs,
        maxDurationMs: maxDurationMs,
        elapsedLabel: _formatDuration(displayedPositionMs.round()),
        remainingLabel: '-${_formatDuration(remainingMs)}',
        onChanged: (double value) {
          setState(() {
            _dragPositionMs = value;
          });
        },
        onChangeEnd: (double value) {
          setState(() {
            _dragPositionMs = null;
          });
          widget.onSeek?.call(BigInt.from(value.round()));
        },
      );
    }

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final bool isCompactHeight = constraints.maxHeight < 620.0;
        final double artworkSize = isCompactHeight
            ? (constraints.maxHeight - 290.0).clamp(140.0, 260.0)
            : (constraints.maxWidth - FlumusicSpacing.pageMargin * 2)
                .clamp(180.0, 320.0);
        final double sectionGap =
            isCompactHeight ? FlumusicSpacing.md : FlumusicSpacing.lg;

        return SingleChildScrollView(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.pageMargin,
            vertical: FlumusicSpacing.sm,
          ),
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minHeight: (constraints.maxHeight - FlumusicSpacing.md)
                  .clamp(0.0, double.infinity),
            ),
            child: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 440.0),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    if (widget.onSwitchMediaMode != null) ...<Widget>[
                      Center(
                        child: _MediaModeToggle(
                          mediaMode: widget.mediaMode,
                          isSwitching: widget.isSwitchingMediaMode,
                          onSwitch: widget.onSwitchMediaMode!,
                        ),
                      ),
                      if (widget.mediaModeNotice != null &&
                          widget.mediaModeNotice!.trim().isNotEmpty) ...<Widget>[
                        const SizedBox(height: FlumusicSpacing.xs),
                        Center(
                          child: _MediaModeNotice(
                            message: widget.mediaModeNotice!,
                          ),
                        ),
                      ],
                      SizedBox(
                        height: isCompactHeight
                            ? FlumusicSpacing.sm
                            : FlumusicSpacing.md,
                      ),
                    ],
                    Center(
                      child: RepaintBoundary(
                        child: _ArtworkFrame(
                          artworkUrl: widget.mediaMode == PlaybackMediaMode.video
                              ? (widget.videoThumbnailUrl ?? track.artworkUrl)
                              : track.artworkUrl,
                          size: artworkSize,
                          isVideoMode:
                              widget.mediaMode == PlaybackMediaMode.video,
                        ),
                      ),
                    ),
                    SizedBox(height: sectionGap),
                    _MetadataRow(
                      track: track,
                      isFavorite: widget.isFavorite,
                      onToggleFavorite: widget.onToggleFavorite,
                      onArtistTap: widget.onGoToArtist,
                      onOpenActions: () {
                        showTrackActionsSheet(
                          context,
                          track: track,
                          isPowerSaveMode: widget.isPowerSaveMode,
                          onPlayNext: widget.onPlayNext,
                          onAddToQueue: widget.onAddToQueue,
                          onAddToPlaylist: widget.onAddToPlaylist,
                          onGoToArtist: widget.onGoToArtist,
                          onShare: widget.onShare,
                        );
                      },
                    ),
                    SizedBox(
                      height: isCompactHeight
                          ? FlumusicSpacing.sm
                          : FlumusicSpacing.md,
                    ),
                    RepaintBoundary(
                      child: widget.positionMsListenable != null
                          ? ValueListenableBuilder<int>(
                              valueListenable: widget.positionMsListenable!,
                              builder: (
                                BuildContext context,
                                int livePositionMs,
                                _,
                              ) =>
                                  buildScrubber(livePositionMs),
                            )
                          : buildScrubber(playback.positionMs.toInt()),
                    ),
                    if (qualityBadge != null) ...<Widget>[
                      SizedBox(
                        height: isCompactHeight
                            ? FlumusicSpacing.sm
                            : FlumusicSpacing.sm + 4.0,
                      ),
                      Center(
                        child: _QualityBadge(label: qualityBadge),
                      ),
                    ],
                    SizedBox(height: sectionGap),
                    Center(
                      child: _TransportBar(
                        isPlaying: isPlaying,
                        shuffleEnabled: playback.shuffleEnabled,
                        repeatMode: playback.repeatMode,
                        isPowerSaveMode: widget.isPowerSaveMode,
                        onToggleShuffle: widget.onToggleShuffle,
                        onPreviousTrack: widget.onPreviousTrack,
                        onPlayPause: widget.onPlayPause,
                        onNextTrack: widget.onNextTrack,
                        onCycleRepeat: widget.onCycleRepeat,
                      ),
                    ),
                    SizedBox(
                      height: isCompactHeight
                          ? FlumusicSpacing.sm
                          : FlumusicSpacing.md,
                    ),
                    _UtilityRow(
                      onOpenLyrics: () => _handleOpenLyrics(context),
                      onOpenQueue: () => _handleOpenQueue(context),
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
}

class _TopBar extends StatelessWidget {
  const _TopBar({required this.onClose});

  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.sm,
        vertical: FlumusicSpacing.xs,
      ),
      child: SizedBox(
        height: 44.0,
        child: Stack(
          alignment: Alignment.center,
          children: <Widget>[
            Container(
              width: 36.0,
              height: 4.0,
              decoration: BoxDecoration(
                color: FlumusicColors.onSurface.withValues(alpha: 0.24),
                borderRadius: BorderRadius.circular(FlumusicRadius.full),
              ),
            ),
            Align(
              alignment: Alignment.centerLeft,
              child: IconButton(
                onPressed: onClose,
                tooltip: 'Minimize player',
                icon: const Icon(
                  Icons.keyboard_arrow_down_rounded,
                  color: FlumusicColors.onSurfaceVariant,
                  size: 28.0,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _MediaModeToggle extends StatelessWidget {
  const _MediaModeToggle({
    required this.mediaMode,
    required this.isSwitching,
    required this.onSwitch,
  });

  final PlaybackMediaMode mediaMode;
  final bool isSwitching;
  final ValueChanged<PlaybackMediaMode> onSwitch;

  @override
  Widget build(BuildContext context) {
    return Container(
      key: const ValueKey<String>('now_playing_media_mode_toggle'),
      padding: const EdgeInsets.all(3.0),
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          _MediaModeSegment(
            label: 'Canción',
            selected: mediaMode == PlaybackMediaMode.song,
            onTap: () => onSwitch(PlaybackMediaMode.song),
          ),
          _MediaModeSegment(
            label: 'Video',
            selected: mediaMode == PlaybackMediaMode.video,
            onTap: () => onSwitch(PlaybackMediaMode.video),
          ),
          if (isSwitching)
            const Padding(
              padding: EdgeInsets.only(left: 6.0, right: 6.0),
              child: SizedBox(
                width: 14.0,
                height: 14.0,
                child: CircularProgressIndicator(
                  strokeWidth: 2.0,
                  color: FlumusicColors.accent,
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _MediaModeSegment extends StatelessWidget {
  const _MediaModeSegment({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      selected: selected,
      button: true,
      label: label,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.full),
          onTap: onTap,
          child: AnimatedContainer(
            duration: FlumusicMotion.stateChange,
            curve: FlumusicMotion.stateChangeCurve,
            padding: const EdgeInsets.symmetric(
              horizontal: 14.0,
              vertical: 6.0,
            ),
            decoration: BoxDecoration(
              color: selected ? FlumusicColors.primary : Colors.transparent,
              borderRadius: BorderRadius.circular(FlumusicRadius.full),
            ),
            child: Text(
              label,
              style: FlumusicTypography.labelSm.copyWith(
                color: selected
                    ? FlumusicColors.onPrimary
                    : FlumusicColors.onSurfaceVariant,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _MediaModeNotice extends StatelessWidget {
  const _MediaModeNotice({required this.message});

  final String message;

  @override
  Widget build(BuildContext context) {
    return Container(
      key: const ValueKey<String>('now_playing_media_mode_notice'),
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.sm + 4.0,
        vertical: FlumusicSpacing.xs,
      ),
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainer.withValues(alpha: 0.9),
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: Text(
        message,
        textAlign: TextAlign.center,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: FlumusicTypography.labelSm.copyWith(
          color: FlumusicColors.onSurfaceVariant,
        ),
      ),
    );
  }
}

class _ArtworkFrame extends StatelessWidget {
  const _ArtworkFrame({
    required this.artworkUrl,
    required this.size,
    this.isVideoMode = false,
  });

  final String? artworkUrl;
  final double size;
  final bool isVideoMode;

  @override
  Widget build(BuildContext context) {
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.xl);
    final String? url = artworkUrl;
    final bool hasUrl = url != null && url.trim().isNotEmpty;
    final double aspectRatio = isVideoMode ? (16.0 / 9.0) : 1.0;

    return ConstrainedBox(
      constraints: BoxConstraints(
        maxWidth: isVideoMode ? size * 1.15 : size,
        maxHeight: size,
      ),
      child: AspectRatio(
        aspectRatio: aspectRatio,
        child: DecoratedBox(
          decoration: BoxDecoration(
            borderRadius: radius,
            boxShadow: <BoxShadow>[
              BoxShadow(
                color: Colors.black.withValues(alpha: 0.48),
                blurRadius: 32.0,
                offset: const Offset(0.0, 16.0),
              ),
            ],
          ),
          child: ClipRRect(
            borderRadius: radius,
            child: Stack(
              fit: StackFit.expand,
              children: <Widget>[
                hasUrl
                    ? Image.network(
                        url,
                        fit: BoxFit.cover,
                        errorBuilder: (
                          BuildContext context,
                          Object error,
                          StackTrace? stackTrace,
                        ) {
                          return const _ArtworkPlaceholder();
                        },
                      )
                    : const _ArtworkPlaceholder(),
                if (isVideoMode)
                  Positioned(
                    right: FlumusicSpacing.sm,
                    bottom: FlumusicSpacing.sm,
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8.0,
                        vertical: 3.0,
                      ),
                      decoration: BoxDecoration(
                        color: FlumusicColors.obsidian.withValues(alpha: 0.78),
                        borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                        border: Border.all(color: FlumusicColors.glassBorder),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          const Icon(
                            Icons.videocam_rounded,
                            size: 12.0,
                            color: FlumusicColors.onSurface,
                          ),
                          const SizedBox(width: 4.0),
                          Text(
                            'Video',
                            style: FlumusicTypography.labelSm.copyWith(
                              color: FlumusicColors.onSurface,
                              fontSize: 10.0,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _ArtworkPlaceholder extends StatelessWidget {
  const _ArtworkPlaceholder();

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainer,
        borderRadius: BorderRadius.circular(FlumusicRadius.xl),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: const Center(
        child: Icon(
          Icons.music_note_rounded,
          size: 64.0,
          color: FlumusicColors.muted,
        ),
      ),
    );
  }
}

class _MetadataRow extends StatelessWidget {
  const _MetadataRow({
    required this.track,
    required this.isFavorite,
    required this.onToggleFavorite,
    required this.onOpenActions,
    this.onArtistTap,
  });

  final Track track;
  final bool isFavorite;
  final VoidCallback? onToggleFavorite;
  final VoidCallback onOpenActions;
  final VoidCallback? onArtistTap;

  @override
  Widget build(BuildContext context) {
    final Widget artistText = Text(
      track.artist,
      style: FlumusicTypography.bodyMd.copyWith(
        color: FlumusicColors.onSurfaceVariant,
      ),
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    );

    return Row(
      crossAxisAlignment: CrossAxisAlignment.center,
      children: <Widget>[
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                track.title,
                style: FlumusicTypography.headlineLg,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              const SizedBox(height: FlumusicSpacing.xs),
              if (onArtistTap != null)
                Semantics(
                  button: true,
                  label: 'Ver artista ${track.artist}',
                  child: Material(
                    type: MaterialType.transparency,
                    child: InkWell(
                      key: const ValueKey<String>('now_playing_artist_link'),
                      onTap: onArtistTap,
                      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: 2.0),
                        child: artistText,
                      ),
                    ),
                  ),
                )
              else
                artistText,
            ],
          ),
        ),
        const SizedBox(width: FlumusicSpacing.xs),
        IconButton(
          onPressed: onToggleFavorite,
          tooltip: 'Favorite',
          icon: Icon(
            isFavorite
                ? Icons.favorite_rounded
                : Icons.favorite_border_rounded,
            color: FlumusicColors.accent,
          ),
        ),
        IconButton(
          onPressed: onOpenActions,
          tooltip: 'Track actions',
          icon: const Icon(
            Icons.more_horiz_rounded,
            color: FlumusicColors.onSurface,
          ),
        ),
      ],
    );
  }
}

class _ProgressScrubber extends StatelessWidget {
  const _ProgressScrubber({
    required this.isBuffering,
    required this.positionMs,
    required this.maxDurationMs,
    required this.elapsedLabel,
    required this.remainingLabel,
    required this.onChanged,
    required this.onChangeEnd,
  });

  final bool isBuffering;
  final double positionMs;
  final double maxDurationMs;
  final String elapsedLabel;
  final String remainingLabel;
  final ValueChanged<double> onChanged;
  final ValueChanged<double> onChangeEnd;

  @override
  Widget build(BuildContext context) {
    final TextStyle timeStyle =
        FlumusicTypography.tabular(FlumusicTypography.labelSm);

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        SizedBox(
          height: 28.0,
          child: Center(
            child: isBuffering
                ? ClipRRect(
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    child: LinearProgressIndicator(
                      value: null,
                      minHeight: 4.0,
                      color: FlumusicColors.accent,
                      backgroundColor:
                          FlumusicColors.onSurface.withValues(alpha: 0.14),
                    ),
                  )
                : SliderTheme(
                    data: SliderTheme.of(context).copyWith(
                      trackHeight: 3.5,
                      activeTrackColor: FlumusicColors.onSurface,
                      inactiveTrackColor:
                          FlumusicColors.onSurface.withValues(alpha: 0.18),
                      thumbColor: FlumusicColors.onSurface,
                      overlayColor:
                          FlumusicColors.onSurface.withValues(alpha: 0.12),
                      thumbShape: const RoundSliderThumbShape(
                        enabledThumbRadius: 6.0,
                      ),
                      overlayShape: const RoundSliderOverlayShape(
                        overlayRadius: 14.0,
                      ),
                    ),
                    child: Slider(
                      value: positionMs.clamp(0.0, maxDurationMs),
                      min: 0.0,
                      max: maxDurationMs,
                      onChanged: onChanged,
                      onChangeEnd: onChangeEnd,
                    ),
                  ),
          ),
        ),
        const SizedBox(height: FlumusicSpacing.xs),
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: <Widget>[
            Text(elapsedLabel, style: timeStyle),
            Text(remainingLabel, style: timeStyle),
          ],
        ),
      ],
    );
  }
}

class _QualityBadge extends StatelessWidget {
  const _QualityBadge({required this.label});

  final String label;

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 320.0),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: FlumusicColors.surfaceContainerLow,
          borderRadius: BorderRadius.circular(FlumusicRadius.full),
          border: Border.all(color: FlumusicColors.glassBorder),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: 12.0,
            vertical: 6.0,
          ),
          child: FittedBox(
            fit: BoxFit.scaleDown,
            child: Text(
              label,
              maxLines: 1,
              softWrap: false,
              style: FlumusicTypography.tabular(
                FlumusicTypography.labelSm,
              ).copyWith(color: FlumusicColors.onSurfaceVariant),
            ),
          ),
        ),
      ),
    );
  }
}

class _TransportBar extends StatelessWidget {
  const _TransportBar({
    required this.isPlaying,
    required this.shuffleEnabled,
    required this.repeatMode,
    required this.isPowerSaveMode,
    required this.onToggleShuffle,
    required this.onPreviousTrack,
    required this.onPlayPause,
    required this.onNextTrack,
    required this.onCycleRepeat,
  });

  final bool isPlaying;
  final bool shuffleEnabled;
  final RepeatMode repeatMode;
  final bool isPowerSaveMode;
  final VoidCallback? onToggleShuffle;
  final VoidCallback? onPreviousTrack;
  final VoidCallback? onPlayPause;
  final VoidCallback? onNextTrack;
  final VoidCallback? onCycleRepeat;

  @override
  Widget build(BuildContext context) {
    final bool repeatActive = repeatMode != RepeatMode.off;
    final IconData repeatIcon = repeatMode == RepeatMode.one
        ? Icons.repeat_one_rounded
        : Icons.repeat_rounded;

    return GlassSurface(
      borderRadius: FlumusicRadius.full,
      blurSigma: 6.0,
      isPowerSaveMode: isPowerSaveMode,
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.sm + 4.0,
        vertical: FlumusicSpacing.sm,
      ),
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            IconButton(
              onPressed: onToggleShuffle,
              tooltip: 'Shuffle',
              icon: Icon(
                Icons.shuffle_rounded,
                color: shuffleEnabled
                    ? FlumusicColors.accent
                    : FlumusicColors.onSurfaceVariant,
              ),
            ),
            const SizedBox(width: FlumusicSpacing.xs),
            IconButton(
              onPressed: onPreviousTrack,
              tooltip: 'Previous',
              iconSize: 32.0,
              icon: const Icon(
                Icons.skip_previous_rounded,
                color: FlumusicColors.onSurface,
              ),
            ),
            const SizedBox(width: FlumusicSpacing.sm),
            SizedBox(
              width: 60.0,
              height: 60.0,
              child: Material(
                color: FlumusicColors.primary,
                shape: const CircleBorder(),
                child: IconButton(
                  onPressed: onPlayPause,
                  tooltip: isPlaying ? 'Pause' : 'Play',
                  iconSize: 34.0,
                  icon: Icon(
                    isPlaying
                        ? Icons.pause_rounded
                        : Icons.play_arrow_rounded,
                    color: FlumusicColors.onPrimary,
                  ),
                ),
              ),
            ),
            const SizedBox(width: FlumusicSpacing.sm),
            IconButton(
              onPressed: onNextTrack,
              tooltip: 'Next',
              iconSize: 32.0,
              icon: const Icon(
                Icons.skip_next_rounded,
                color: FlumusicColors.onSurface,
              ),
            ),
            const SizedBox(width: FlumusicSpacing.xs),
            IconButton(
              onPressed: onCycleRepeat,
              tooltip: 'Repeat',
              icon: Icon(
                repeatIcon,
                color: repeatActive
                    ? FlumusicColors.accent
                    : FlumusicColors.onSurfaceVariant,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _UtilityRow extends StatelessWidget {
  const _UtilityRow({
    required this.onOpenLyrics,
    required this.onOpenQueue,
  });

  final VoidCallback onOpenLyrics;
  final VoidCallback onOpenQueue;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: <Widget>[
        IconButton(
          onPressed: onOpenLyrics,
          tooltip: 'Synced Lyrics',
          icon: const Icon(
            Icons.lyrics_rounded,
            color: FlumusicColors.onSurfaceVariant,
          ),
        ),
        IconButton(
          onPressed: onOpenQueue,
          tooltip: 'Up Next Queue',
          icon: const Icon(
            Icons.queue_music_rounded,
            color: FlumusicColors.onSurfaceVariant,
          ),
        ),
      ],
    );
  }
}

class _LoadingView extends StatelessWidget {
  const _LoadingView();

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final double artworkSize = constraints.maxHeight < 620.0
            ? (constraints.maxHeight - 260.0).clamp(140.0, 260.0)
            : (constraints.maxWidth - FlumusicSpacing.pageMargin * 2)
                .clamp(180.0, 320.0);

        return SingleChildScrollView(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.pageMargin,
            vertical: FlumusicSpacing.md,
          ),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 440.0),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Center(
                    child: Container(
                      width: artworkSize,
                      height: artworkSize,
                      decoration: BoxDecoration(
                        color: FlumusicColors.surfaceContainerLow,
                        borderRadius:
                            BorderRadius.circular(FlumusicRadius.xl),
                        border: Border.all(
                          color: FlumusicColors.glassBorder,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: FlumusicSpacing.lg),
                  Container(
                    height: 24.0,
                    width: 220.0,
                    decoration: BoxDecoration(
                      color: FlumusicColors.surfaceContainer,
                      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                    ),
                  ),
                  const SizedBox(height: FlumusicSpacing.sm),
                  FractionallySizedBox(
                    alignment: Alignment.centerLeft,
                    widthFactor: 0.45,
                    child: Container(
                      height: 16.0,
                      decoration: BoxDecoration(
                        color: FlumusicColors.surfaceContainerLow,
                        borderRadius:
                            BorderRadius.circular(FlumusicRadius.sm),
                      ),
                    ),
                  ),
                  const SizedBox(height: FlumusicSpacing.lg),
                  ClipRRect(
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    child: LinearProgressIndicator(
                      value: null,
                      minHeight: 4.0,
                      color: FlumusicColors.accent,
                      backgroundColor:
                          FlumusicColors.onSurface.withValues(alpha: 0.14),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}
