// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';

/// Shared empty-state primitive using Surfaces-over-Borders restraint and
/// Cupertino iconography.
class FlumusicEmptyState extends StatelessWidget {
  const FlumusicEmptyState({
    super.key,
    required this.icon,
    required this.title,
    required this.subtitle,
    this.actionLabel,
    this.onAction,
    this.compact = false,
  });

  /// Favorites empty-state preset.
  const FlumusicEmptyState.favorites({
    super.key,
    this.actionLabel,
    this.onAction,
    this.compact = false,
  })  : icon = CupertinoIcons.heart,
        title = 'No favorites yet',
        subtitle = 'Save your favorite tracks here for quick access.';

  /// Search empty-state preset.
  const FlumusicEmptyState.search({
    super.key,
    this.title = 'No results found',
    this.subtitle = 'Try a different track, artist, or album name.',
    this.actionLabel,
    this.onAction,
    this.compact = false,
  }) : icon = CupertinoIcons.search;

  /// Queue empty-state preset.
  const FlumusicEmptyState.queue({
    super.key,
    this.actionLabel,
    this.onAction,
    this.compact = false,
  })  : icon = CupertinoIcons.music_note_list,
        title = 'Your queue is empty',
        subtitle = 'Add tracks from Search or Home to build your Up Next queue.';

  final IconData icon;
  final String title;
  final String subtitle;
  final String? actionLabel;
  final VoidCallback? onAction;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    final double badgeSize = compact ? 52.0 : 64.0;
    final double iconSize = compact ? 24.0 : 28.0;
    return Center(
      child: Padding(
        padding: EdgeInsets.all(
          compact ? FlumusicSpacing.lg : FlumusicSpacing.xl,
        ),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 320.0),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              ClipOval(
                child: ColoredBox(
                  color: scheme.surfaceContainerLow,
                  child: SizedBox(
                    width: badgeSize,
                    height: badgeSize,
                    child: Icon(
                      icon,
                      size: iconSize,
                      color: scheme.onSurfaceVariant,
                    ),
                  ),
                ),
              ),
              const SizedBox(height: FlumusicSpacing.md),
              Text(
                title,
                style: (compact
                        ? FlumusicTypography.titleMd
                        : FlumusicTypography.headlineMd)
                    .copyWith(color: scheme.onSurface),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: FlumusicSpacing.sm),
              Text(
                subtitle,
                style: FlumusicTypography.bodyMd.copyWith(
                  color: scheme.onSurfaceVariant,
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
      ),
    );
  }
}
