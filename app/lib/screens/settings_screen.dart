// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/artwork_image.dart';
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
  vinyl('vinyl', 'Vinilo', 'assets/icons/ic_launcher_vinyl.png'),
  cassette('cassette', 'Casete', 'assets/icons/ic_launcher_cassette.png'),
  banana('banana', 'Banana', 'assets/icons/ic_launcher_banana.png');

  const AppIconOption(this.iconKey, this.label, this.previewAssetPath);

  final String iconKey;
  final String label;
  final String previewAssetPath;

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
    this.initialVisualStyle = FlumusicVisualStyle.ultra,
    this.initialDynamicLyricsBackground = true,
    this.initialGlassTintLevel = kDefaultGlassTintLevel,
    this.initialScrollLongText = true,
    this.initialCountryCode = kDefaultRecommendationCountryCode,
    this.youtubeAuthStatus = const YouTubeAuthStatus(
      signedIn: false,
      hasSapisid: false,
      cookieCount: 0,
    ),
    this.isUpdatingYouTubeAuth = false,
    this.cacheSizeMb = 0,
    this.allowClearWhenZero = false,
    this.isBatteryOptimizationExempt = true,
    this.appVersion = 'v0.2.0',
    this.lyricsAppearanceSubtitle,
    this.errorTitle = 'Settings unavailable',
    this.errorMessage =
        'Could not read cache or system battery status. Please retry.',
    this.errorCode,
    this.onQualityChanged,
    this.onAppIconChanged,
    this.onVisualStyleChanged,
    this.onGlassTintLevelChanged,
    this.onScrollLongTextChanged,
    this.onCountryCodeChanged,
    this.onDynamicLyricsBackgroundChanged,
    this.onSaveYouTubeAuthCookies,
    this.onClearYouTubeAuthCookies,
    this.onOpenLyricsAppearance,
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
  final FlumusicVisualStyle initialVisualStyle;
  final bool initialDynamicLyricsBackground;
  final double initialGlassTintLevel;
  final bool initialScrollLongText;
  final String initialCountryCode;
  final YouTubeAuthStatus youtubeAuthStatus;
  final bool isUpdatingYouTubeAuth;
  final int cacheSizeMb;
  final bool allowClearWhenZero;
  final bool isBatteryOptimizationExempt;
  final String appVersion;
  final String? lyricsAppearanceSubtitle;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final ValueChanged<StreamingQualityOption>? onQualityChanged;
  final ValueChanged<AppIconOption>? onAppIconChanged;
  final ValueChanged<FlumusicVisualStyle>? onVisualStyleChanged;
  final ValueChanged<double>? onGlassTintLevelChanged;
  final ValueChanged<bool>? onScrollLongTextChanged;
  final ValueChanged<String>? onCountryCodeChanged;
  final ValueChanged<bool>? onDynamicLyricsBackgroundChanged;
  final Future<YouTubeAuthStatus> Function(String rawCookies)?
      onSaveYouTubeAuthCookies;
  final Future<YouTubeAuthStatus> Function()? onClearYouTubeAuthCookies;
  final VoidCallback? onOpenLyricsAppearance;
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
  late FlumusicVisualStyle _selectedVisualStyle;
  late bool _dynamicLyricsBackground;
  late double _glassTintLevel;
  late bool _scrollLongText;
  late String _countryCode;
  late YouTubeAuthStatus _youtubeAuthStatus;
  bool _isSavingYouTubeAuth = false;

  @override
  void initState() {
    super.initState();
    _selectedQuality = widget.initialQuality;
    _selectedAppIcon = widget.initialAppIcon;
    _selectedVisualStyle = widget.initialVisualStyle;
    _dynamicLyricsBackground = widget.initialDynamicLyricsBackground;
    _glassTintLevel = widget.initialGlassTintLevel.clamp(0.0, 1.0);
    _scrollLongText = widget.initialScrollLongText;
    _countryCode = normalizeRecommendationCountryCode(widget.initialCountryCode);
    _youtubeAuthStatus = widget.youtubeAuthStatus;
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
    if (oldWidget.initialVisualStyle != widget.initialVisualStyle) {
      _selectedVisualStyle = widget.initialVisualStyle;
    }
    if (oldWidget.initialDynamicLyricsBackground !=
        widget.initialDynamicLyricsBackground) {
      _dynamicLyricsBackground = widget.initialDynamicLyricsBackground;
    }
    if ((oldWidget.initialGlassTintLevel - widget.initialGlassTintLevel).abs() >=
        0.001) {
      _glassTintLevel = widget.initialGlassTintLevel.clamp(0.0, 1.0);
    }
    if (oldWidget.initialScrollLongText != widget.initialScrollLongText) {
      _scrollLongText = widget.initialScrollLongText;
    }
    if (oldWidget.initialCountryCode != widget.initialCountryCode) {
      _countryCode =
          normalizeRecommendationCountryCode(widget.initialCountryCode);
    }
    if (oldWidget.youtubeAuthStatus != widget.youtubeAuthStatus) {
      _youtubeAuthStatus = widget.youtubeAuthStatus;
    }
  }

  void _updateGlassTintLevel(double level) {
    final double clamped = level.clamp(0.0, 1.0);
    setState(() {
      _glassTintLevel = clamped;
    });
    widget.onGlassTintLevelChanged?.call(clamped);
  }

  void _toggleScrollLongText(bool enabled) {
    setState(() {
      _scrollLongText = enabled;
    });
    widget.onScrollLongTextChanged?.call(enabled);
  }

  void _selectCountryCode(String code) {
    final String normalized = normalizeRecommendationCountryCode(code);
    if (_countryCode == normalized) return;
    setState(() {
      _countryCode = normalized;
    });
    widget.onCountryCodeChanged?.call(normalized);
  }

  void _selectVisualStyle(FlumusicVisualStyle style) {
    if (_selectedVisualStyle == style &&
        widget.state != FlumusicViewState.empty) {
      return;
    }
    setState(() {
      _selectedVisualStyle = style;
    });
    widget.onVisualStyleChanged?.call(style);
  }

  void _selectDynamicLyricsBackground(bool enabled) {
    if (_dynamicLyricsBackground == enabled &&
        widget.state != FlumusicViewState.empty) {
      return;
    }
    setState(() {
      _dynamicLyricsBackground = enabled;
    });
    widget.onDynamicLyricsBackgroundChanged?.call(enabled);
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
    return FlumusicVisualStyleScope(
      style: _selectedVisualStyle,
      glassTintLevel: _glassTintLevel,
      scrollLongText: _scrollLongText,
      child: Scaffold(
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
            FlumusicSpacing.xl + 16.0,
          ),
          children: <Widget>[
            const _SectionLabel(title: 'Apariencia'),
            _buildAppearanceSection(context, _selectedAppIcon),
            const SizedBox(height: FlumusicSpacing.lg + 4.0),
            const _SectionLabel(title: 'Letras'),
            _buildLyricsSection(context),
            const SizedBox(height: FlumusicSpacing.lg + 4.0),
            const _SectionLabel(title: 'Reproducción y Audio'),
            _buildAudioSection(context, effectiveQuality),
            const SizedBox(height: FlumusicSpacing.sm + 2.0),
            _buildSourcesSection(),
            const SizedBox(height: FlumusicSpacing.sm + 2.0),
            _buildStorageSection(effectiveCacheMb),
            const SizedBox(height: FlumusicSpacing.sm + 2.0),
            _buildBackgroundSection(),
            const SizedBox(height: FlumusicSpacing.lg + 4.0),
            const _SectionLabel(title: 'Cuenta y Región'),
            _buildYouTubeAccountSection(context),
            const SizedBox(height: FlumusicSpacing.sm + 2.0),
            _buildRegionSection(),
            const SizedBox(height: FlumusicSpacing.lg + 4.0),
            const _SectionLabel(title: 'Acerca de'),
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

    return _SettingsCard(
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

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _SettingsCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              const Text(
                'Estilo visual',
                style: FlumusicTypography.titleMd,
              ),
              const SizedBox(height: FlumusicSpacing.xs),
              const Text(
                'Ajusta el nivel de cristal según la potencia y batería del dispositivo',
                style: FlumusicTypography.bodySm,
              ),
              const SizedBox(height: FlumusicSpacing.sm + 4.0),
              _VisualStyleOptionList(
                duration: duration,
                selectedValue: _selectedVisualStyle,
                onSelected: _selectVisualStyle,
              ),
            ],
          ),
        ),
        if (_selectedVisualStyle != FlumusicVisualStyle.darkSolid) ...<Widget>[
          const SizedBox(height: FlumusicSpacing.sm + 2.0),
          _SettingsCard(
            key: const ValueKey<String>('settings_glass_tint_section'),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    const Expanded(
                      child: Text(
                        'Aspecto del cristal',
                        style: FlumusicTypography.titleMd,
                      ),
                    ),
                    Text(
                      _glassTintLevel <= 0.25
                          ? 'Clear'
                          : _glassTintLevel >= 0.75
                              ? 'Tinted'
                              : 'Equilibrado',
                      style: FlumusicTypography.labelSm.copyWith(
                        color: FlumusicColors.accent,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 2.0),
                const Text(
                  'Desliza entre cristal nítido y tinte más denso para el MiniPlayer y el dock',
                  style: FlumusicTypography.bodySm,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                SliderTheme(
                  data: SliderTheme.of(context).copyWith(
                    activeTrackColor: FlumusicColors.accent,
                    inactiveTrackColor: Colors.white.withValues(alpha: 0.14),
                    thumbColor: FlumusicColors.onSurface,
                    overlayColor: FlumusicColors.accent.withValues(alpha: 0.16),
                    trackHeight: 3.0,
                  ),
                  child: Slider(
                    key: const ValueKey<String>('settings_glass_tint_slider'),
                    value: _glassTintLevel,
                    min: 0.0,
                    max: 1.0,
                    onChanged: _updateGlassTintLevel,
                  ),
                ),
                Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: <Widget>[
                    Text(
                      'Clear',
                      style: FlumusicTypography.labelSm.copyWith(
                        color: FlumusicColors.onSurfaceVariant,
                      ),
                    ),
                    Text(
                      'Tinted',
                      style: FlumusicTypography.labelSm.copyWith(
                        color: FlumusicColors.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ],
        const SizedBox(height: FlumusicSpacing.sm + 2.0),
        _SettingsCard(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.md,
            vertical: FlumusicSpacing.sm + 2.0,
          ),
          child: Row(
            children: <Widget>[
              const Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      'Desplazar texto largo',
                      style: FlumusicTypography.titleMd,
                    ),
                    SizedBox(height: 2.0),
                    Text(
                      'Desplaza suavemente títulos largos en MiniPlayer y Now Playing',
                      style: FlumusicTypography.bodySm,
                    ),
                  ],
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              Switch.adaptive(
                key: const ValueKey<String>('settings_scroll_long_text_switch'),
                value: _scrollLongText,
                activeThumbColor: FlumusicColors.onSurface,
                activeTrackColor: FlumusicColors.accent,
                onChanged: _toggleScrollLongText,
              ),
            ],
          ),
        ),
        const SizedBox(height: FlumusicSpacing.sm + 2.0),
        _SettingsCard(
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
        ),
      ],
    );
  }

  Widget _buildLyricsSection(BuildContext context) {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final Duration duration = (widget.isPowerSaveMode || disableAnimations)
        ? Duration.zero
        : FlumusicMotion.stateChange;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _SettingsCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              const Text(
                'Fondo de letras',
                style: FlumusicTypography.titleMd,
              ),
              const SizedBox(height: FlumusicSpacing.xs),
              Text(
                _dynamicLyricsBackground
                    ? 'Capas ligeras de portada rotando suavemente'
                    : 'Degradado ambiental estático',
                style: FlumusicTypography.bodySm,
              ),
              const SizedBox(height: FlumusicSpacing.md),
              _SegmentedToggleBar<bool>(
                duration: duration,
                selectedValue: _dynamicLyricsBackground,
                options: const <({
                  bool value,
                  String label,
                  Key key,
                })>[
                  (
                    value: true,
                    label: 'Dinámico',
                    key: ValueKey<String>('settings_lyrics_bg_dynamic'),
                  ),
                  (
                    value: false,
                    label: 'Estático',
                    key: ValueKey<String>('settings_lyrics_bg_static'),
                  ),
                ],
                onSelected: _selectDynamicLyricsBackground,
              ),
            ],
          ),
        ),
        const SizedBox(height: FlumusicSpacing.sm + 2.0),
        _SettingsCard(
          padding: EdgeInsets.zero,
          child: Material(
            type: MaterialType.transparency,
            child: InkWell(
              onTap: widget.onOpenLyricsAppearance,
              borderRadius: BorderRadius.circular(FlumusicRadius.lg),
              child: _SettingsRow(
                title: 'Apariencia de letras',
                subtitle: widget.lyricsAppearanceSubtitle ??
                    'Offset 0 ms · Fuente predeterminada',
                trailing: const Icon(
                  Icons.chevron_right_rounded,
                  color: FlumusicColors.onSurfaceVariant,
                  size: 22.0,
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildRegionSection() {
    return _SettingsCard(
      key: const ValueKey<String>('settings_region_section'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          const Text(
            'País para recomendaciones',
            style: FlumusicTypography.titleMd,
          ),
          const SizedBox(height: FlumusicSpacing.xs),
          const Text(
            'Define los rankings y tendencias mostrados en Home',
            style: FlumusicTypography.bodySm,
          ),
          const SizedBox(height: FlumusicSpacing.md),
          Wrap(
            spacing: FlumusicSpacing.sm,
            runSpacing: FlumusicSpacing.sm,
            children: kFlumusicRecommendationRegions.map((region) {
              final bool isSelected = region.code == _countryCode;
              final BorderRadius radius =
                  BorderRadius.circular(FlumusicRadius.full);
              return Material(
                type: MaterialType.transparency,
                child: InkWell(
                  key: ValueKey<String>('settings_region_${region.code}'),
                  borderRadius: radius,
                  onTap: () => _selectCountryCode(region.code),
                  child: AnimatedContainer(
                    duration: FlumusicMotion.stateChange,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12.0,
                      vertical: 7.0,
                    ),
                    decoration: BoxDecoration(
                      color: isSelected
                          ? FlumusicColors.accent.withValues(alpha: 0.20)
                          : FlumusicColors.obsidian.withValues(alpha: 0.45),
                      borderRadius: radius,
                    ),
                    child: Text(
                      '${region.label} (${region.code})',
                      style: FlumusicTypography.labelSm.copyWith(
                        color: isSelected
                            ? FlumusicColors.onSurface
                            : FlumusicColors.onSurfaceVariant,
                        fontWeight:
                            isSelected ? FontWeight.w600 : FontWeight.w500,
                      ),
                    ),
                  ),
                ),
              );
            }).toList(growable: false),
          ),
        ],
      ),
    );
  }

  Future<void> _openYouTubeCookieDialog(BuildContext context) async {
    final YouTubeAuthStatus? updated = await showDialog<YouTubeAuthStatus>(
      context: context,
      builder: (BuildContext dialogContext) => _YouTubeCookieDialog(
        onSave: widget.onSaveYouTubeAuthCookies,
      ),
    );
    if (updated != null && mounted) {
      setState(() {
        _youtubeAuthStatus = updated;
      });
    }
  }

  Future<void> _handleYouTubeSignOut() async {
    if (_isSavingYouTubeAuth) return;
    setState(() {
      _isSavingYouTubeAuth = true;
    });
    try {
      final YouTubeAuthStatus updated =
          widget.onClearYouTubeAuthCookies != null
              ? await widget.onClearYouTubeAuthCookies!()
              : const YouTubeAuthStatus(
                  signedIn: false,
                  hasSapisid: false,
                  cookieCount: 0,
                );
      if (mounted) {
        setState(() {
          _youtubeAuthStatus = updated;
        });
      }
    } finally {
      if (mounted) {
        setState(() {
          _isSavingYouTubeAuth = false;
        });
      }
    }
  }

  Widget _buildYouTubeAccountSection(BuildContext context) {
    final bool signedIn = _youtubeAuthStatus.signedIn;
    final bool busy = _isSavingYouTubeAuth || widget.isUpdatingYouTubeAuth;

    return _SettingsCard(
      key: const ValueKey<String>('settings_ytm_auth_section'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      signedIn ? 'Sesión conectada' : 'Modo anónimo',
                      style: FlumusicTypography.titleMd,
                    ),
                    const SizedBox(height: 2.0),
                    Text(
                      signedIn
                          ? 'Feed personalizado y playlists activos (${_youtubeAuthStatus.cookieCount} cookies · SAPISIDHASH)'
                          : 'Opcional: importa cookies de YouTube Music para feed personalizado y tus playlists.',
                      style: FlumusicTypography.bodySm,
                    ),
                  ],
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              _StatusBadge(
                label: signedIn ? 'Activa' : 'Opcional',
                color: signedIn ? FlumusicColors.success : FlumusicColors.muted,
              ),
            ],
          ),
          const SizedBox(height: FlumusicSpacing.md),
          Wrap(
            spacing: FlumusicSpacing.sm,
            runSpacing: FlumusicSpacing.sm,
            children: <Widget>[
              OutlinedButton.icon(
                key: const ValueKey<String>('settings_ytm_connect_button'),
                onPressed: busy ? null : () => _openYouTubeCookieDialog(context),
                icon: const Icon(Icons.key_rounded, size: 18.0),
                label: Text(
                  signedIn ? 'Actualizar cookies' : 'Conectar cookies',
                ),
              ),
              if (signedIn)
                TextButton.icon(
                  key: const ValueKey<String>('settings_ytm_sign_out_button'),
                  onPressed: busy ? null : _handleYouTubeSignOut,
                  icon: const Icon(
                    Icons.logout_rounded,
                    size: 18.0,
                    color: FlumusicColors.error,
                  ),
                  label: Text(
                    'Cerrar sesión',
                    style: FlumusicTypography.labelMd.copyWith(
                      color: FlumusicColors.error,
                    ),
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildSourcesSection() {
    return const _SettingsCard(
      padding: EdgeInsets.zero,
      child: Column(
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
    return _SettingsCard(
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
    return _SettingsCard(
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
    const List<String> lyricsProviders = <String>[
      'BetterLyrics',
      'lrc.red',
      'LyricsPlus',
      'LRCLIB',
      'NetEase',
      'KuGou',
    ];
    const List<String> coreTechnologies = <String>[
      'Flutter',
      'Rust',
      'Android Media3 / ExoPlayer',
      'SQLite',
      'dickwu/apple-design-skill (MIT)',
      'Kyant0/AndroidLiquidGlass (Apache-2.0)',
      'Clash-Projects/LastWave-Native (GPL-3.0)',
      'ybouane/liquidglass (MIT)',
    ];

    return _SettingsCard(
      padding: EdgeInsets.zero,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _SettingsRow(
            title: 'Versión',
            trailing: Text(
              widget.appVersion,
              style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
            ),
          ),
          const Divider(color: FlumusicColors.glassBorder, height: 1.0),
          Padding(
            padding: const EdgeInsets.all(FlumusicSpacing.md),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                const Text(
                  'Agradecimientos y créditos',
                  style: FlumusicTypography.titleMd,
                ),
                const SizedBox(height: FlumusicSpacing.xs),
                const Text(
                  'Gracias a los proyectos abiertos y catálogos que hacen posible Flumusic.',
                  style: FlumusicTypography.bodySm,
                ),
                const SizedBox(height: FlumusicSpacing.md),
                _CreditsGroup(
                  label: 'Proveedores de letras',
                  items: lyricsProviders,
                ),
                const SizedBox(height: FlumusicSpacing.md),
                _CreditsGroup(
                  label: 'Tecnologías base',
                  items: coreTechnologies,
                ),
              ],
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
                subtitle: 'Código fuente y avisos de terceros',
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

class _CreditsGroup extends StatelessWidget {
  const _CreditsGroup({
    required this.label,
    required this.items,
  });

  final String label;
  final List<String> items;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(
          label,
          style: FlumusicTypography.labelSm.copyWith(
            color: FlumusicColors.muted,
          ),
        ),
        const SizedBox(height: FlumusicSpacing.sm),
        Wrap(
          spacing: FlumusicSpacing.xs + 2.0,
          runSpacing: FlumusicSpacing.xs + 2.0,
          children: items
              .map(
                (String item) => Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10.0,
                    vertical: 5.0,
                  ),
                  decoration: BoxDecoration(
                    color: FlumusicColors.obsidian.withValues(alpha: 0.45),
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    border: Border.all(color: FlumusicColors.glassBorder),
                  ),
                  child: Text(
                    item,
                    style: FlumusicTypography.labelSm.copyWith(
                      color: FlumusicColors.onSurfaceVariant,
                      fontSize: 11.5,
                    ),
                  ),
                ),
              )
              .toList(growable: false),
        ),
      ],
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
    final double dpr = MediaQuery.maybeDevicePixelRatioOf(context) ?? 2.0;
    final int? iconCachePx = computeImageCacheExtent(56.0, dpr, maxExtent: 512);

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
                        child: ColoredBox(
                          color: const Color(0xFFF4F1EA),
                          child: Image.asset(
                            option.previewAssetPath,
                            width: 56.0,
                            height: 56.0,
                            cacheWidth: iconCachePx,
                            cacheHeight: iconCachePx,
                            fit: BoxFit.cover,
                            filterQuality: FilterQuality.medium,
                            errorBuilder: (
                              BuildContext context,
                              Object error,
                              StackTrace? stackTrace,
                            ) {
                              return const Center(
                                child: Icon(
                                  Icons.music_note_rounded,
                                  size: 26.0,
                                  color: Color(0xFF161513),
                                ),
                              );
                            },
                          ),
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

class _SettingsCard extends StatelessWidget {
  const _SettingsCard({
    super.key,
    required this.child,
    this.padding = const EdgeInsets.all(FlumusicSpacing.md),
  });

  final Widget child;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow.withValues(alpha: 0.72),
        borderRadius: BorderRadius.circular(FlumusicRadius.lg),
      ),
      child: Padding(
        padding: padding,
        child: child,
      ),
    );
  }
}

class _YouTubeCookieDialog extends StatefulWidget {
  const _YouTubeCookieDialog({this.onSave});

  final Future<YouTubeAuthStatus> Function(String rawCookies)? onSave;

  @override
  State<_YouTubeCookieDialog> createState() => _YouTubeCookieDialogState();
}

class _YouTubeCookieDialogState extends State<_YouTubeCookieDialog> {
  final TextEditingController _cookieController = TextEditingController();
  String? _inlineError;
  bool _saving = false;

  @override
  void dispose() {
    _cookieController.clear();
    _cookieController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final String raw = _cookieController.text.trim();
    if (raw.isEmpty) {
      setState(() {
        _inlineError = 'Pega las cookies antes de guardar.';
      });
      return;
    }
    setState(() {
      _saving = true;
      _inlineError = null;
    });
    try {
      final YouTubeAuthStatus updated = widget.onSave != null
          ? await widget.onSave!(raw)
          : const YouTubeAuthStatus(
              signedIn: true,
              hasSapisid: true,
              cookieCount: 1,
            );
      _cookieController.clear();
      if (mounted) {
        Navigator.of(context).pop(updated);
      }
    } catch (_) {
      if (mounted) {
        setState(() {
          _saving = false;
          _inlineError =
              'Cookies inválidas o sin SAPISID / __Secure-3PAPISID.';
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      key: const ValueKey<String>('settings_ytm_cookie_dialog'),
      backgroundColor: FlumusicColors.surfaceContainer,
      title: const Text('Cookies de YouTube Music'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            const Text(
              'Pega el encabezado Cookie o el texto cookies.txt de music.youtube.com (debe incluir __Secure-3PAPISID o SAPISID). Se guarda solo en almacenamiento privado y nunca se registra en logs.',
              style: FlumusicTypography.bodySm,
            ),
            const SizedBox(height: FlumusicSpacing.md),
            TextField(
              key: const ValueKey<String>('settings_ytm_cookie_input'),
              controller: _cookieController,
              minLines: 3,
              maxLines: 5,
              autocorrect: false,
              enableSuggestions: false,
              decoration: const InputDecoration(
                hintText: '__Secure-3PAPISID=...; SAPISID=...; SID=...',
                border: OutlineInputBorder(),
              ),
            ),
            if (_inlineError != null) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.sm),
              Text(
                _inlineError!,
                style: FlumusicTypography.bodySm.copyWith(
                  color: FlumusicColors.error,
                ),
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: _saving ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancelar'),
        ),
        FilledButton(
          key: const ValueKey<String>('settings_ytm_cookie_save_button'),
          onPressed: _saving ? null : _submit,
          child: Text(_saving ? 'Guardando…' : 'Guardar'),
        ),
      ],
    );
  }
}

class _VisualStyleOptionList extends StatelessWidget {
  const _VisualStyleOptionList({
    required this.duration,
    required this.selectedValue,
    required this.onSelected,
  });

  final Duration duration;
  final FlumusicVisualStyle selectedValue;
  final ValueChanged<FlumusicVisualStyle> onSelected;

  static const List<({
    FlumusicVisualStyle value,
    String title,
    String subtitle,
    Key key,
  })> _options = <({
    FlumusicVisualStyle value,
    String title,
    String subtitle,
    Key key,
  })>[
    (
      value: FlumusicVisualStyle.ultra,
      title: 'Ultra · Liquid Glass',
      subtitle: 'Cristal real con bisel direccional 45° y desenfoque selectivo',
      key: ValueKey<String>('settings_visual_style_ultra'),
    ),
    (
      value: FlumusicVisualStyle.standard,
      title: 'Estándar · Blur ligero',
      subtitle: 'Blur ligero solo en MiniPlayer y barra inferior',
      key: ValueKey<String>('settings_visual_style_standard'),
    ),
    (
      value: FlumusicVisualStyle.darkSolid,
      title: 'Sólido oscuro · Bajo consumo',
      subtitle: 'Superficies opacas de alto contraste sin desenfoque',
      key: ValueKey<String>('settings_visual_style_dark_solid'),
    ),
  ];

  @override
  Widget build(BuildContext context) {
    return Column(
      children: <Widget>[
        for (int i = 0; i < _options.length; i++) ...<Widget>[
          if (i > 0) const SizedBox(height: FlumusicSpacing.xs + 2.0),
          _buildOption(_options[i]),
        ],
      ],
    );
  }

  Widget _buildOption(
    ({
      FlumusicVisualStyle value,
      String title,
      String subtitle,
      Key key,
    }) option,
  ) {
    final bool isSelected = option.value == selectedValue;
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.base);
    return Semantics(
      button: true,
      selected: isSelected,
      label: option.title,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          key: option.key,
          borderRadius: radius,
          onTap: () => onSelected(option.value),
          child: AnimatedContainer(
            duration: duration,
            curve: FlumusicMotion.stateChangeCurve,
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.sm + 4.0,
              vertical: FlumusicSpacing.sm + 2.0,
            ),
            decoration: BoxDecoration(
              color: isSelected
                  ? FlumusicColors.primary.withValues(alpha: 0.12)
                  : FlumusicColors.obsidian.withValues(alpha: 0.32),
              borderRadius: radius,
              border: Border.all(
                color: isSelected
                    ? FlumusicColors.primary.withValues(alpha: 0.36)
                    : FlumusicColors.glassBorder.withValues(alpha: 0.08),
                width: isSelected ? 1.0 : 0.5,
              ),
            ),
            child: Row(
              children: <Widget>[
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        option.title,
                        style: FlumusicTypography.labelMd.copyWith(
                          color: isSelected
                              ? FlumusicColors.onSurface
                              : FlumusicColors.onSurface.withValues(alpha: 0.88),
                          fontWeight:
                              isSelected ? FontWeight.w600 : FontWeight.w500,
                        ),
                      ),
                      const SizedBox(height: 2.0),
                      Text(
                        option.subtitle,
                        style: FlumusicTypography.bodySm.copyWith(
                          fontSize: 12.0,
                          color: FlumusicColors.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: FlumusicSpacing.sm),
                Icon(
                  isSelected
                      ? Icons.check_circle_rounded
                      : Icons.radio_button_unchecked_rounded,
                  size: 20.0,
                  color: isSelected
                      ? FlumusicColors.primary
                      : FlumusicColors.muted,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _SegmentedToggleBar<T> extends StatelessWidget {
  const _SegmentedToggleBar({
    required this.duration,
    required this.selectedValue,
    required this.options,
    required this.onSelected,
  });

  final Duration duration;
  final T selectedValue;
  final List<({T value, String label, Key key})> options;
  final ValueChanged<T> onSelected;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(FlumusicSpacing.xs),
      decoration: BoxDecoration(
        color: FlumusicColors.obsidian.withValues(alpha: 0.45),
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(
          color: FlumusicColors.glassBorder,
          width: 0.75,
        ),
      ),
      child: Row(
        children: options.map((({T value, String label, Key key}) option) {
          final bool isSelected = option.value == selectedValue;
          return Expanded(
            child: Semantics(
              button: true,
              selected: isSelected,
              label: option.label,
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(
                  key: option.key,
                  borderRadius: BorderRadius.circular(FlumusicRadius.full),
                  onTap: () => onSelected(option.value),
                  child: AnimatedContainer(
                    duration: duration,
                    curve: FlumusicMotion.stateChangeCurve,
                    padding: const EdgeInsets.symmetric(
                      vertical: FlumusicSpacing.sm + 2.0,
                      horizontal: FlumusicSpacing.xs,
                    ),
                    decoration: BoxDecoration(
                      color: isSelected
                          ? FlumusicColors.primary
                          : const Color(0x00000000),
                      borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    ),
                    alignment: Alignment.center,
                    child: Text(
                      option.label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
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
        }).toList(growable: false),
      ),
    );
  }
}
