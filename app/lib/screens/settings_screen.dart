// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';

/// Audio streaming quality presets offered in [SettingsScreen].
enum StreamingQualityOption {
  low,
  balanced,
  high,
}

extension _StreamingQualityOptionX on StreamingQualityOption {
  String get label {
    return switch (this) {
      StreamingQualityOption.low => 'Low',
      StreamingQualityOption.balanced => 'Balanced',
      StreamingQualityOption.high => 'High',
    };
  }
}

/// Launcher app icon styles offered in [SettingsScreen].
enum AppIconOption {
  vinyl('vinyl', 'Vinilo'),
  cassette('cassette', 'Casete'),
  banana('banana', 'Banana');

  const AppIconOption(this.iconKey, this.label);

  final String iconKey;
  final String label;

  static AppIconOption fromIconKey(String key) {
    return switch (key) {
      'cassette' => AppIconOption.cassette,
      'banana' => AppIconOption.banana,
      _ => AppIconOption.vinyl,
    };
  }
}

/// Application settings screen (`SCR-07`).
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.isPowerSaveMode = false,
    this.ambientColor,
    this.initialQuality = StreamingQualityOption.high,
    this.initialAppIcon = AppIconOption.vinyl,
    this.cacheSizeMb = 0,
    this.allowClearWhenZero = false,
    this.isBatteryOptimizationExempt = true,
    this.appVersion = '0.1.0',
    this.errorTitle = 'Settings unavailable',
    this.errorMessage =
        'Could not read cache or system battery status. Please retry.',
    this.errorCode,
    this.onQualityChanged,
    this.onAppIconChanged,
    this.onClearCache,
    this.onReviewBatteryOptimization,
    this.onOpenLicense,
    this.onRetry,
  });

  final FlumusicViewState state;
  final bool isPowerSaveMode;
  final Color? ambientColor;
  final StreamingQualityOption initialQuality;
  final AppIconOption initialAppIcon;
  final int cacheSizeMb;
  final bool allowClearWhenZero;
  final bool isBatteryOptimizationExempt;
  final String appVersion;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final ValueChanged<StreamingQualityOption>? onQualityChanged;
  final ValueChanged<AppIconOption>? onAppIconChanged;
  final VoidCallback? onClearCache;
  final VoidCallback? onReviewBatteryOptimization;
  final VoidCallback? onOpenLicense;
  final VoidCallback? onRetry;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  late StreamingQualityOption _selectedQuality;
  late AppIconOption _selectedAppIcon;

  @override
  void initState() {
    super.initState();
    _selectedQuality = widget.initialQuality;
    _selectedAppIcon = widget.initialAppIcon;
  }

  @override
  void didUpdateWidget(covariant SettingsScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialQuality != widget.initialQuality) {
      _selectedQuality = widget.initialQuality;
    }
    if (oldWidget.initialAppIcon != widget.initialAppIcon) {
      _selectedAppIcon = widget.initialAppIcon;
    }
  }

  void _selectQuality(StreamingQualityOption option) {
    if (_selectedQuality == option && widget.state != FlumusicViewState.empty) {
      return;
    }
    setState(() {
      _selectedQuality = option;
    });
    widget.onQualityChanged?.call(option);
  }

  void _selectAppIcon(AppIconOption option) {
    if (_selectedAppIcon == option && widget.state != FlumusicViewState.empty) {
      return;
    }
    setState(() {
      _selectedAppIcon = option;
    });
    widget.onAppIconChanged?.call(option);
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
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              _buildTopBar(context),
              Expanded(child: _buildBody(context)),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildTopBar(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.pageMargin,
        vertical: FlumusicSpacing.md,
      ),
      child: Row(
        children: <Widget>[
          GlassSurface(
            borderRadius: FlumusicRadius.full,
            useBlur: false,
            isPowerSaveMode: widget.isPowerSaveMode,
            child: SizedBox(
              width: 44.0,
              height: 44.0,
              child: IconButton(
                tooltip: 'Back',
                onPressed: () => Navigator.of(context).maybePop(),
                icon: const Icon(
                  Icons.arrow_back_rounded,
                  size: 22.0,
                  color: FlumusicColors.onSurface,
                ),
              ),
            ),
          ),
          const SizedBox(width: FlumusicSpacing.md),
          const Expanded(
            child: Text(
              'Settings',
              style: FlumusicTypography.headlineLg,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildBody(BuildContext context) {
    switch (widget.state) {
      case FlumusicViewState.loading:
        return FlumusicSkeletonList(
          isPowerSaveMode: widget.isPowerSaveMode,
        );
      case FlumusicViewState.error:
        return Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.pageMargin,
            vertical: FlumusicSpacing.md,
          ),
          child: Align(
            alignment: Alignment.topCenter,
            child: FlumusicErrorCard(
              title: widget.errorTitle,
              message: widget.errorMessage,
              errorCode: widget.errorCode,
              onRetry: widget.onRetry ?? () {},
              isPowerSaveMode: widget.isPowerSaveMode,
            ),
          ),
        );
      case FlumusicViewState.empty:
      case FlumusicViewState.active:
        final bool isEmpty = widget.state == FlumusicViewState.empty;
        final int effectiveCacheMb = isEmpty ? 0 : widget.cacheSizeMb;
        final StreamingQualityOption effectiveQuality =
            isEmpty ? StreamingQualityOption.balanced : _selectedQuality;

        return ListView(
          padding: const EdgeInsets.fromLTRB(
            FlumusicSpacing.pageMargin,
            FlumusicSpacing.sm,
            FlumusicSpacing.pageMargin,
            FlumusicSpacing.xl,
          ),
          children: <Widget>[
            const _SectionLabel(title: 'Audio & Streaming'),
            _buildAudioSection(context, effectiveQuality),
            const SizedBox(height: FlumusicSpacing.lg),
            const _SectionLabel(title: 'Sources & Providers'),
            _buildSourcesSection(),
            const SizedBox(height: FlumusicSpacing.lg),
            const _SectionLabel(title: 'Storage & Cache'),
            _buildStorageSection(effectiveCacheMb),
            const SizedBox(height: FlumusicSpacing.lg),
            const _SectionLabel(title: 'Android Background'),
            _buildBackgroundSection(),
            const SizedBox(height: FlumusicSpacing.lg),
            const _SectionLabel(title: 'Apariencia'),
            _buildAppearanceSection(context, _selectedAppIcon),
            const SizedBox(height: FlumusicSpacing.lg),
            const _SectionLabel(title: 'About'),
            _buildAboutSection(),
          ],
        );
    }
  }

  Widget _buildAudioSection(
    BuildContext context,
    StreamingQualityOption selectedQuality,
  ) {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final Duration duration = (widget.isPowerSaveMode || disableAnimations)
        ? Duration.zero
        : FlumusicMotion.stateChange;

    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: widget.isPowerSaveMode,
      padding: const EdgeInsets.all(FlumusicSpacing.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          const Text(
            'Streaming Quality',
            style: FlumusicTypography.titleMd,
          ),
          const SizedBox(height: FlumusicSpacing.xs),
          const Text(
            'AAC / Opus over Wi-Fi & cellular',
            style: FlumusicTypography.bodySm,
          ),
          const SizedBox(height: FlumusicSpacing.md),
          Container(
            padding: const EdgeInsets.all(FlumusicSpacing.xs),
            decoration: BoxDecoration(
              color: FlumusicColors.obsidian.withValues(alpha: 0.45),
              borderRadius: BorderRadius.circular(FlumusicRadius.full),
              border: Border.all(color: FlumusicColors.glassBorder),
            ),
            child: Row(
              children: StreamingQualityOption.values.map((option) {
                final bool isSelected = option == selectedQuality;
                return Expanded(
                  child: Semantics(
                    button: true,
                    selected: isSelected,
                    label: option.label,
                    child: Material(
                      type: MaterialType.transparency,
                      child: InkWell(
                        borderRadius: BorderRadius.circular(
                          FlumusicRadius.full,
                        ),
                        onTap: () => _selectQuality(option),
                        child: AnimatedContainer(
                          duration: duration,
                          curve: FlumusicMotion.stateChangeCurve,
                          padding: const EdgeInsets.symmetric(
                            vertical: FlumusicSpacing.sm + 2.0,
                          ),
                          decoration: BoxDecoration(
                            color: isSelected
                                ? FlumusicColors.primary
                                : const Color(0x00000000),
                            borderRadius: BorderRadius.circular(
                              FlumusicRadius.full,
                            ),
                          ),
                          alignment: Alignment.center,
                          child: Text(
                            option.label,
                            style: FlumusicTypography.labelMd.copyWith(
                              color: isSelected
                                  ? FlumusicColors.onPrimary
                                  : FlumusicColors.onSurfaceVariant,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                );
              }).toList(),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildAppearanceSection(
    BuildContext context,
    AppIconOption selectedIcon,
  ) {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final Duration duration = (widget.isPowerSaveMode || disableAnimations)
        ? Duration.zero
        : FlumusicMotion.stateChange;

    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: widget.isPowerSaveMode,
      padding: const EdgeInsets.all(FlumusicSpacing.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          const Text(
            'Ícono de la aplicación',
            style: FlumusicTypography.titleMd,
          ),
          const SizedBox(height: FlumusicSpacing.md),
          Row(
            children: <Widget>[
              for (int i = 0; i < AppIconOption.values.length; i++) ...<Widget>[
                if (i > 0) const SizedBox(width: FlumusicSpacing.sm),
                Expanded(
                  child: _AppIconCard(
                    option: AppIconOption.values[i],
                    isSelected: AppIconOption.values[i] == selectedIcon,
                    duration: duration,
                    onTap: () => _selectAppIcon(AppIconOption.values[i]),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: FlumusicSpacing.sm + 4.0),
          const Text(
            'El launcher puede tardar un par de segundos en actualizar el ícono.',
            style: FlumusicTypography.bodySm,
          ),
        ],
      ),
    );
  }

  Widget _buildSourcesSection() {
    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: widget.isPowerSaveMode,
      child: const Column(
        children: <Widget>[
          _SettingsRow(
            title: 'YouTube Music',
            subtitle: 'Primary streaming source',
            trailing: _StatusBadge(
              label: 'Active',
              color: FlumusicColors.success,
            ),
          ),
          Divider(color: FlumusicColors.glassBorder, height: 1.0),
          _SettingsRow(
            title: 'Tidal',
            muted: true,
            trailing: _ComingSoonBadge(),
          ),
          Divider(color: FlumusicColors.glassBorder, height: 1.0),
          _SettingsRow(
            title: 'Qobuz',
            muted: true,
            trailing: _ComingSoonBadge(),
          ),
          Divider(color: FlumusicColors.glassBorder, height: 1.0),
          _SettingsRow(
            title: 'Import from Spotify',
            muted: true,
            trailing: _ComingSoonBadge(),
          ),
        ],
      ),
    );
  }

  Widget _buildStorageSection(int effectiveCacheMb) {
    final bool canClear = widget.state != FlumusicViewState.empty &&
        (effectiveCacheMb > 0 || widget.allowClearWhenZero);
    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: widget.isPowerSaveMode,
      padding: const EdgeInsets.all(FlumusicSpacing.md),
      child: Row(
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                const Text(
                  'Audio & Artwork Cache',
                  style: FlumusicTypography.titleMd,
                ),
                const SizedBox(height: FlumusicSpacing.xs),
                Text(
                  '$effectiveCacheMb MB used locally',
                  style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
                ),
              ],
            ),
          ),
          const SizedBox(width: FlumusicSpacing.md),
          OutlinedButton(
            onPressed: canClear ? widget.onClearCache : null,
            child: const Text('Clear Cache'),
          ),
        ],
      ),
    );
  }

  Widget _buildBackgroundSection() {
    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: widget.isPowerSaveMode,
      padding: const EdgeInsets.all(FlumusicSpacing.md),
      child: Row(
        children: <Widget>[
          const Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  'Battery Optimization',
                  style: FlumusicTypography.titleMd,
                ),
                SizedBox(height: FlumusicSpacing.xs),
                Text(
                  'Unrestricted playback in Doze mode',
                  style: FlumusicTypography.bodySm,
                ),
              ],
            ),
          ),
          const SizedBox(width: FlumusicSpacing.md),
          if (widget.isBatteryOptimizationExempt)
            const _StatusBadge(
              label: 'Exempt',
              color: FlumusicColors.success,
            )
          else
            OutlinedButton(
              onPressed: widget.onReviewBatteryOptimization,
              child: const Text('Review'),
            ),
        ],
      ),
    );
  }

  Widget _buildAboutSection() {
    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: widget.isPowerSaveMode,
      child: Column(
        children: <Widget>[
          _SettingsRow(
            title: 'App Version',
            trailing: Text(
              widget.appVersion,
              style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
            ),
          ),
          const Divider(color: FlumusicColors.glassBorder, height: 1.0),
          Material(
            type: MaterialType.transparency,
            child: InkWell(
              onTap: widget.onOpenLicense,
              borderRadius: const BorderRadius.vertical(
                bottom: Radius.circular(FlumusicRadius.lg),
              ),
              child: const _SettingsRow(
                title: 'GPL-3.0 Open Source License',
                subtitle: 'Source code & third-party notices',
                trailing: Icon(
                  Icons.chevron_right_rounded,
                  color: FlumusicColors.onSurfaceVariant,
                  size: 22.0,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _SectionLabel extends StatelessWidget {
  const _SectionLabel({required this.title});

  final String title;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(
        left: FlumusicSpacing.xs,
        bottom: FlumusicSpacing.sm,
      ),
      child: Text(
        title,
        style: FlumusicTypography.labelMd.copyWith(
          color: FlumusicColors.onSurfaceVariant,
        ),
      ),
    );
  }
}

class _SettingsRow extends StatelessWidget {
  const _SettingsRow({
    required this.title,
    this.subtitle,
    this.trailing,
    this.muted = false,
  });

  final String title;
  final String? subtitle;
  final Widget? trailing;
  final bool muted;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(FlumusicSpacing.md),
      child: Row(
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  title,
                  style: FlumusicTypography.titleMd.copyWith(
                    color: muted
                        ? FlumusicColors.muted
                        : FlumusicColors.onSurface,
                  ),
                ),
                if (subtitle != null) ...<Widget>[
                  const SizedBox(height: FlumusicSpacing.xs),
                  Text(
                    subtitle!,
                    style: FlumusicTypography.bodySm,
                  ),
                ],
              ],
            ),
          ),
          if (trailing != null) ...<Widget>[
            const SizedBox(width: FlumusicSpacing.md),
            trailing!,
          ],
        ],
      ),
    );
  }
}

class _StatusBadge extends StatelessWidget {
  const _StatusBadge({
    required this.label,
    required this.color,
  });

  final String label;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.sm + 2.0,
        vertical: FlumusicSpacing.xs,
      ),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.14),
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(
          color: color.withValues(alpha: 0.35),
        ),
      ),
      child: Text(
        label,
        style: FlumusicTypography.labelSm.copyWith(color: color),
      ),
    );
  }
}

class _ComingSoonBadge extends StatelessWidget {
  const _ComingSoonBadge();

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.sm + 2.0,
        vertical: FlumusicSpacing.xs,
      ),
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainer,
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: const Text(
        'Coming soon',
        style: FlumusicTypography.labelSm,
      ),
    );
  }
}

class _AppIconCard extends StatelessWidget {
  const _AppIconCard({
    required this.option,
    required this.isSelected,
    required this.duration,
    required this.onTap,
  });

  final AppIconOption option;
  final bool isSelected;
  final Duration duration;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      selected: isSelected,
      label: option.label,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          onTap: onTap,
          child: AnimatedContainer(
            duration: duration,
            curve: FlumusicMotion.stateChangeCurve,
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.sm,
              vertical: FlumusicSpacing.sm + 4.0,
            ),
            decoration: BoxDecoration(
              color: isSelected
                  ? FlumusicColors.accent.withValues(alpha: 0.14)
                  : FlumusicColors.obsidian.withValues(alpha: 0.45),
              borderRadius: BorderRadius.circular(FlumusicRadius.base),
              border: Border.all(
                color: isSelected
                    ? FlumusicColors.accent
                    : FlumusicColors.glassBorder,
                width: isSelected ? 1.5 : 1.0,
              ),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Stack(
                  clipBehavior: Clip.none,
                  children: <Widget>[
                    SizedBox(
                      width: 56.0,
                      height: 56.0,
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(14.0),
                        child: CustomPaint(
                          painter: _AppIconPreviewPainter(option),
                        ),
                      ),
                    ),
                    if (isSelected)
                      Positioned(
                        top: -4.0,
                        right: -4.0,
                        child: Container(
                          width: 20.0,
                          height: 20.0,
                          decoration: BoxDecoration(
                            color: FlumusicColors.accent,
                            shape: BoxShape.circle,
                            border: Border.all(
                              color: FlumusicColors.obsidian,
                              width: 1.5,
                            ),
                          ),
                          child: const Icon(
                            Icons.check_rounded,
                            size: 13.0,
                            color: FlumusicColors.onPrimary,
                          ),
                        ),
                      ),
                  ],
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                Text(
                  option.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: FlumusicTypography.labelMd.copyWith(
                    color: isSelected
                        ? FlumusicColors.onSurface
                        : FlumusicColors.onSurfaceVariant,
                    fontWeight: isSelected ? FontWeight.w600 : FontWeight.w500,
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

class _AppIconPreviewPainter extends CustomPainter {
  const _AppIconPreviewPainter(this.option);

  final AppIconOption option;

  @override
  void paint(Canvas canvas, Size size) {
    final Rect bounds = Offset.zero & size;
    switch (option) {
      case AppIconOption.vinyl:
        _paintVinyl(canvas, bounds, size);
      case AppIconOption.cassette:
        _paintCassette(canvas, bounds, size);
      case AppIconOption.banana:
        _paintBanana(canvas, bounds, size);
    }
  }

  void _paintVinyl(Canvas canvas, Rect bounds, Size size) {
    canvas.drawRect(
      bounds,
      Paint()
        ..shader = const LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: <Color>[Color(0xFF1F1014), Color(0xFF0A090B)],
        ).createShader(bounds),
    );
    final Offset center = size.center(Offset.zero);
    final double discRadius = size.width * 0.39;

    // Crimson ambient glow
    canvas.drawCircle(
      center,
      discRadius * 1.12,
      Paint()
        ..color = const Color(0x55E11D48)
        ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 8.0),
    );
    // Vinyl body
    canvas.drawCircle(center, discRadius, Paint()..color = const Color(0xFF141418));
    // Grooves
    final Paint groovePaint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 0.8
      ..color = const Color(0x33FFFFFF);
    canvas.drawCircle(center, discRadius * 0.82, groovePaint);
    canvas.drawCircle(center, discRadius * 0.68, groovePaint);
    canvas.drawCircle(center, discRadius * 0.54, groovePaint);
    // Subtle sheen arc
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: discRadius * 0.74),
      -2.2,
      0.9,
      false,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.6
        ..strokeCap = StrokeCap.round
        ..color = const Color(0x28FFFFFF),
    );
    // Crimson center label
    canvas.drawCircle(
      center,
      discRadius * 0.38,
      Paint()
        ..shader = const RadialGradient(
          colors: <Color>[Color(0xFFFF3B6B), Color(0xFF9F1239)],
        ).createShader(Rect.fromCircle(center: center, radius: discRadius * 0.38)),
    );
    // Spindle hole
    canvas.drawCircle(
      center,
      discRadius * 0.1,
      Paint()..color = const Color(0xFF0A090B),
    );
  }

  void _paintCassette(Canvas canvas, Rect bounds, Size size) {
    canvas.drawRect(
      bounds,
      Paint()
        ..shader = const LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: <Color>[Color(0xFF2B213A), Color(0xFF111019)],
        ).createShader(bounds),
    );
    final RRect shell = RRect.fromRectAndRadius(
      Rect.fromCenter(
        center: size.center(Offset.zero),
        width: size.width * 0.78,
        height: size.height * 0.54,
      ),
      const Radius.circular(5.0),
    );
    canvas.drawRRect(shell, Paint()..color = const Color(0xFF252432));
    canvas.drawRRect(
      shell,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.1
        ..color = const Color(0x44FFFFFF),
    );
    // Label band
    final RRect labelRect = RRect.fromRectAndRadius(
      Rect.fromLTWH(
        shell.left + 3.5,
        shell.top + 3.5,
        shell.width - 7.0,
        shell.height * 0.58,
      ),
      const Radius.circular(2.5),
    );
    canvas.drawRRect(labelRect, Paint()..color = const Color(0xFFF3ECE2));
    // Retro accent stripes
    canvas.drawRect(
      Rect.fromLTWH(
        labelRect.left,
        labelRect.top + 2.0,
        labelRect.width,
        3.0,
      ),
      Paint()..color = const Color(0xFFFF6B35),
    );
    canvas.drawRect(
      Rect.fromLTWH(
        labelRect.left,
        labelRect.top + 5.0,
        labelRect.width,
        2.0,
      ),
      Paint()..color = const Color(0xFFF7C548),
    );
    // Tape window
    final RRect window = RRect.fromRectAndRadius(
      Rect.fromCenter(
        center: Offset(size.width * 0.5, labelRect.top + labelRect.height * 0.68),
        width: labelRect.width * 0.68,
        height: labelRect.height * 0.42,
      ),
      const Radius.circular(2.0),
    );
    canvas.drawRRect(window, Paint()..color = const Color(0xFF15141B));
    // Reels
    final Offset leftReel = Offset(window.left + window.width * 0.25, window.center.dy);
    final Offset rightReel = Offset(window.right - window.width * 0.25, window.center.dy);
    final Paint reelPaint = Paint()..color = const Color(0xFFF3ECE2);
    final Paint holePaint = Paint()..color = const Color(0xFF15141B);
    canvas.drawCircle(leftReel, 3.0, reelPaint);
    canvas.drawCircle(leftReel, 1.4, holePaint);
    canvas.drawCircle(rightReel, 3.0, reelPaint);
    canvas.drawCircle(rightReel, 1.4, holePaint);
    // Bottom trapezoid ridge
    final Path bridge = Path()
      ..moveTo(shell.left + 8.0, shell.bottom)
      ..lineTo(shell.left + 11.0, shell.bottom - 5.5)
      ..lineTo(shell.right - 11.0, shell.bottom - 5.5)
      ..lineTo(shell.right - 8.0, shell.bottom)
      ..close();
    canvas.drawPath(bridge, Paint()..color = const Color(0xFF181722));
  }

  void _paintBanana(Canvas canvas, Rect bounds, Size size) {
    canvas.drawRect(
      bounds,
      Paint()
        ..shader = const LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: <Color>[Color(0xFF2B2410), Color(0xFF12100B)],
        ).createShader(bounds),
    );
    // Soft pop-art yellow glow
    canvas.drawCircle(
      size.center(Offset.zero),
      size.width * 0.34,
      Paint()
        ..color = const Color(0x44FACC15)
        ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 8.0),
    );
    final double w = size.width;
    final double h = size.height;
    // Crescent banana silhouette
    final Path banana = Path()
      ..moveTo(w * 0.24, h * 0.72)
      ..quadraticBezierTo(w * 0.54, h * 0.88, w * 0.77, h * 0.44)
      ..quadraticBezierTo(w * 0.80, h * 0.32, w * 0.74, h * 0.21)
      ..lineTo(w * 0.67, h * 0.24)
      ..quadraticBezierTo(w * 0.67, h * 0.35, w * 0.62, h * 0.44)
      ..quadraticBezierTo(w * 0.47, h * 0.69, w * 0.24, h * 0.66)
      ..close();
    canvas.drawPath(
      banana,
      Paint()
        ..shader = const LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomLeft,
          colors: <Color>[Color(0xFFFFEA55), Color(0xFFF5B700)],
        ).createShader(bounds),
    );
    // Subtle dark highlight edge
    final Path outline = Path()
      ..moveTo(w * 0.28, h * 0.69)
      ..quadraticBezierTo(w * 0.52, h * 0.76, w * 0.70, h * 0.40);
    canvas.drawPath(
      outline,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.4
        ..strokeCap = StrokeCap.round
        ..color = const Color(0x5592400E),
    );
    // Stem tip
    canvas.drawCircle(
      Offset(w * 0.72, h * 0.21),
      2.6,
      Paint()..color = const Color(0xFF5C4018),
    );
    // Bottom tip
    canvas.drawCircle(
      Offset(w * 0.23, h * 0.69),
      2.0,
      Paint()..color = const Color(0xFF5C4018),
    );
  }

  @override
  bool shouldRepaint(covariant _AppIconPreviewPainter oldDelegate) =>
      oldDelegate.option != option;
}
