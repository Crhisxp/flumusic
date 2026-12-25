import 'dart:ui';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/state_views.dart';

/// Full-screen Synchronized Lyrics view (`SCR-05`).
///
/// Pure presentation layer driven by canonical Rust FFI domain types.
/// Degrades blur and motion effects automatically in power-save or
/// reduced-motion modes to protect frame pacing on Android 10-11 devices.
class SyncedLyricsScreen extends StatefulWidget {
  const SyncedLyricsScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.track,
    this.lines = const <LyricsLine>[],
    this.source = LyricsSource.lrclib,
    this.positionMs,
    this.outputLatencyMs = 0,
    this.ambientColor,
    this.isPowerSaveMode = false,
    this.errorTitle = 'Unable to load lyrics',
    this.errorMessage =
        'Could not load synchronized lyrics. Playback continues uninterrupted.',
    this.errorCode,
    this.onRetry,
    this.onClose,
    this.onLineTap,
  });

  final FlumusicViewState state;
  final Track? track;
  final List<LyricsLine> lines;
  final LyricsSource source;
  final BigInt? positionMs;
  final int outputLatencyMs;
  final Color? ambientColor;
  final bool isPowerSaveMode;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final VoidCallback? onRetry;
  final VoidCallback? onClose;
  final ValueChanged<LyricsLine>? onLineTap;

  @override
  State<SyncedLyricsScreen> createState() => _SyncedLyricsScreenState();
}

class _SyncedLyricsScreenState extends State<SyncedLyricsScreen> {
  final ScrollController _scrollController = ScrollController();
  final GlobalKey _activeLineKey = GlobalKey();
  int _lastActiveIndex = 0;

  @override
  void initState() {
    super.initState();
    _lastActiveIndex = _computeActiveIndex();
  }

  @override
  void didUpdateWidget(covariant SyncedLyricsScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    final int nextIndex = _computeActiveIndex();
    if (nextIndex != _lastActiveIndex) {
      _lastActiveIndex = nextIndex;
      _scrollToActiveLine();
    }
  }

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  int _computeActiveIndex() {
    if (widget.lines.isEmpty) {
      return 0;
    }
    final BigInt rawPos = widget.positionMs ?? BigInt.zero;
    final BigInt latency = BigInt.from(widget.outputLatencyMs);
    final BigInt effectivePos =
        rawPos > latency ? rawPos - latency : BigInt.zero;

    int activeIndex = 0;
    for (int i = 0; i < widget.lines.length; i++) {
      final LyricsLine line = widget.lines[i];
      if (line.startMs <= effectivePos) {
        activeIndex = i;
      }
    }
    return activeIndex;
  }

  void _scrollToActiveLine() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) {
        return;
      }
      final BuildContext? targetContext = _activeLineKey.currentContext;
      if (targetContext == null) {
        return;
      }
      final bool disableAnimations =
          MediaQuery.maybeDisableAnimationsOf(context) ?? false;
      final bool reduceEffects = widget.isPowerSaveMode || disableAnimations;

      Scrollable.ensureVisible(
        targetContext,
        alignment: 0.35,
        duration: reduceEffects ? Duration.zero : FlumusicMotion.surfaceEnter,
        curve: FlumusicMotion.surfaceEnterCurve,
      );
    });
  }

  void _handleClose(BuildContext context) {
    if (widget.onClose != null) {
      widget.onClose!();
    } else {
      Navigator.of(context).maybePop();
    }
  }

  String? _attributionLabel(LyricsSource source) {
    switch (source) {
      case LyricsSource.lrclib:
        return 'Lyrics by LRCLIB';
      case LyricsSource.embedded:
        return 'Embedded lyrics';
      case LyricsSource.none:
        return null;
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: FlumusicColors.obsidian,
      body: AmbientBackground(
        accentColor: widget.ambientColor,
        isPowerSaveMode: widget.isPowerSaveMode,
        child: SafeArea(
          child: Column(
            children: <Widget>[
              _CompactHeader(
                track: widget.track,
                onClose: () => _handleClose(context),
              ),
              Expanded(
                child: _buildBody(context),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildBody(BuildContext context) {
    switch (widget.state) {
      case FlumusicViewState.loading:
        return FlumusicSkeletonList(isPowerSaveMode: widget.isPowerSaveMode);
      case FlumusicViewState.empty:
        return FlumusicEmptyState(
          icon: Icons.lyrics_outlined,
          title: 'No synced lyrics available',
          subtitle: 'Synchronized lyrics are not available for this track.',
          actionLabel: 'Back to Player',
          onAction: () => _handleClose(context),
        );
      case FlumusicViewState.error:
        return Center(
          child: Padding(
            padding: const EdgeInsets.all(FlumusicSpacing.pageMargin),
            child: FlumusicErrorCard(
              title: widget.errorTitle,
              message: widget.errorMessage,
              errorCode: widget.errorCode,
              onRetry: widget.onRetry ?? () {},
              isPowerSaveMode: widget.isPowerSaveMode,
            ),
          ),
        );
      case FlumusicViewState.active:
        if (widget.lines.isEmpty) {
          return FlumusicEmptyState(
            icon: Icons.lyrics_outlined,
            title: 'No synced lyrics available',
            subtitle: 'Synchronized lyrics are not available for this track.',
            actionLabel: 'Back to Player',
            onAction: () => _handleClose(context),
          );
        }
        return _buildActiveLyrics(context);
    }
  }

  Widget _buildActiveLyrics(BuildContext context) {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool reduceEffects = widget.isPowerSaveMode || disableAnimations;
    final int activeIndex = _computeActiveIndex();
    final String? attribution = _attributionLabel(widget.source);

    return Column(
      children: <Widget>[
        Expanded(
          child: ListView.builder(
            controller: _scrollController,
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.pageMargin,
              vertical: FlumusicSpacing.xl,
            ),
            itemCount: widget.lines.length,
            itemBuilder: (BuildContext context, int index) {
              final LyricsLine line = widget.lines[index];
              final bool isActive = index == activeIndex;
              return _LyricLineTile(
                key: isActive ? _activeLineKey : null,
                line: line,
                isActive: isActive,
                reduceEffects: reduceEffects,
                onTap: widget.onLineTap != null
                    ? () => widget.onLineTap!(line)
                    : null,
              );
            },
          ),
        ),
        if (attribution != null)
          Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.pageMargin,
              vertical: FlumusicSpacing.md,
            ),
            child: Text(
              attribution,
              style: FlumusicTypography.labelSm.copyWith(
                color: FlumusicColors.muted,
              ),
              textAlign: TextAlign.center,
            ),
          ),
      ],
    );
  }
}

class _CompactHeader extends StatelessWidget {
  const _CompactHeader({
    required this.track,
    required this.onClose,
  });

  final Track? track;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.pageMargin,
        vertical: FlumusicSpacing.md,
      ),
      child: Row(
        children: <Widget>[
          _HeaderArtwork(artworkUrl: track?.artworkUrl),
          const SizedBox(width: FlumusicSpacing.sm + 4.0),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  track?.title ?? 'Lyrics',
                  style: FlumusicTypography.titleMd,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                if (track?.artist != null && track!.artist.isNotEmpty)
                  Text(
                    track!.artist,
                    style: FlumusicTypography.bodySm,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
              ],
            ),
          ),
          const SizedBox(width: FlumusicSpacing.sm),
          Container(
            width: 40.0,
            height: 40.0,
            decoration: BoxDecoration(
              color: FlumusicColors.surfaceContainerLow,
              borderRadius: BorderRadius.circular(FlumusicRadius.full),
              border: Border.all(color: FlumusicColors.glassBorder),
            ),
            child: IconButton(
              onPressed: onClose,
              tooltip: 'Close',
              icon: const Icon(
                Icons.close_rounded,
                size: 20.0,
                color: FlumusicColors.onSurface,
              ),
              padding: EdgeInsets.zero,
            ),
          ),
        ],
      ),
    );
  }
}

class _HeaderArtwork extends StatelessWidget {
  const _HeaderArtwork({this.artworkUrl});

  final String? artworkUrl;

  @override
  Widget build(BuildContext context) {
    final String? url = artworkUrl;
    if (url == null || url.isEmpty) {
      return _buildPlaceholder();
    }
    return ClipRRect(
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: Image.network(
        url,
        width: 44.0,
        height: 44.0,
        fit: BoxFit.cover,
        errorBuilder:
            (BuildContext context, Object error, StackTrace? stackTrace) =>
                _buildPlaceholder(),
      ),
    );
  }

  Widget _buildPlaceholder() {
    return Container(
      width: 44.0,
      height: 44.0,
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.sm),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: const Icon(
        Icons.music_note_rounded,
        size: 20.0,
        color: FlumusicColors.onSurfaceVariant,
      ),
    );
  }
}

class _LyricLineTile extends StatelessWidget {
  const _LyricLineTile({
    super.key,
    required this.line,
    required this.isActive,
    required this.reduceEffects,
    this.onTap,
  });

  final LyricsLine line;
  final bool isActive;
  final bool reduceEffects;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final double targetOpacity = isActive ? 1.0 : 0.38;
    final double targetScale = isActive ? 1.0 : 0.94;
    final TextStyle textStyle = (isActive
            ? FlumusicTypography.displayLgMobile
            : FlumusicTypography.headlineLg)
        .copyWith(color: FlumusicColors.onSurface);

    Widget content = Text(
      line.text,
      style: textStyle,
    );

    if (reduceEffects) {
      content = Opacity(
        opacity: targetOpacity,
        child: Transform.scale(
          scale: targetScale,
          alignment: Alignment.centerLeft,
          child: content,
        ),
      );
    } else {
      if (!isActive) {
        content = ImageFiltered(
          imageFilter: ImageFilter.blur(sigmaX: 1.2, sigmaY: 1.2),
          child: content,
        );
      }
      content = AnimatedOpacity(
        opacity: targetOpacity,
        duration: FlumusicMotion.stateChange,
        curve: FlumusicMotion.stateChangeCurve,
        child: AnimatedScale(
          scale: targetScale,
          alignment: Alignment.centerLeft,
          duration: FlumusicMotion.stateChange,
          curve: FlumusicMotion.stateChangeCurve,
          child: content,
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm + 4.0),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.xs,
            vertical: FlumusicSpacing.xs,
          ),
          child: content,
        ),
      ),
    );
  }
}
