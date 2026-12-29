import 'dart:async';

import 'package:flutter/widgets.dart';

/// Lightweight, GPU-friendly single-line horizontal marquee text widget.
///
/// Renders a plain [Text] with [TextOverflow.ellipsis] whenever:
/// - [enabled] is `false`,
/// - [isPowerSaveMode] is `true`,
/// - system reduced motion (`disableAnimations`) is enabled, or
/// - the measured text fits inside the available width.
///
/// When overflowing and active, gently pauses at the start, scrolls smoothly
/// across the overflow distance, pauses at the end, and resets cleanly.
class MarqueeText extends StatefulWidget {
  const MarqueeText(
    this.text, {
    super.key,
    required this.style,
    this.enabled = true,
    this.isPowerSaveMode = false,
    this.velocityPxPerSec = 32.0,
    this.startPause = const Duration(milliseconds: 1600),
    this.endPause = const Duration(milliseconds: 1200),
    this.trailingGap = 36.0,
  });

  final String text;
  final TextStyle style;
  final bool enabled;
  final bool isPowerSaveMode;
  final double velocityPxPerSec;
  final Duration startPause;
  final Duration endPause;
  final double trailingGap;

  @override
  State<MarqueeText> createState() => _MarqueeTextState();
}

class _MarqueeTextState extends State<MarqueeText> {
  final ScrollController _scrollController = ScrollController();
  Timer? _pauseTimer;
  int _cycleGeneration = 0;
  bool _isOverflowing = false;

  @override
  void didUpdateWidget(covariant MarqueeText oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.text != widget.text ||
        oldWidget.enabled != widget.enabled ||
        oldWidget.isPowerSaveMode != widget.isPowerSaveMode ||
        oldWidget.style != widget.style) {
      _stopAndReset();
    }
  }

  @override
  void dispose() {
    _cycleGeneration++;
    _pauseTimer?.cancel();
    _scrollController.dispose();
    super.dispose();
  }

  void _stopAndReset() {
    _cycleGeneration++;
    _pauseTimer?.cancel();
    _pauseTimer = null;
    if (_scrollController.hasClients) {
      _scrollController.jumpTo(0.0);
    }
  }

  void _scheduleCycle({
    required bool shouldScroll,
    required double maxExtent,
  }) {
    if (!shouldScroll || maxExtent <= 2.0) {
      if (_isOverflowing) {
        _isOverflowing = false;
        _stopAndReset();
      }
      return;
    }

    if (_isOverflowing && _pauseTimer != null) {
      return;
    }
    _isOverflowing = true;
    final int gen = ++_cycleGeneration;
    _pauseTimer?.cancel();
    _pauseTimer = Timer(widget.startPause, () {
      _runScrollPass(gen: gen, distancePx: maxExtent);
    });
  }

  Future<void> _runScrollPass({
    required int gen,
    required double distancePx,
  }) async {
    if (!mounted || gen != _cycleGeneration || !_scrollController.hasClients) {
      return;
    }
    final double target = _scrollController.position.maxScrollExtent;
    if (target <= 2.0) {
      return;
    }
    final int durationMs =
        ((distancePx / widget.velocityPxPerSec) * 1000.0).round().clamp(
              900,
              12000,
            );
    try {
      await _scrollController.animateTo(
        target,
        duration: Duration(milliseconds: durationMs),
        curve: Curves.linear,
      );
    } catch (_) {
      return;
    }
    if (!mounted || gen != _cycleGeneration) {
      return;
    }
    _pauseTimer = Timer(widget.endPause, () {
      if (!mounted || gen != _cycleGeneration || !_scrollController.hasClients) {
        return;
      }
      _scrollController.jumpTo(0.0);
      _pauseTimer = Timer(widget.startPause, () {
        _runScrollPass(gen: gen, distancePx: distancePx);
      });
    });
  }

  @override
  Widget build(BuildContext context) {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final bool allowMarquee =
        widget.enabled && !widget.isPowerSaveMode && !disableAnimations;

    if (!allowMarquee) {
      _stopAndReset();
      _isOverflowing = false;
      return Text(
        widget.text,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: widget.style,
      );
    }

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final double maxWidth = constraints.maxWidth;
        if (!maxWidth.isFinite || maxWidth <= 0.0) {
          return Text(
            widget.text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: widget.style,
          );
        }

        final TextPainter painter = TextPainter(
          text: TextSpan(text: widget.text, style: widget.style),
          maxLines: 1,
          textDirection: Directionality.of(context),
          textScaler: MediaQuery.textScalerOf(context),
        )..layout();

        final double overflowPx = painter.width - maxWidth;
        if (overflowPx <= 2.0) {
          _scheduleCycle(shouldScroll: false, maxExtent: 0.0);
          return Text(
            widget.text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: widget.style,
          );
        }

        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) {
            _scheduleCycle(
              shouldScroll: true,
              maxExtent: overflowPx + widget.trailingGap,
            );
          }
        });

        return ClipRect(
          child: SingleChildScrollView(
            key: const ValueKey<String>('marquee_text_scroll_view'),
            controller: _scrollController,
            scrollDirection: Axis.horizontal,
            physics: const NeverScrollableScrollPhysics(),
            child: Padding(
              padding: EdgeInsets.only(right: widget.trailingGap),
              child: Text(
                widget.text,
                maxLines: 1,
                softWrap: false,
                style: widget.style,
              ),
            ),
          ),
        );
      },
    );
  }
}
