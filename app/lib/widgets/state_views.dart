// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'glass_surface.dart';

export 'empty_state.dart';
export 'loading_state.dart';

/// Mandatory 4-state view lifecycle for Flumusic screens (SPEC-PRODUCT-01).
enum FlumusicViewState {
  loading,
  empty,
  error,
  active,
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
                CupertinoIcons.exclamationmark_circle,
                color: FlumusicColors.error,
                size: 24.0,
              ),
              const SizedBox(width: FlumusicSpacing.smMd),
              Expanded(
                child: Text(
                  title,
                  style: FlumusicTypography.titleMd,
                ),
              ),
              if (errorCode != null) ...<Widget>[
                const SizedBox(width: FlumusicSpacing.sm),
                ClipRRect(
                  borderRadius: FlumusicRadius.smRadius,
                  child: ColoredBox(
                    color: FlumusicColors.error.withValues(alpha: 0.14),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.sm,
                        vertical: FlumusicSpacing.xs,
                      ),
                      child: Text(
                        errorCode!,
                        style: FlumusicTypography.tabular(
                          FlumusicTypography.labelSm,
                        ).copyWith(color: FlumusicColors.error),
                      ),
                    ),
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
