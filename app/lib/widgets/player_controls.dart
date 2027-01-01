// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Consistent rounded filled transport icons shared across `NowPlayingScreen`,
/// `SyncedLyricsScreen`, and `MiniPlayer`.
abstract final class FlumusicTransportIcons {
  static const IconData play = CupertinoIcons.play_fill;
  static const IconData pause = CupertinoIcons.pause_fill;
  static const IconData previous = CupertinoIcons.backward_fill;
  static const IconData next = CupertinoIcons.forward_fill;
  static const IconData lyrics = CupertinoIcons.quote_bubble_fill;
  static const IconData lyricsOutline = CupertinoIcons.quote_bubble;
  static const IconData queue = CupertinoIcons.list_bullet;
}

/// Tactile press-scale micro-interaction (`0.92 ↔ 1.0`) with optional subtle
/// haptic feedback. Uses a passive [Listener] so it never interferes with inner
/// [IconButton] or [InkWell] hit-testing or semantics.
class LivelyPressButton extends StatefulWidget {
  const LivelyPressButton({
    super.key,
    required this.child,
    this.pressedScale = 0.92,
    this.enableHaptics = true,
    this.heavyHaptic = false,
    this.isPowerSaveMode = false,
  });

  final Widget child;
  final double pressedScale;
  final bool enableHaptics;
  final bool heavyHaptic;
  final bool isPowerSaveMode;

  @override
  State<LivelyPressButton> createState() => _LivelyPressButtonState();
}

class _LivelyPressButtonState extends State<LivelyPressButton> {
  bool _pressed = false;

  void _setPressed(bool next) {
    if (_pressed == next) {
      return;
    }
    setState(() {
      _pressed = next;
    });
  }

  @override
  Widget build(BuildContext context) {
    final bool disableAnimations = widget.isPowerSaveMode ||
        (MediaQuery.maybeDisableAnimationsOf(context) ?? false);
    if (disableAnimations) {
      return widget.child;
    }

    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (_) {
        _setPressed(true);
        if (widget.enableHaptics) {
          if (widget.heavyHaptic) {
            HapticFeedback.lightImpact();
          } else {
            HapticFeedback.selectionClick();
          }
        }
      },
      onPointerUp: (_) => _setPressed(false),
      onPointerCancel: (_) => _setPressed(false),
      child: AnimatedScale(
        scale: _pressed ? widget.pressedScale : 1.0,
        duration: const Duration(milliseconds: 110),
        curve: Curves.easeOutCubic,
        child: widget.child,
      ),
    );
  }
}

/// Smoothly morphs between clean, circle-free play and pause glyphs with a
/// lightweight scale + fade switcher, respecting power-save and reduced-motion.
class LivelyPlayPauseIcon extends StatelessWidget {
  const LivelyPlayPauseIcon({
    super.key,
    required this.isPlaying,
    required this.color,
    this.size = 36.0,
    this.isPowerSaveMode = false,
    this.shadows,
  });

  final bool isPlaying;
  final Color color;
  final double size;
  final bool isPowerSaveMode;
  final List<Shadow>? shadows;

  @override
  Widget build(BuildContext context) {
    final bool disableAnimations = isPowerSaveMode ||
        (MediaQuery.maybeDisableAnimationsOf(context) ?? false);
    final List<Shadow>? resolvedShadows = shadows ??
        (disableAnimations
            ? null
            : const <Shadow>[
                Shadow(
                  color: Color(0x52000000),
                  blurRadius: 10.0,
                  offset: Offset(0.0, 2.0),
                ),
              ]);
    final Widget icon = Icon(
      isPlaying ? FlumusicTransportIcons.pause : FlumusicTransportIcons.play,
      key: ValueKey<bool>(isPlaying),
      color: color,
      size: size,
      shadows: resolvedShadows,
    );

    if (disableAnimations) {
      return icon;
    }

    return AnimatedSwitcher(
      duration: const Duration(milliseconds: 170),
      switchInCurve: Curves.easeOutCubic,
      switchOutCurve: Curves.easeInCubic,
      transitionBuilder: (Widget child, Animation<double> animation) {
        return FadeTransition(
          opacity: animation,
          child: ScaleTransition(
            scale: Tween<double>(begin: 0.78, end: 1.0).animate(animation),
            child: child,
          ),
        );
      },
      child: icon,
    );
  }
}
