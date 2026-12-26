// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'glass_surface.dart';

/// Mandatory 4-state view lifecycle for Flumusic screens (SPEC-PRODUCT-01).
enum FlumusicViewState {
  loading,
  empty,
  error,
  active,
}

/// Loading placeholder list with a subtle shimmer that stops in power-save or
/// reduced-motion modes.
class FlumusicSkeletonList extends StatefulWidget {
  const FlumusicSkeletonList({
    super.key,
    this.itemCount = 6,
    this.isPowerSaveMode = false,
    this.padding = const EdgeInsets.symmetric(
      horizontal: FlumusicSpacing.pageMargin,
      vertical: FlumusicSpacing.md,
    ),
  });

  final int itemCount;
  final bool isPowerSaveMode;
  final EdgeInsetsGeometry padding;

  @override
  State<FlumusicSkeletonList> createState() => _FlumusicSkeletonListState();
}

class _FlumusicSkeletonListState extends State<FlumusicSkeletonList>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller;

  @override
  void initState() {
    super.initState();
    _controller = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1400),
    );
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _syncAnimationState();
  }

  @override
  void didUpdateWidget(covariant FlumusicSkeletonList oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.isPowerSaveMode != widget.isPowerSaveMode) {
      _syncAnimationState();
    }
  }

  void _syncAnimationState() {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    if (widget.isPowerSaveMode || disableAnimations) {
      _controller.stop();
      _controller.value = 0.0;
    } else if (!_controller.isAnimating) {
      _controller.repeat(reverse: true);
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _controller,
      builder: (BuildContext context, Widget? child) {
        final Color barColor = Color.lerp(
              FlumusicColors.surfaceContainerLow,
              FlumusicColors.surfaceContainer,
              _controller.value,
            ) ??
            FlumusicColors.surfaceContainerLow;

        return ListView.separated(
          padding: widget.padding,
          shrinkWrap: true,
          physics: const NeverScrollableScrollPhysics(),
          itemCount: widget.itemCount,
          separatorBuilder: (BuildContext context, int index) =>
              const SizedBox(height: FlumusicSpacing.sm + 4.0),
          itemBuilder: (BuildContext context, int index) {
            return Row(
              children: <Widget>[
                Container(
                  width: 48.0,
                  height: 48.0,
                  decoration: BoxDecoration(
                    color: barColor,
                    borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                  ),
                ),
                const SizedBox(width: FlumusicSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Container(
                        height: 14.0,
                        width: double.infinity,
                        decoration: BoxDecoration(
                          color: barColor,
                          borderRadius:
                              BorderRadius.circular(FlumusicRadius.sm),
                        ),
                      ),
                      const SizedBox(height: FlumusicSpacing.xs + 2.0),
                      FractionallySizedBox(
                        widthFactor: 0.6,
                        child: Container(
                          height: 12.0,
                          decoration: BoxDecoration(
                            color: barColor,
                            borderRadius:
                                BorderRadius.circular(FlumusicRadius.sm),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            );
          },
        );
      },
    );
  }
}

/// Centered empty state view with optional primary action.
class FlumusicEmptyState extends StatelessWidget {
  const FlumusicEmptyState({
    super.key,
    required this.icon,
    required this.title,
    required this.subtitle,
    this.actionLabel,
    this.onAction,
  });

  /// Favorites empty state copy.
  const FlumusicEmptyState.favorites({
    super.key,
    this.actionLabel,
    this.onAction,
  })  : icon = Icons.favorite_border_rounded,
        title = 'No favorites yet',
        subtitle = 'Save your favorite tracks here for quick access.';

  final IconData icon;
  final String title;
  final String subtitle;
  final String? actionLabel;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(FlumusicSpacing.xl),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Container(
              width: 64.0,
              height: 64.0,
              decoration: BoxDecoration(
                color: FlumusicColors.surfaceContainerLow,
                borderRadius: BorderRadius.circular(FlumusicRadius.full),
                border: Border.all(color: FlumusicColors.glassBorder),
              ),
              child: Icon(
                icon,
                size: 28.0,
                color: FlumusicColors.onSurfaceVariant,
              ),
            ),
            const SizedBox(height: FlumusicSpacing.md),
            Text(
              title,
              style: FlumusicTypography.headlineMd,
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: FlumusicSpacing.sm),
            Text(
              subtitle,
              style: FlumusicTypography.bodyMd.copyWith(
                color: FlumusicColors.onSurfaceVariant,
              ),
              textAlign: TextAlign.center,
            ),
            if (actionLabel != null && onAction != null) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.lg),
              FilledButton(
                onPressed: onAction,
                child: Text(actionLabel!),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// Recoverable error card rendered inside [GlassSurface].
class FlumusicErrorCard extends StatelessWidget {
  const FlumusicErrorCard({
    super.key,
    required this.title,
    required this.message,
    this.errorCode,
    required this.onRetry,
    this.onNextTrack,
    this.isPowerSaveMode = false,
  });

  final String title;
  final String message;
  final String? errorCode;
  final VoidCallback onRetry;
  final VoidCallback? onNextTrack;
  final bool isPowerSaveMode;

  @override
  Widget build(BuildContext context) {
    return GlassSurface(
      useBlur: false,
      isPowerSaveMode: isPowerSaveMode,
      padding: const EdgeInsets.all(FlumusicSpacing.lg),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              const Icon(
                Icons.error_outline_rounded,
                color: FlumusicColors.error,
                size: 24.0,
              ),
              const SizedBox(width: FlumusicSpacing.sm + 4.0),
              Expanded(
                child: Text(
                  title,
                  style: FlumusicTypography.titleMd,
                ),
              ),
              if (errorCode != null) ...<Widget>[
                const SizedBox(width: FlumusicSpacing.sm),
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.sm,
                    vertical: FlumusicSpacing.xs,
                  ),
                  decoration: BoxDecoration(
                    color: FlumusicColors.error.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                    border: Border.all(
                      color: FlumusicColors.error.withValues(alpha: 0.35),
                    ),
                  ),
                  child: Text(
                    errorCode!,
                    style: FlumusicTypography.tabular(
                      FlumusicTypography.labelSm,
                    ).copyWith(color: FlumusicColors.error),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: FlumusicSpacing.sm),
          Text(
            message,
            style: FlumusicTypography.bodySm,
          ),
          const SizedBox(height: FlumusicSpacing.md),
          Wrap(
            spacing: FlumusicSpacing.sm,
            runSpacing: FlumusicSpacing.sm,
            children: <Widget>[
              FilledButton(
                onPressed: onRetry,
                child: const Text('Retry'),
              ),
              if (onNextTrack != null)
                OutlinedButton(
                  onPressed: onNextTrack,
                  child: const Text('Next Track'),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
