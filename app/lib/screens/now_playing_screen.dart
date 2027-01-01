// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter/services.dart' show HapticFeedback;

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/artwork_image.dart';
import '../widgets/dynamic_artwork_background.dart';
import '../widgets/glass_surface.dart';
import '../widgets/marquee_text.dart';
import '../widgets/player_controls.dart';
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
    this.playbackDiscontinuity = 0,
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
    this.backgroundStyle,
    this.dynamicLyricsBackground = false,
    this.backgroundImageProvider,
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
    this.downloadStatus = DownloadStatus.available,
    this.albumId,
    this.onToggleDownload,
    this.onPlayNext,
    this.onAddToQueue,
    this.onAddToPlaylist,
    this.onGoToArtist,
    this.onGoToAlbum,
    this.onShare,
    this.sleepTimerLabel,
    this.sleepTimerLabelListenable,
    this.onSetSleepTimerMinutes,
    this.onSetSleepTimerEndOfTrack,
    this.onCancelSleepTimer,
    this.onOpenEqualizer,
  });

  final FlumusicViewState state;
  final PlaybackState? playbackState;
  final ValueListenable<int>? positionMsListenable;
  final int playbackDiscontinuity;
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
  final PlayerBackgroundStyle? backgroundStyle;
  final bool dynamicLyricsBackground;
  final ImageProvider? backgroundImageProvider;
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
  final DownloadStatus downloadStatus;
  final String? albumId;
  final VoidCallback? onToggleDownload;
  final VoidCallback? onPlayNext;
  final VoidCallback? onAddToQueue;
  final VoidCallback? onAddToPlaylist;
  final VoidCallback? onGoToArtist;
  final VoidCallback? onGoToAlbum;
  final VoidCallback? onShare;
  final String? sleepTimerLabel;
  final ValueListenable<String?>? sleepTimerLabelListenable;
  final ValueChanged<int>? onSetSleepTimerMinutes;
  final VoidCallback? onSetSleepTimerEndOfTrack;
  final VoidCallback? onCancelSleepTimer;
  final VoidCallback? onOpenEqualizer;

  @override
  State<NowPlayingScreen> createState() => _NowPlayingScreenState();
}

class _NowPlayingScreenState extends State<NowPlayingScreen> {
  static const double _kVerticalCloseThreshold = 96.0;
  static const double _kVerticalCloseVelocity = 600.0;
  static const double _kArtworkSkipThreshold = 72.0;

  double? _dragPositionMs;
  double _dismissDragDy = 0.0;
  double _artworkDragDx = 0.0;

  String? get _effectiveSleepTimerLabel =>
      widget.sleepTimerLabelListenable?.value ?? widget.sleepTimerLabel;

  void _handleDismissDragEnd(DragEndDetails details, BuildContext context) {
    final double dy = _dismissDragDy;
    final double velocity = details.primaryVelocity ?? 0.0;
    _dismissDragDy = 0.0;
    if (dy >= _kVerticalCloseThreshold ||
        velocity >= _kVerticalCloseVelocity) {
      _handleClose(context);
    }
  }

  void _handleArtworkDragEnd(DragEndDetails details) {
    final double dx = _artworkDragDx;
    _artworkDragDx = 0.0;
    if (dx <= -_kArtworkSkipThreshold && widget.onNextTrack != null) {
      HapticFeedback.lightImpact();
      widget.onNextTrack!.call();
    } else if (dx >= _kArtworkSkipThreshold &&
        widget.onPreviousTrack != null) {
      HapticFeedback.lightImpact();
      widget.onPreviousTrack!.call();
    }
  }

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
            bufferedMs: playback?.bufferedMs,
            playbackDiscontinuity: widget.playbackDiscontinuity,
            outputLatencyMs: playback?.outputLatencyMs ?? 0,
            lyricsOffsetMs: widget.lyricsOffsetMs,
            lyricsFontFamily: widget.lyricsFontFamily,
            lyricsFontScale: widget.lyricsFontScale,
            ambientColor: widget.ambientColor,
            ambientPalette: widget.ambientPalette,
            isPowerSaveMode: widget.isPowerSaveMode,
            backgroundStyle: _effectiveBackgroundStyle,
            dynamicBackgroundEnabled: _effectiveBackgroundStyle.isRotating,
            backgroundImageProvider: widget.backgroundImageProvider,
            onPlayPause: widget.onPlayPause,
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

  bool get _hasSyncedLyrics {
    if (widget.lyricsState != FlumusicViewState.active ||
        widget.lyrics.isEmpty) {
      return false;
    }
    final LyricsKind? kind = widget.lyricsKind;
    if (kind == LyricsKind.plain || kind == LyricsKind.none) {
      return false;
    }
    return true;
  }

  PlayerBackgroundStyle get _effectiveBackgroundStyle =>
      widget.backgroundStyle ??
      (widget.dynamicLyricsBackground
          ? PlayerBackgroundStyle.rotating
          : PlayerBackgroundStyle.square);

  @override
  Widget build(BuildContext context) {
    final PlaybackState? playback = widget.playbackState;
    final Track? track = playback?.currentTrack;
    final bool showTopMediaToggle = widget.state == FlumusicViewState.active &&
        track != null &&
        widget.onSwitchMediaMode != null;
    final bool isRouteCurrent = ModalRoute.of(context)?.isCurrent ?? true;
    final String? bgArtworkUrl = widget.mediaMode == PlaybackMediaMode.video
        ? (widget.videoThumbnailUrl ?? track?.artworkUrl)
        : track?.artworkUrl;

    return ForceDarkContent(
      child: Scaffold(
        backgroundColor: FlumusicColors.obsidian,
        body: DynamicArtworkBackground(
          artworkUrl: bgArtworkUrl,
          imageProvider: widget.backgroundImageProvider,
          accentColor: widget.ambientColor,
          palette: widget.ambientPalette,
          enabled: _effectiveBackgroundStyle.isRotating,
          isPlaying: playback?.status == PlaybackStatus.playing,
          isActive: isRouteCurrent,
          isPowerSaveMode: widget.isPowerSaveMode,
          child: SafeArea(
            child: GestureDetector(
              key:
                  const ValueKey<String>('now_playing_dismiss_gesture_surface'),
              behavior: HitTestBehavior.translucent,
              onVerticalDragStart: (_) => _dismissDragDy = 0.0,
              onVerticalDragUpdate: (DragUpdateDetails details) {
                if (details.delta.dy > 0 || _dismissDragDy > 0) {
                  _dismissDragDy += details.delta.dy;
                }
              },
              onVerticalDragEnd: (DragEndDetails details) =>
                  _handleDismissDragEnd(details, context),
              onVerticalDragCancel: () => _dismissDragDy = 0.0,
              child: Column(
                children: <Widget>[
                  _TopBar(
                    onClose: () => _handleClose(context),
                    isPowerSaveMode: widget.isPowerSaveMode,
                    sleepTimerLabel: widget.sleepTimerLabel,
                    sleepTimerLabelListenable: widget.sleepTimerLabelListenable,
                    onTapSleepTimer: (widget.onSetSleepTimerMinutes != null ||
                            widget.onSetSleepTimerEndOfTrack != null ||
                            widget.onCancelSleepTimer != null)
                        ? () => showSleepTimerBottomSheet(
                              context,
                              sleepTimerLabel: _effectiveSleepTimerLabel,
                              isPowerSaveMode: widget.isPowerSaveMode,
                              onSetSleepTimerMinutes:
                                  widget.onSetSleepTimerMinutes,
                              onSetSleepTimerEndOfTrack:
                                  widget.onSetSleepTimerEndOfTrack,
                              onCancelSleepTimer: widget.onCancelSleepTimer,
                            )
                        : null,
                    mediaModeToggle: showTopMediaToggle
                        ? _MediaModeToggle(
                            mediaMode: widget.mediaMode,
                            isSwitching: widget.isSwitchingMediaMode,
                            isPowerSaveMode: widget.isPowerSaveMode,
                            onSwitch: widget.onSwitchMediaMode!,
                          )
                        : null,
                  ),
                  Expanded(child: _buildBody(context)),
                ],
              ),
            ),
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
      icon: CupertinoIcons.music_note,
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
    final bool showInlineLyrics = _hasSyncedLyrics;
    final Color tonalAccent = widget.ambientPalette != null
        ? Color.lerp(widget.ambientPalette!.primary, Colors.white, 0.42)!
        : FlumusicColors.onSurface;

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
        accentColor: tonalAccent,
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
        final double reservedVertical = showInlineLyrics ? 326.0 : 300.0;
        final double availableWidth =
            constraints.maxWidth - FlumusicSpacing.pageMargin * 2;
        final double artworkSize = isCompactHeight
            ? (constraints.maxHeight - reservedVertical).clamp(132.0, 236.0)
            : availableWidth
                .clamp(180.0, 336.0)
                .clamp(180.0, (constraints.maxHeight - reservedVertical).clamp(180.0, 336.0));
        final double sectionGap =
            isCompactHeight ? FlumusicSpacing.sm + 4.0 : FlumusicSpacing.lg - 4.0;
        final double tightGap =
            isCompactHeight ? FlumusicSpacing.xs + 2.0 : FlumusicSpacing.sm + 2.0;

        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(
            FlumusicSpacing.pageMargin,
            isCompactHeight ? FlumusicSpacing.xs : FlumusicSpacing.sm + 2.0,
            FlumusicSpacing.pageMargin,
            isCompactHeight ? FlumusicSpacing.sm : FlumusicSpacing.md,
          ),
          child: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 440.0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  if (widget.onSwitchMediaMode != null &&
                      widget.mediaModeNotice != null &&
                      widget.mediaModeNotice!.trim().isNotEmpty) ...<Widget>[
                    Center(
                      child: _MediaModeNotice(
                        message: widget.mediaModeNotice!,
                      ),
                    ),
                    SizedBox(height: tightGap),
                  ],
                  Center(
                    child: RepaintBoundary(
                      child: GestureDetector(
                        key: const ValueKey<String>(
                          'now_playing_artwork_swipe_surface',
                        ),
                        behavior: HitTestBehavior.opaque,
                        onHorizontalDragStart: (widget.onNextTrack != null ||
                                widget.onPreviousTrack != null)
                            ? (_) => _artworkDragDx = 0.0
                            : null,
                        onHorizontalDragUpdate: (widget.onNextTrack != null ||
                                widget.onPreviousTrack != null)
                            ? (DragUpdateDetails details) =>
                                _artworkDragDx += details.delta.dx
                            : null,
                        onHorizontalDragEnd: (widget.onNextTrack != null ||
                                widget.onPreviousTrack != null)
                            ? _handleArtworkDragEnd
                            : null,
                        onHorizontalDragCancel: () => _artworkDragDx = 0.0,
                        child: _ArtworkFrame(
                          artworkUrl:
                              widget.mediaMode == PlaybackMediaMode.video
                                  ? (widget.videoThumbnailUrl ??
                                      track.artworkUrl)
                                  : track.artworkUrl,
                          size: artworkSize,
                          isVideoMode:
                              widget.mediaMode == PlaybackMediaMode.video,
                        ),
                      ),
                    ),
                  ),
                  SizedBox(height: sectionGap),
                  _MetadataRow(
                    track: track,
                    isFavorite: widget.isFavorite,
                    isPowerSaveMode: widget.isPowerSaveMode,
                    onToggleFavorite: widget.onToggleFavorite,
                    onArtistTap: widget.onGoToArtist,
                    onOpenActions: () {
                      showTrackActionsSheet(
                        context,
                        track: track,
                        isPowerSaveMode: widget.isPowerSaveMode,
                        downloadStatus: widget.downloadStatus,
                        albumId: widget.albumId,
                        sleepTimerLabel: _effectiveSleepTimerLabel,
                        onSetSleepTimerMinutes: widget.onSetSleepTimerMinutes,
                        onSetSleepTimerEndOfTrack:
                            widget.onSetSleepTimerEndOfTrack,
                        onCancelSleepTimer: widget.onCancelSleepTimer,
                        onOpenEqualizer: widget.onOpenEqualizer,
                        onToggleDownload: widget.onToggleDownload,
                        onPlayNext: widget.onPlayNext,
                        onAddToQueue: widget.onAddToQueue,
                        onAddToPlaylist: widget.onAddToPlaylist,
                        onGoToArtist: widget.onGoToArtist,
                        onGoToAlbum: widget.onGoToAlbum,
                        onShare: widget.onShare,
                      );
                    },
                  ),
                  if (showInlineLyrics) ...<Widget>[
                    SizedBox(height: tightGap),
                    RepaintBoundary(
                      child: _InlineSyncedLyricBar(
                        lines: widget.lyrics,
                        positionMs: playback.positionMs.toInt(),
                        positionMsListenable: widget.positionMsListenable,
                        outputLatencyMs: playback.outputLatencyMs,
                        lyricsOffsetMs: widget.lyricsOffsetMs,
                        isPowerSaveMode: widget.isPowerSaveMode,
                        onTap: () => _handleOpenLyrics(context),
                      ),
                    ),
                  ],
                  SizedBox(height: tightGap),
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
                  SizedBox(height: isCompactHeight ? tightGap + 2.0 : sectionGap),
                  Center(
                    child: _TransportBar(
                      isPlaying: isPlaying,
                      shuffleEnabled: playback.shuffleEnabled,
                      repeatMode: playback.repeatMode,
                      isCompact: isCompactHeight,
                      isPowerSaveMode: widget.isPowerSaveMode,
                      accentColor: tonalAccent,
                      onToggleShuffle: widget.onToggleShuffle,
                      onPreviousTrack: widget.onPreviousTrack,
                      onPlayPause: widget.onPlayPause,
                      onNextTrack: widget.onNextTrack,
                      onCycleRepeat: widget.onCycleRepeat,
                    ),
                  ),
                  SizedBox(height: isCompactHeight ? tightGap : tightGap + 6.0),
                  _UtilityRow(
                    qualityBadge: qualityBadge,
                    hasLyrics: showInlineLyrics,
                    isPowerSaveMode: widget.isPowerSaveMode,
                    onOpenLyrics: () => _handleOpenLyrics(context),
                    onOpenQueue: () => _handleOpenQueue(context),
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

class _TopBar extends StatelessWidget {
  const _TopBar({
    required this.onClose,
    required this.isPowerSaveMode,
    this.sleepTimerLabel,
    this.sleepTimerLabelListenable,
    this.onTapSleepTimer,
    this.mediaModeToggle,
  });

  final VoidCallback onClose;
  final bool isPowerSaveMode;
  final String? sleepTimerLabel;
  final ValueListenable<String?>? sleepTimerLabelListenable;
  final VoidCallback? onTapSleepTimer;
  final Widget? mediaModeToggle;

  Widget _buildSleepTimerPill(String? label) {
    final bool hasLabel = label != null && label.trim().isNotEmpty;
    if (!hasLabel && onTapSleepTimer == null) {
      return const SizedBox.shrink();
    }
    if (!hasLabel) {
      return IconButton(
        key: const ValueKey<String>('now_playing_sleep_timer_button'),
        tooltip: 'Temporizador de apagado',
        padding: EdgeInsets.zero,
        onPressed: onTapSleepTimer,
        icon: Icon(
          CupertinoIcons.moon_zzz,
          size: 20.0,
          color: FlumusicColors.onSurface.withValues(alpha: 0.78),
        ),
      );
    }
    return GestureDetector(
      onTap: onTapSleepTimer,
      child: Container(
        key: const ValueKey<String>('now_playing_sleep_timer_pill'),
        padding: const EdgeInsets.symmetric(
          horizontal: 10.0,
          vertical: 5.0,
        ),
        decoration: BoxDecoration(
          color: FlumusicColors.surfaceContainer.withValues(alpha: 0.72),
          borderRadius: BorderRadius.circular(FlumusicRadius.full),
          border: Border.all(color: FlumusicColors.glassBorder),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            const Icon(
              CupertinoIcons.moon_zzz_fill,
              size: 13.0,
              color: FlumusicColors.accent,
            ),
            const SizedBox(width: 4.0),
            Text(
              label,
              style: FlumusicTypography.labelSm.copyWith(
                color: FlumusicColors.onSurface,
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

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.pageMargin - 4.0,
        vertical: FlumusicSpacing.xs,
      ),
      child: SizedBox(
        height: 44.0,
        child: Stack(
          alignment: Alignment.center,
          children: <Widget>[
            if (mediaModeToggle != null)
              mediaModeToggle!
            else
              Container(
                width: 36.0,
                height: 4.0,
                decoration: BoxDecoration(
                  color: FlumusicColors.onSurface.withValues(alpha: 0.22),
                  borderRadius: BorderRadius.circular(FlumusicRadius.full),
                ),
              ),
            Align(
              alignment: Alignment.centerLeft,
              child: LivelyPressButton(
                isPowerSaveMode: isPowerSaveMode,
                child: SizedBox(
                  key: const ValueKey<String>('now_playing_close_button'),
                  width: 44.0,
                  height: 44.0,
                  child: IconButton(
                    onPressed: onClose,
                    tooltip: 'Minimize player',
                    padding: EdgeInsets.zero,
                    icon: Icon(
                      CupertinoIcons.chevron_down,
                      color: FlumusicColors.onSurface.withValues(alpha: 0.86),
                      size: 24.0,
                    ),
                  ),
                ),
              ),
            ),
            Align(
              alignment: Alignment.centerRight,
              child: sleepTimerLabelListenable != null
                  ? ValueListenableBuilder<String?>(
                      valueListenable: sleepTimerLabelListenable!,
                      builder: (BuildContext context, String? liveLabel, _) =>
                          _buildSleepTimerPill(liveLabel),
                    )
                  : _buildSleepTimerPill(sleepTimerLabel),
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
    required this.isPowerSaveMode,
    required this.onSwitch,
  });

  final PlaybackMediaMode mediaMode;
  final bool isSwitching;
  final bool isPowerSaveMode;
  final ValueChanged<PlaybackMediaMode> onSwitch;

  @override
  Widget build(BuildContext context) {
    return GlassSurface(
      key: const ValueKey<String>('now_playing_media_mode_toggle'),
      borderRadius: FlumusicRadius.full,
      useBlur: false,
      variant: GlassSurfaceVariant.clear,
      useLiquidBackdrop: true,
      showOuterShadow: true,
      isPowerSaveMode: isPowerSaveMode,
      backgroundColor: FlumusicColors.obsidian,
      padding: const EdgeInsets.all(2.5),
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
              padding: EdgeInsets.only(left: 5.0, right: 6.0),
              child: SizedBox(
                width: 12.0,
                height: 12.0,
                child: CircularProgressIndicator(
                  strokeWidth: 1.8,
                  color: FlumusicColors.onSurface,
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
              horizontal: 13.0,
              vertical: 5.0,
            ),
            decoration: BoxDecoration(
              color: selected
                  ? FlumusicColors.onSurface.withValues(alpha: 0.18)
                  : Colors.transparent,
              borderRadius: BorderRadius.circular(FlumusicRadius.full),
            ),
            child: Text(
              label,
              style: FlumusicTypography.labelSm.copyWith(
                fontSize: 11.5,
                fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
                color: selected
                    ? FlumusicColors.onSurface
                    : FlumusicColors.onSurface.withValues(alpha: 0.62),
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
        color: FlumusicColors.surfaceContainer.withValues(alpha: 0.85),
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
    final double targetWidth = isVideoMode ? size * 1.15 : size;

    return ConstrainedBox(
      constraints: BoxConstraints(
        maxWidth: targetWidth,
        maxHeight: size,
      ),
      child: AspectRatio(
        aspectRatio: aspectRatio,
        child: DecoratedBox(
          decoration: BoxDecoration(
            borderRadius: radius,
            boxShadow: <BoxShadow>[
              BoxShadow(
                color: Colors.black.withValues(alpha: 0.44),
                blurRadius: 28.0,
                spreadRadius: -2.0,
                offset: const Offset(0.0, 14.0),
              ),
            ],
          ),
          child: ClipRRect(
            borderRadius: radius,
            child: Stack(
              fit: StackFit.expand,
              children: <Widget>[
                hasUrl
                    ? FlumusicNetworkImage(
                        url: url,
                        logicalCacheWidth: targetWidth,
                        logicalCacheHeight: size,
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
                IgnorePointer(
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      borderRadius: radius,
                      border: Border.all(
                        color: Colors.white.withValues(alpha: 0.08),
                        width: 1.0,
                      ),
                    ),
                  ),
                ),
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
                            CupertinoIcons.videocam_fill,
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

class _InlineSyncedLyricBar extends StatefulWidget {
  const _InlineSyncedLyricBar({
    required this.lines,
    required this.positionMs,
    required this.positionMsListenable,
    required this.outputLatencyMs,
    required this.lyricsOffsetMs,
    required this.isPowerSaveMode,
    required this.onTap,
  });

  final List<LyricsLine> lines;
  final int positionMs;
  final ValueListenable<int>? positionMsListenable;
  final int outputLatencyMs;
  final int lyricsOffsetMs;
  final bool isPowerSaveMode;
  final VoidCallback onTap;

  @override
  State<_InlineSyncedLyricBar> createState() => _InlineSyncedLyricBarState();
}

class _InlineSyncedLyricBarState extends State<_InlineSyncedLyricBar> {
  int _activeIndex = -2;
  String _cachedText = '• • •';
  bool _cachedIsIntro = true;

  int _readRawPosMs() => widget.positionMsListenable?.value ?? widget.positionMs;

  int _computeIndex(int rawPosMs) {
    final int effective =
        rawPosMs - widget.outputLatencyMs + widget.lyricsOffsetMs;
    final int clamped = effective > 0 ? effective : 0;
    return computeActiveLyricIndex(widget.lines, clamped);
  }

  void _syncActiveLine({required bool forceTextRefresh}) {
    final int nextIndex = _computeIndex(_readRawPosMs());
    if (!forceTextRefresh && nextIndex == _activeIndex) {
      return;
    }
    _activeIndex = nextIndex;
    if (nextIndex < 0) {
      final String first = widget.lines.isNotEmpty
          ? stripEnhancedLrcTags(widget.lines.first.text)
          : '';
      _cachedText = first.isNotEmpty ? first : '• • •';
      _cachedIsIntro = true;
    } else {
      final String active = stripEnhancedLrcTags(widget.lines[nextIndex].text);
      _cachedText = active.isNotEmpty ? active : '• • •';
      _cachedIsIntro = false;
    }
  }

  void _onPositionChanged() {
    final int nextIndex = _computeIndex(_readRawPosMs());
    if (nextIndex == _activeIndex) {
      return;
    }
    setState(() {
      _syncActiveLine(forceTextRefresh: true);
    });
  }

  @override
  void initState() {
    super.initState();
    _syncActiveLine(forceTextRefresh: true);
    widget.positionMsListenable?.addListener(_onPositionChanged);
  }

  @override
  void didUpdateWidget(covariant _InlineSyncedLyricBar oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.positionMsListenable != widget.positionMsListenable) {
      oldWidget.positionMsListenable?.removeListener(_onPositionChanged);
      widget.positionMsListenable?.addListener(_onPositionChanged);
    }
    final bool linesChanged = !identical(oldWidget.lines, widget.lines) ||
        oldWidget.lines.length != widget.lines.length;
    _syncActiveLine(forceTextRefresh: linesChanged);
  }

  @override
  void dispose() {
    widget.positionMsListenable?.removeListener(_onPositionChanged);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final bool disableAnimations = widget.isPowerSaveMode ||
        (MediaQuery.maybeDisableAnimationsOf(context) ?? false);

    final Widget lyricText = Text(
      _cachedText,
      key: ValueKey<String>('$_cachedIsIntro:$_cachedText'),
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: FlumusicTypography.bodyMd.copyWith(
        fontSize: 14.0,
        height: 1.35,
        fontWeight: _cachedIsIntro ? FontWeight.w400 : FontWeight.w500,
        color: _cachedIsIntro
            ? FlumusicColors.onSurface.withValues(alpha: 0.54)
            : FlumusicColors.onSurface.withValues(alpha: 0.90),
      ),
    );

    return Semantics(
      button: true,
      label: 'Abrir letras sincronizadas: $_cachedText',
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          key: const ValueKey<String>('now_playing_inline_lyric'),
          onTap: widget.onTap,
          borderRadius: BorderRadius.circular(FlumusicRadius.sm),
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 6.0),
            child: disableAnimations
                ? lyricText
                : AnimatedSwitcher(
                    duration: const Duration(milliseconds: 180),
                    switchInCurve: Curves.easeOut,
                    switchOutCurve: Curves.easeIn,
                    layoutBuilder: (
                      Widget? currentChild,
                      List<Widget> previousChildren,
                    ) {
                      return Stack(
                        alignment: Alignment.centerLeft,
                        children: <Widget>[
                          ...previousChildren,
                          if (currentChild != null) currentChild,
                        ],
                      );
                    },
                    child: lyricText,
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
          CupertinoIcons.music_note,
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
    required this.isPowerSaveMode,
    required this.onToggleFavorite,
    required this.onOpenActions,
    this.onArtistTap,
  });

  final Track track;
  final bool isFavorite;
  final bool isPowerSaveMode;
  final VoidCallback? onToggleFavorite;
  final VoidCallback onOpenActions;
  final VoidCallback? onArtistTap;

  @override
  Widget build(BuildContext context) {
    final bool scrollLongText =
        FlumusicVisualStyleScope.scrollLongTextOf(context);
    final Widget artistText = Text(
      track.artist,
      style: FlumusicTypography.bodyMd.copyWith(
        fontSize: 15.0,
        color: FlumusicColors.onSurface.withValues(alpha: 0.70),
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
              MarqueeText(
                track.title,
                enabled: scrollLongText,
                isPowerSaveMode: isPowerSaveMode,
                style: FlumusicTypography.headlineLg.copyWith(
                  fontSize: 23.0,
                  height: 1.22,
                  fontWeight: FontWeight.w700,
                  letterSpacing: -0.45,
                ),
              ),
              const SizedBox(height: 3.0),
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
        const SizedBox(width: FlumusicSpacing.sm),
        LivelyPressButton(
          isPowerSaveMode: isPowerSaveMode,
          child: SizedBox(
            width: 40.0,
            height: 40.0,
            child: DecoratedBox(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: FlumusicColors.onSurface.withValues(
                  alpha: isFavorite ? 0.14 : 0.09,
                ),
              ),
              child: IconButton(
                onPressed: onToggleFavorite,
                tooltip: 'Favorite',
                padding: EdgeInsets.zero,
                icon: Icon(
                  isFavorite
                      ? CupertinoIcons.heart_fill
                      : CupertinoIcons.heart,
                  size: 20.0,
                  color: isFavorite
                      ? FlumusicColors.accent
                      : FlumusicColors.onSurface.withValues(alpha: 0.84),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: FlumusicSpacing.sm),
        LivelyPressButton(
          isPowerSaveMode: isPowerSaveMode,
          child: SizedBox(
            key: const ValueKey<String>('now_playing_more_button'),
            width: 40.0,
            height: 40.0,
            child: DecoratedBox(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: FlumusicColors.onSurface.withValues(alpha: 0.09),
              ),
              child: IconButton(
                onPressed: onOpenActions,
                tooltip: 'Track actions',
                padding: EdgeInsets.zero,
                icon: Icon(
                  CupertinoIcons.ellipsis,
                  size: 19.0,
                  color: FlumusicColors.onSurface.withValues(alpha: 0.86),
                ),
              ),
            ),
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
    required this.accentColor,
    required this.onChanged,
    required this.onChangeEnd,
  });

  final bool isBuffering;
  final double positionMs;
  final double maxDurationMs;
  final String elapsedLabel;
  final String remainingLabel;
  final Color accentColor;
  final ValueChanged<double> onChanged;
  final ValueChanged<double> onChangeEnd;

  @override
  Widget build(BuildContext context) {
    final TextStyle timeStyle = FlumusicTypography.tabular(
      FlumusicTypography.labelSm.copyWith(
        fontSize: 11.5,
        color: FlumusicColors.onSurface.withValues(alpha: 0.62),
      ),
    );

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        SizedBox(
          height: 26.0,
          child: Center(
            child: isBuffering
                ? ClipRRect(
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    child: LinearProgressIndicator(
                      value: null,
                      minHeight: 3.0,
                      color: accentColor,
                      backgroundColor:
                          FlumusicColors.onSurface.withValues(alpha: 0.14),
                    ),
                  )
                : SliderTheme(
                    data: SliderTheme.of(context).copyWith(
                      trackHeight: 3.0,
                      activeTrackColor: accentColor,
                      inactiveTrackColor:
                          FlumusicColors.onSurface.withValues(alpha: 0.16),
                      thumbColor: FlumusicColors.onSurface,
                      overlayColor: accentColor.withValues(alpha: 0.16),
                      thumbShape: const RoundSliderThumbShape(
                        enabledThumbRadius: 5.5,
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
        const SizedBox(height: 2.0),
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
  const _QualityBadge({
    required this.label,
    required this.isPowerSaveMode,
  });

  final String label;
  final bool isPowerSaveMode;

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 220.0),
      child: DecoratedBox(
        key: const ValueKey<String>('now_playing_quality_badge'),
        decoration: BoxDecoration(
          color: FlumusicColors.onSurface.withValues(
            alpha: isPowerSaveMode ? 0.08 : 0.09,
          ),
          borderRadius: FlumusicRadius.smRadius,
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: 9.0,
            vertical: 3.5,
          ),
          child: FittedBox(
            fit: BoxFit.scaleDown,
            child: Text(
              label,
              maxLines: 1,
              softWrap: false,
              style: FlumusicTypography.tabular(
                FlumusicTypography.labelSm,
              ).copyWith(
                fontSize: 10.5,
                letterSpacing: 0.35,
                fontWeight: FontWeight.w600,
                color: FlumusicColors.onSurface.withValues(alpha: 0.72),
              ),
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
    required this.isCompact,
    required this.isPowerSaveMode,
    required this.accentColor,
    required this.onToggleShuffle,
    required this.onPreviousTrack,
    required this.onPlayPause,
    required this.onNextTrack,
    required this.onCycleRepeat,
  });

  final bool isPlaying;
  final bool shuffleEnabled;
  final RepeatMode repeatMode;
  final bool isCompact;
  final bool isPowerSaveMode;
  final Color accentColor;
  final VoidCallback? onToggleShuffle;
  final VoidCallback? onPreviousTrack;
  final VoidCallback? onPlayPause;
  final VoidCallback? onNextTrack;
  final VoidCallback? onCycleRepeat;

  @override
  Widget build(BuildContext context) {
    final bool repeatActive = repeatMode != RepeatMode.off;
    final IconData repeatIcon = repeatMode == RepeatMode.one
        ? CupertinoIcons.repeat_1
        : CupertinoIcons.repeat;
    final double playButtonSize = isCompact ? 58.0 : 64.0;
    final double playIconSize = isCompact ? 40.0 : 44.0;

    final List<Shadow>? transportGlyphShadows = isPowerSaveMode
        ? null
        : <Shadow>[
            Shadow(
              color: FlumusicColors.shadowBase.withValues(alpha: 0.28),
              blurRadius: 6.0,
              offset: const Offset(0.0, 2.0),
            ),
          ];

    return FittedBox(
      fit: BoxFit.scaleDown,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          _ModeControlButton(
            tooltip: 'Shuffle',
            icon: CupertinoIcons.shuffle,
            active: shuffleEnabled,
            isPowerSaveMode: isPowerSaveMode,
            accentColor: accentColor,
            onPressed: onToggleShuffle,
          ),
          const SizedBox(width: FlumusicSpacing.sm),
          LivelyPressButton(
            isPowerSaveMode: isPowerSaveMode,
            child: IconButton(
              onPressed: onPreviousTrack,
              tooltip: 'Previous',
              iconSize: 30.0,
              constraints: const BoxConstraints(minWidth: 52.0, minHeight: 52.0),
              icon: Icon(
                FlumusicTransportIcons.previous,
                color: FlumusicColors.onSurface.withValues(alpha: 0.94),
                shadows: transportGlyphShadows,
              ),
            ),
          ),
          const SizedBox(width: FlumusicSpacing.md),
          LivelyPressButton(
            heavyHaptic: true,
            pressedScale: 0.92,
            isPowerSaveMode: isPowerSaveMode,
            child: SizedBox(
              key: const ValueKey<String>('now_playing_play_pause_button'),
              width: playButtonSize,
              height: playButtonSize,
              child: IconButton(
                onPressed: onPlayPause,
                tooltip: isPlaying ? 'Pause' : 'Play',
                padding: EdgeInsets.zero,
                splashRadius: playButtonSize * 0.52,
                icon: LivelyPlayPauseIcon(
                  isPlaying: isPlaying,
                  color: FlumusicColors.onSurface,
                  size: playIconSize,
                  isPowerSaveMode: isPowerSaveMode,
                ),
              ),
            ),
          ),
          const SizedBox(width: FlumusicSpacing.md),
          LivelyPressButton(
            isPowerSaveMode: isPowerSaveMode,
            child: IconButton(
              onPressed: onNextTrack,
              tooltip: 'Next',
              iconSize: 30.0,
              constraints: const BoxConstraints(minWidth: 52.0, minHeight: 52.0),
              icon: Icon(
                FlumusicTransportIcons.next,
                color: FlumusicColors.onSurface.withValues(alpha: 0.94),
                shadows: transportGlyphShadows,
              ),
            ),
          ),
          const SizedBox(width: FlumusicSpacing.sm),
          _ModeControlButton(
            tooltip: 'Repeat',
            icon: repeatIcon,
            active: repeatActive,
            isPowerSaveMode: isPowerSaveMode,
            accentColor: accentColor,
            onPressed: onCycleRepeat,
          ),
        ],
      ),
    );
  }
}

class _ModeControlButton extends StatelessWidget {
  const _ModeControlButton({
    required this.tooltip,
    required this.icon,
    required this.active,
    required this.isPowerSaveMode,
    required this.accentColor,
    required this.onPressed,
  });

  final String tooltip;
  final IconData icon;
  final bool active;
  final bool isPowerSaveMode;
  final Color accentColor;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    return LivelyPressButton(
      isPowerSaveMode: isPowerSaveMode,
      child: Stack(
        alignment: Alignment.bottomCenter,
        children: <Widget>[
          IconButton(
            onPressed: onPressed,
            tooltip: tooltip,
            constraints: const BoxConstraints(minWidth: 48.0, minHeight: 48.0),
            icon: Icon(
              icon,
              size: 22.0,
              color: active
                  ? accentColor
                  : FlumusicColors.onSurface.withValues(alpha: 0.58),
            ),
          ),
          if (active)
            Positioned(
              bottom: 4.0,
              child: Container(
                width: 4.0,
                height: 4.0,
                decoration: BoxDecoration(
                  color: accentColor,
                  shape: BoxShape.circle,
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _UtilityRow extends StatelessWidget {
  const _UtilityRow({
    required this.onOpenLyrics,
    required this.onOpenQueue,
    required this.isPowerSaveMode,
    this.qualityBadge,
    this.hasLyrics = false,
  });

  final VoidCallback onOpenLyrics;
  final VoidCallback onOpenQueue;
  final bool isPowerSaveMode;
  final String? qualityBadge;
  final bool hasLyrics;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: FlumusicSpacing.xs),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: <Widget>[
          LivelyPressButton(
            isPowerSaveMode: isPowerSaveMode,
            child: SizedBox(
              key: const ValueKey<String>('now_playing_lyrics_bubble_button'),
              width: 44.0,
              height: 44.0,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: hasLyrics
                      ? FlumusicColors.onSurface.withValues(alpha: 0.14)
                      : Colors.transparent,
                ),
                child: IconButton(
                  onPressed: onOpenLyrics,
                  tooltip: 'Synced Lyrics',
                  padding: EdgeInsets.zero,
                  icon: Icon(
                    hasLyrics
                        ? FlumusicTransportIcons.lyrics
                        : FlumusicTransportIcons.lyricsOutline,
                    size: 21.0,
                    color: hasLyrics
                        ? FlumusicColors.onSurface
                        : FlumusicColors.onSurface.withValues(alpha: 0.70),
                  ),
                ),
              ),
            ),
          ),
          if (qualityBadge != null)
            Flexible(
              child: Padding(
                padding:
                    const EdgeInsets.symmetric(horizontal: FlumusicSpacing.sm),
                child: _QualityBadge(
                  label: qualityBadge!,
                  isPowerSaveMode: isPowerSaveMode,
                ),
              ),
            )
          else
            const Spacer(),
          LivelyPressButton(
            isPowerSaveMode: isPowerSaveMode,
            child: SizedBox(
              key: const ValueKey<String>('now_playing_queue_button'),
              width: 44.0,
              height: 44.0,
              child: IconButton(
                onPressed: onOpenQueue,
                tooltip: 'Up Next Queue',
                padding: EdgeInsets.zero,
                icon: Icon(
                  FlumusicTransportIcons.queue,
                  size: 21.0,
                  color: FlumusicColors.onSurface.withValues(alpha: 0.76),
                ),
              ),
            ),
          ),
        ],
      ),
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
