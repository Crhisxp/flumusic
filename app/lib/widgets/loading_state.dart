// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../theme/flumusic_tokens.dart';

/// Layout variants for [FlumusicLoadingState] subtle obsidian skeletons.
enum FlumusicLoadingLayout {
  list,
  grid,
  detail,
}

/// Shared layout-aware loading skeleton primitive with subtle tonal pulse that
/// halts automatically under power-save mode or reduced-motion accessibility.
class FlumusicLoadingState extends StatefulWidget {
  const FlumusicLoadingState({
    super.key,
    this.layout = FlumusicLoadingLayout.list,
    this.itemCount = 6,
    this.isPowerSaveMode = false,
    this.padding = const EdgeInsets.symmetric(
      horizontal: FlumusicSpacing.pageMargin,
      vertical: FlumusicSpacing.md,
    ),
  });

  final FlumusicLoadingLayout layout;
  final int itemCount;
  final bool isPowerSaveMode;
  final EdgeInsetsGeometry padding;

  @override
  State<FlumusicLoadingState> createState() => _FlumusicLoadingStateState();
}

class _FlumusicLoadingStateState extends State<FlumusicLoadingState>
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
  void didUpdateWidget(covariant FlumusicLoadingState oldWidget) {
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
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Semantics(
      label: 'Loading content',
      child: AnimatedBuilder(
        animation: _controller,
        builder: (BuildContext context, Widget? child) {
          final Color barColor = Color.lerp(
                scheme.surfaceContainerLow,
                scheme.surfaceContainer,
                _controller.value,
              ) ??
              scheme.surfaceContainerLow;

          switch (widget.layout) {
            case FlumusicLoadingLayout.list:
              return _buildListSkeleton(barColor);
            case FlumusicLoadingLayout.grid:
              return _buildGridSkeleton(barColor);
            case FlumusicLoadingLayout.detail:
              return _buildDetailSkeleton(barColor);
          }
        },
      ),
    );
  }

  Widget _buildListSkeleton(Color barColor) {
    return ListView.separated(
      padding: widget.padding,
      shrinkWrap: true,
      physics: const NeverScrollableScrollPhysics(),
      itemCount: widget.itemCount,
      separatorBuilder: (BuildContext context, int index) =>
          const SizedBox(height: FlumusicSpacing.smMd),
      itemBuilder: (BuildContext context, int index) =>
          _SkeletonTrackRow(barColor: barColor),
    );
  }

  Widget _buildGridSkeleton(Color barColor) {
    return GridView.builder(
      padding: widget.padding,
      shrinkWrap: true,
      physics: const NeverScrollableScrollPhysics(),
      itemCount: widget.itemCount,
      gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
        crossAxisCount: 2,
        mainAxisSpacing: FlumusicSpacing.smMd,
        crossAxisSpacing: FlumusicSpacing.smMd,
        childAspectRatio: 0.84,
      ),
      itemBuilder: (BuildContext context, int index) {
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Expanded(
              child: _SkeletonBlock(
                color: barColor,
                radius: FlumusicRadius.baseRadius,
              ),
            ),
            const SizedBox(height: FlumusicSpacing.sm),
            _SkeletonBlock(
              color: barColor,
              height: 13.0,
              radius: FlumusicRadius.smRadius,
            ),
            const SizedBox(height: FlumusicSpacing.xs),
            FractionallySizedBox(
              widthFactor: 0.62,
              child: _SkeletonBlock(
                color: barColor,
                height: 11.0,
                radius: FlumusicRadius.smRadius,
              ),
            ),
          ],
        );
      },
    );
  }

  Widget _buildDetailSkeleton(Color barColor) {
    return Padding(
      padding: widget.padding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          _SkeletonBlock(
            color: barColor,
            width: 196.0,
            height: 196.0,
            radius: FlumusicRadius.lgRadius,
          ),
          const SizedBox(height: FlumusicSpacing.lg),
          _SkeletonBlock(
            color: barColor,
            width: 180.0,
            height: 22.0,
            radius: FlumusicRadius.smRadius,
          ),
          const SizedBox(height: FlumusicSpacing.sm),
          _SkeletonBlock(
            color: barColor,
            width: 120.0,
            height: 14.0,
            radius: FlumusicRadius.smRadius,
          ),
          const SizedBox(height: FlumusicSpacing.lg),
          for (int i = 0; i < widget.itemCount.clamp(1, 5); i++) ...<Widget>[
            _SkeletonTrackRow(barColor: barColor),
            if (i < widget.itemCount.clamp(1, 5) - 1)
              const SizedBox(height: FlumusicSpacing.smMd),
          ],
        ],
      ),
    );
  }
}

/// Backwards-compatible list-only skeleton primitive backed by
/// [FlumusicLoadingState].
class FlumusicSkeletonList extends StatelessWidget {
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
  Widget build(BuildContext context) {
    return FlumusicLoadingState(
      layout: FlumusicLoadingLayout.list,
      itemCount: itemCount,
      isPowerSaveMode: isPowerSaveMode,
      padding: padding,
    );
  }
}

class _SkeletonTrackRow extends StatelessWidget {
  const _SkeletonTrackRow({required this.barColor});

  final Color barColor;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: <Widget>[
        _SkeletonBlock(
          color: barColor,
          width: 48.0,
          height: 48.0,
          radius: FlumusicRadius.smRadius,
        ),
        const SizedBox(width: FlumusicSpacing.md),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              _SkeletonBlock(
                color: barColor,
                height: 14.0,
                radius: FlumusicRadius.smRadius,
              ),
              const SizedBox(height: FlumusicSpacing.xs + 2.0),
              FractionallySizedBox(
                widthFactor: 0.6,
                child: _SkeletonBlock(
                  color: barColor,
                  height: 12.0,
                  radius: FlumusicRadius.smRadius,
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

class _SkeletonBlock extends StatelessWidget {
  const _SkeletonBlock({
    required this.color,
    required this.radius,
    this.width = double.infinity,
    this.height,
  });

  final Color color;
  final BorderRadius radius;
  final double width;
  final double? height;

  @override
  Widget build(BuildContext context) {
    return ClipRRect(
      borderRadius: radius,
      child: ColoredBox(
        color: color,
        child: SizedBox(width: width, height: height),
      ),
    );
  }
}
