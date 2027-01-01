import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart'
    show Clipboard, ClipboardData, SystemUiOverlayStyle;

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/artwork_image.dart';
import '../widgets/glass_surface.dart';
import '../widgets/liquid_glass_tuner.dart';
import '../widgets/lyrics_sources_sheet.dart';
import '../widgets/state_views.dart';

/// Audio streaming quality presets kept for backwards-compatible callers.
enum StreamingQualityOption {
  low,
  balanced,
  high,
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

const List<int> _kStorageLimitOptionsMb = <int>[256, 512, 1024, 2048, 4096];

/// Native inset-grouped application settings screen (`SCR-07`).
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.isPowerSaveMode = false,
    this.ambientColor,
    this.initialQuality = StreamingQualityOption.high,
    this.initialAppPreferences,
    this.storageStats,
    this.audioCacheUsedBytes = 0,
    this.downloadedTrackCount = 0,
    this.initialAppIcon = AppIconOption.vinyl,
    this.initialVisualStyle = FlumusicVisualStyle.normal,
    this.initialThemeMode = AppThemeMode.dark,
    this.initialDynamicAccentFromArtwork = false,
    this.initialAccentColorArgb = kDefaultAccentColorArgb,
    this.initialPlayerBackgroundStyle,
    this.initialDynamicLyricsBackground = false,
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
    this.appVersion = 'v0.3.1',
    this.lyricsAppearanceSubtitle,
    this.errorTitle = 'Ajustes no disponibles',
    this.errorMessage =
        'No se pudo leer el estado de almacenamiento o sistema. Intenta nuevamente.',
    this.errorCode,
    this.onQualityChanged,
    this.onAppPreferencesChanged,
    this.onAppIconChanged,
    this.onVisualStyleChanged,
    this.onThemeModeChanged,
    this.onDynamicAccentChanged,
    this.onAccentColorChanged,
    this.onPlayerBackgroundStyleChanged,
    this.onGlassTintLevelChanged,
    this.onScrollLongTextChanged,
    this.onCountryCodeChanged,
    this.onDynamicLyricsBackgroundChanged,
    this.onSaveYouTubeAuthCookies,
    this.onClearYouTubeAuthCookies,
    this.onOpenLyricsAppearance,
    this.onOpenEqualizer,
    this.sleepTimerLabel,
    this.onOpenSleepTimer,
    this.onClearCache,
    this.onClearCacheScope,
    this.onExportDiagnostics,
    this.onReviewBatteryOptimization,
    this.onOpenLicense,
    this.onRetry,
  });

  final FlumusicViewState state;
  final bool isPowerSaveMode;
  final Color? ambientColor;
  final StreamingQualityOption initialQuality;
  final AppPreferences? initialAppPreferences;
  final StorageStats? storageStats;
  final int audioCacheUsedBytes;
  final int downloadedTrackCount;
  final AppIconOption initialAppIcon;
  final FlumusicVisualStyle initialVisualStyle;
  final AppThemeMode initialThemeMode;
  final bool initialDynamicAccentFromArtwork;
  final int initialAccentColorArgb;
  final PlayerBackgroundStyle? initialPlayerBackgroundStyle;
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
  final Future<void> Function(AppPreferences next)? onAppPreferencesChanged;
  final ValueChanged<AppIconOption>? onAppIconChanged;
  final ValueChanged<FlumusicVisualStyle>? onVisualStyleChanged;
  final ValueChanged<AppThemeMode>? onThemeModeChanged;
  final ValueChanged<bool>? onDynamicAccentChanged;
  final ValueChanged<int>? onAccentColorChanged;
  final ValueChanged<PlayerBackgroundStyle>? onPlayerBackgroundStyleChanged;
  final ValueChanged<double>? onGlassTintLevelChanged;
  final ValueChanged<bool>? onScrollLongTextChanged;
  final ValueChanged<String>? onCountryCodeChanged;
  final ValueChanged<bool>? onDynamicLyricsBackgroundChanged;
  final Future<YouTubeAuthStatus> Function(String rawCookies)?
      onSaveYouTubeAuthCookies;
  final Future<YouTubeAuthStatus> Function()? onClearYouTubeAuthCookies;
  final VoidCallback? onOpenLyricsAppearance;
  final VoidCallback? onOpenEqualizer;
  final String? sleepTimerLabel;
  final VoidCallback? onOpenSleepTimer;
  final VoidCallback? onClearCache;
  final Future<int> Function(CacheClearScope scope)? onClearCacheScope;
  final Future<String> Function()? onExportDiagnostics;
  final VoidCallback? onReviewBatteryOptimization;
  final VoidCallback? onOpenLicense;
  final VoidCallback? onRetry;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  late AppPreferences _prefs;
  late AppIconOption _selectedAppIcon;
  late FlumusicVisualStyle _selectedVisualStyle;
  late AppThemeMode _selectedThemeMode;
  late bool _dynamicAccentFromArtwork;
  late int _accentColorArgb;
  late PlayerBackgroundStyle _selectedBackgroundStyle;
  late double _glassTintLevel;
  late bool _scrollLongText;
  late String _countryCode;
  late YouTubeAuthStatus _youtubeAuthStatus;
  bool _isSavingYouTubeAuth = false;

  static AudioQuality _audioQualityFromLegacy(StreamingQualityOption option) {
    return switch (option) {
      StreamingQualityOption.low => AudioQuality.standard,
      StreamingQualityOption.balanced => AudioQuality.high,
      StreamingQualityOption.high => AudioQuality.lossless,
    };
  }

  static StreamingQualityOption _legacyFromAudioQuality(AudioQuality quality) {
    return switch (quality) {
      AudioQuality.standard => StreamingQualityOption.low,
      AudioQuality.high => StreamingQualityOption.balanced,
      AudioQuality.lossless => StreamingQualityOption.high,
    };
  }

  AppPreferences _defaultPrefs() {
    return widget.initialAppPreferences ??
        AppPreferences(
          audioQualityWifi: _audioQualityFromLegacy(widget.initialQuality),
          audioQualityCellular: AudioQuality.standard,
          autoplayEnabled: false,
          lyricsProviderOrder: kDefaultLyricsSourcesOrder,
          disabledLyricsProviders: const <String>[],
          preferWordByWord: true,
          audioCacheLimitMb: 512,
          offlineOnlyMode: false,
          smartDownloadEnabled: false,
          smartDownloadWifiOnly: true,
          smartDownloadLimitMb: 512,
        );
  }

  @override
  void initState() {
    super.initState();
    _prefs = _defaultPrefs();
    _selectedAppIcon = widget.initialAppIcon;
    _selectedVisualStyle = widget.initialVisualStyle;
    _selectedThemeMode = widget.initialThemeMode;
    _dynamicAccentFromArtwork = widget.initialDynamicAccentFromArtwork;
    _accentColorArgb = widget.initialAccentColorArgb;
    _selectedBackgroundStyle = widget.initialPlayerBackgroundStyle ??
        (widget.initialDynamicLyricsBackground
            ? PlayerBackgroundStyle.rotating
            : PlayerBackgroundStyle.square);
    _glassTintLevel = widget.initialGlassTintLevel.clamp(0.0, 1.0);
    _scrollLongText = widget.initialScrollLongText;
    _countryCode = normalizeRecommendationCountryCode(widget.initialCountryCode);
    _youtubeAuthStatus = widget.youtubeAuthStatus;
  }

  @override
  void didUpdateWidget(covariant SettingsScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.initialAppPreferences != null &&
        widget.initialAppPreferences != oldWidget.initialAppPreferences) {
      _prefs = widget.initialAppPreferences!;
    } else if (oldWidget.initialQuality != widget.initialQuality) {
      _prefs = _copyPrefs(
        audioQualityWifi: _audioQualityFromLegacy(widget.initialQuality),
      );
    }
    if (oldWidget.initialAppIcon != widget.initialAppIcon) {
      _selectedAppIcon = widget.initialAppIcon;
    }
    if (oldWidget.initialVisualStyle != widget.initialVisualStyle) {
      _selectedVisualStyle = widget.initialVisualStyle;
    }
    if (oldWidget.initialThemeMode != widget.initialThemeMode) {
      _selectedThemeMode = widget.initialThemeMode;
    }
    if (oldWidget.initialDynamicAccentFromArtwork !=
        widget.initialDynamicAccentFromArtwork) {
      _dynamicAccentFromArtwork = widget.initialDynamicAccentFromArtwork;
    }
    if (oldWidget.initialAccentColorArgb != widget.initialAccentColorArgb) {
      _accentColorArgb = widget.initialAccentColorArgb;
    }
    if (oldWidget.initialPlayerBackgroundStyle !=
            widget.initialPlayerBackgroundStyle ||
        oldWidget.initialDynamicLyricsBackground !=
            widget.initialDynamicLyricsBackground) {
      _selectedBackgroundStyle = widget.initialPlayerBackgroundStyle ??
          (widget.initialDynamicLyricsBackground
              ? PlayerBackgroundStyle.rotating
              : PlayerBackgroundStyle.square);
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

  AppPreferences _copyPrefs({
    AudioQuality? audioQualityWifi,
    AudioQuality? audioQualityCellular,
    bool? autoplayEnabled,
    List<String>? lyricsProviderOrder,
    List<String>? disabledLyricsProviders,
    bool? preferWordByWord,
    int? audioCacheLimitMb,
    bool? offlineOnlyMode,
    bool? smartDownloadEnabled,
    bool? smartDownloadWifiOnly,
    int? smartDownloadLimitMb,
  }) {
    return AppPreferences(
      audioQualityWifi: audioQualityWifi ?? _prefs.audioQualityWifi,
      audioQualityCellular: audioQualityCellular ?? _prefs.audioQualityCellular,
      autoplayEnabled: autoplayEnabled ?? _prefs.autoplayEnabled,
      lyricsProviderOrder: lyricsProviderOrder ?? _prefs.lyricsProviderOrder,
      disabledLyricsProviders:
          disabledLyricsProviders ?? _prefs.disabledLyricsProviders,
      preferWordByWord: preferWordByWord ?? _prefs.preferWordByWord,
      audioCacheLimitMb: audioCacheLimitMb ?? _prefs.audioCacheLimitMb,
      offlineOnlyMode: offlineOnlyMode ?? _prefs.offlineOnlyMode,
      smartDownloadEnabled: smartDownloadEnabled ?? _prefs.smartDownloadEnabled,
      smartDownloadWifiOnly:
          smartDownloadWifiOnly ?? _prefs.smartDownloadWifiOnly,
      smartDownloadLimitMb: smartDownloadLimitMb ?? _prefs.smartDownloadLimitMb,
    );
  }

  void _applyPrefs(AppPreferences next) {
    final AudioQuality prevWifi = _prefs.audioQualityWifi;
    setState(() {
      _prefs = next;
    });
    if (prevWifi != next.audioQualityWifi) {
      widget.onQualityChanged
          ?.call(_legacyFromAudioQuality(next.audioQualityWifi));
    }
    if (widget.onAppPreferencesChanged != null) {
      unawaited(widget.onAppPreferencesChanged!(next));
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

  void _selectPlayerBackgroundStyle(PlayerBackgroundStyle style) {
    if (_selectedBackgroundStyle == style &&
        widget.state != FlumusicViewState.empty) {
      return;
    }
    setState(() {
      _selectedBackgroundStyle = style;
    });
    widget.onPlayerBackgroundStyleChanged?.call(style);
    widget.onDynamicLyricsBackgroundChanged?.call(style.isRotating);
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

  static String _audioQualityLabel(AudioQuality quality) {
    return switch (quality) {
      AudioQuality.standard => 'Estándar',
      AudioQuality.high => 'Alta',
      AudioQuality.lossless => 'Sin pérdida',
    };
  }

  static String _visualStyleShortLabel(FlumusicVisualStyle style) {
    return switch (style) {
      FlumusicVisualStyle.liquidGlass => 'Liquid Glass (Beta)',
      FlumusicVisualStyle.normal => 'Normal',
    };
  }

  static String _backgroundStyleLabel(PlayerBackgroundStyle style) {
    return switch (style) {
      PlayerBackgroundStyle.square => 'Cuadrado',
      PlayerBackgroundStyle.rotating => 'Rotativo (Apple Music)',
    };
  }

  static String _formatLimitMb(int mb) {
    if (mb >= 1024 && mb % 1024 == 0) {
      return '${mb ~/ 1024} GB';
    }
    return '$mb MB';
  }

  static String _formatBytes(int bytes) {
    if (bytes <= 0) return '0 MB';
    final double mb = bytes / (1024 * 1024);
    if (mb >= 1024.0) {
      return '${(mb / 1024.0).toStringAsFixed(1)} GB';
    }
    if (mb >= 10.0) {
      return '${mb.round()} MB';
    }
    return '${mb.toStringAsFixed(1)} MB';
  }

  String _lyricsOrderLabel() {
    final List<String> normalized =
        normalizeLyricsSourcesOrder(_prefs.lyricsProviderOrder);
    final Set<String> disabled = _prefs.disabledLyricsProviders
        .map((String e) => e.trim().toLowerCase())
        .toSet();
    final int activeCount =
        normalized.where((String id) => !disabled.contains(id)).length;
    final String mode =
        _prefs.preferWordByWord ? 'Palabra' : 'En orden';
    return '$activeCount/${normalized.length} · $mode';
  }

  String _accentSummaryLabel() {
    if (_dynamicAccentFromArtwork) {
      return 'Dinámico';
    }
    for (final ({String id, String label, int argb}) swatch
        in kFlumusicAccentSwatches) {
      if (swatch.argb == _accentColorArgb) {
        return swatch.label;
      }
    }
    return 'Personalizado';
  }

  Future<void> _showAccentColorSheet(BuildContext context) {
    return showModalBottomSheet<void>(
      context: context,
      backgroundColor: Colors.transparent,
      isScrollControlled: true,
      builder: (BuildContext sheetContext) {
        final ColorScheme scheme = Theme.of(sheetContext).colorScheme;
        return _wrapModalSheetSurface(
          sheetContext,
          Padding(
            padding: const EdgeInsets.fromLTRB(
              FlumusicSpacing.md,
              FlumusicSpacing.smMd,
              FlumusicSpacing.md,
              FlumusicSpacing.lg,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Center(
                  child: Container(
                    width: 36.0,
                    height: 4.0,
                    decoration: BoxDecoration(
                      color: scheme.onSurfaceVariant.withValues(alpha: 0.45),
                      borderRadius: FlumusicRadius.fullRadius,
                    ),
                  ),
                ),
                const SizedBox(height: FlumusicSpacing.md),
                const Text(
                  'Color de acento',
                  style: FlumusicTypography.titleMd,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                _InsetSettingsRow(
                  title: 'Dinámico por carátula',
                  trailing: Switch.adaptive(
                    key: const ValueKey<String>(
                      'settings_accent_dynamic_switch',
                    ),
                    value: _dynamicAccentFromArtwork,
                    activeThumbColor: FlumusicColors.onSurface,
                    activeTrackColor: Color(_accentColorArgb),
                    onChanged: (bool enabled) {
                      setState(() {
                        _dynamicAccentFromArtwork = enabled;
                      });
                      widget.onDynamicAccentChanged?.call(enabled);
                      Navigator.of(sheetContext).pop();
                    },
                  ),
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                Wrap(
                  spacing: FlumusicSpacing.smMd,
                  runSpacing: FlumusicSpacing.smMd,
                  children: <Widget>[
                    for (final ({String id, String label, int argb}) swatch
                        in kFlumusicAccentSwatches)
                      Semantics(
                        button: true,
                        selected: !_dynamicAccentFromArtwork &&
                            _accentColorArgb == swatch.argb,
                        label: swatch.label,
                        child: InkWell(
                          key: ValueKey<String>(
                            'settings_accent_swatch_${swatch.id}',
                          ),
                          borderRadius: FlumusicRadius.fullRadius,
                          onTap: () {
                            setState(() {
                              _dynamicAccentFromArtwork = false;
                              _accentColorArgb = swatch.argb;
                            });
                            widget.onAccentColorChanged?.call(swatch.argb);
                            Navigator.of(sheetContext).pop();
                          },
                          child: Container(
                            width: 40.0,
                            height: 40.0,
                            decoration: BoxDecoration(
                              color: Color(swatch.argb),
                              shape: BoxShape.circle,
                              border: Border.all(
                                color: (!_dynamicAccentFromArtwork &&
                                        _accentColorArgb == swatch.argb)
                                    ? scheme.onSurface
                                    : Colors.transparent,
                                width: 2.5,
                              ),
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  String _regionDisplayLabel(String code) {
    final String normalized = normalizeRecommendationCountryCode(code);
    if (normalized == kDefaultRecommendationCountryCode) {
      return 'Global';
    }
    for (final ({String code, String label}) region
        in kFlumusicRecommendationRegions) {
      if (region.code == normalized) {
        return '${region.label} (${region.code})';
      }
    }
    return normalized;
  }

  int _effectiveTotalStorageBytes(bool isEmpty) {
    if (isEmpty) return 0;
    final StorageStats? stats = widget.storageStats;
    if (stats != null) {
      return stats.databaseBytes.toInt() +
          stats.downloadsBytes.toInt() +
          widget.audioCacheUsedBytes;
    }
    return widget.cacheSizeMb * 1024 * 1024 + widget.audioCacheUsedBytes;
  }

  Widget _wrapModalSheetSurface(BuildContext sheetContext, Widget child) {
    final ColorScheme scheme = Theme.of(sheetContext).colorScheme;
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.all(FlumusicSpacing.sm),
        child: FlumusicVisualStyleScope(
          style: _selectedVisualStyle,
          glassTintLevel: _glassTintLevel,
          scrollLongText: _scrollLongText,
          themeMode: _selectedThemeMode,
          child: GlassSurface(
            borderRadius: FlumusicRadius.xl,
            useBlur: false,
            variant: GlassSurfaceVariant.regular,
            showOuterShadow: true,
            isPowerSaveMode: widget.isPowerSaveMode,
            backgroundColor: scheme.surfaceContainerLow,
            child: Material(
              type: MaterialType.transparency,
              child: child,
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _showOptionSheet<T>({
    required BuildContext context,
    required String title,
    required T selectedValue,
    required List<({T value, String label, Key? key})> options,
    required ValueChanged<T> onSelected,
  }) {
    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: Colors.transparent,
      builder: (BuildContext sheetContext) {
        return _wrapModalSheetSurface(
          sheetContext,
          ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight: MediaQuery.sizeOf(sheetContext).height * 0.72,
            ),
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(
                FlumusicSpacing.md,
                FlumusicSpacing.md,
                FlumusicSpacing.md,
                FlumusicSpacing.lg,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Padding(
                    padding: const EdgeInsets.only(
                      left: FlumusicSpacing.xs,
                      bottom: FlumusicSpacing.smMd,
                    ),
                    child: Text(
                      title,
                      style: FlumusicTypography.titleMd,
                    ),
                  ),
                  _InsetSettingsGroup(
                    isNormalMode: true,
                    children: <Widget>[
                      for (final ({T value, String label, Key? key}) option
                          in options)
                        _InsetSettingsRow(
                          key: option.key,
                          title: option.label,
                          trailing: option.value == selectedValue
                              ? const Icon(
                                  CupertinoIcons.checkmark,
                                  size: 18.0,
                                  color: FlumusicColors.accent,
                                )
                              : null,
                          onTap: () {
                            Navigator.of(sheetContext).pop();
                            onSelected(option.value);
                          },
                        ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Future<void> _showVisualStyleSheet(BuildContext context) {
    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: Colors.transparent,
      builder: (BuildContext sheetContext) {
        return _wrapModalSheetSurface(
          sheetContext,
          SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(
              FlumusicSpacing.md,
              FlumusicSpacing.md,
              FlumusicSpacing.md,
              FlumusicSpacing.lg,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                const Padding(
                  padding: EdgeInsets.only(
                    left: FlumusicSpacing.xs,
                    bottom: FlumusicSpacing.smMd,
                  ),
                  child: Text(
                    'Estilo visual',
                    style: FlumusicTypography.titleMd,
                  ),
                ),
                _InsetSettingsGroup(
                  isNormalMode: true,
                  children: <Widget>[
                    _InsetSettingsRow(
                      key: const ValueKey<String>('settings_visual_style_normal'),
                      title: 'Normal',
                      subtitle: 'Recomendado — superficies limpias y nítidas',
                      trailing: _selectedVisualStyle == FlumusicVisualStyle.normal
                          ? const Icon(
                              CupertinoIcons.checkmark,
                              size: 18.0,
                              color: FlumusicColors.accent,
                            )
                          : null,
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        _selectVisualStyle(FlumusicVisualStyle.normal);
                      },
                    ),
                    _InsetSettingsRow(
                      key: const ValueKey<String>(
                        'settings_visual_style_liquid_glass',
                      ),
                      title: 'Liquid Glass (Beta)',
                      subtitle: 'Experimental — efecto translúcido en fase beta',
                      trailing:
                          _selectedVisualStyle == FlumusicVisualStyle.liquidGlass
                              ? const Icon(
                                  CupertinoIcons.checkmark,
                                  size: 18.0,
                                  color: FlumusicColors.accent,
                                )
                              : null,
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        _selectVisualStyle(FlumusicVisualStyle.liquidGlass);
                      },
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Future<void> _showAppIconSheet(BuildContext context) {
    final double dpr = MediaQuery.maybeDevicePixelRatioOf(context) ?? 2.0;
    final int? iconCachePx = computeImageCacheExtent(40.0, dpr, maxExtent: 256);

    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: Colors.transparent,
      builder: (BuildContext sheetContext) {
        return _wrapModalSheetSurface(
          sheetContext,
          SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(
              FlumusicSpacing.md,
              FlumusicSpacing.md,
              FlumusicSpacing.md,
              FlumusicSpacing.lg,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                const Padding(
                  padding: EdgeInsets.only(
                    left: FlumusicSpacing.xs,
                    bottom: FlumusicSpacing.smMd,
                  ),
                  child: Text(
                    'Ícono de la aplicación',
                    style: FlumusicTypography.titleMd,
                  ),
                ),
                _InsetSettingsGroup(
                  isNormalMode: true,
                  children: <Widget>[
                    for (final AppIconOption option in AppIconOption.values)
                      Semantics(
                        button: true,
                        selected: option == _selectedAppIcon,
                        label: option.label,
                        child: _InsetSettingsRow(
                          key: ValueKey<String>(
                            'settings_app_icon_${option.iconKey}',
                          ),
                          leading: ClipRRect(
                            borderRadius: FlumusicRadius.smRadius,
                            child: SizedBox(
                              width: 40.0,
                              height: 40.0,
                              child: ColoredBox(
                                color: FlumusicColors.iconPreviewPaper,
                                child: Image.asset(
                                  option.previewAssetPath,
                                  width: 40.0,
                                  height: 40.0,
                                  cacheWidth: iconCachePx,
                                  cacheHeight: iconCachePx,
                                  fit: BoxFit.cover,
                                  filterQuality: FilterQuality.medium,
                                  errorBuilder: (_, __, ___) => const Icon(
                                    CupertinoIcons.music_note,
                                    size: 18.0,
                                    color: FlumusicColors.iconPreviewGlyph,
                                  ),
                                ),
                              ),
                            ),
                          ),
                          title: option.label,
                          trailing: option == _selectedAppIcon
                              ? const Icon(
                                  CupertinoIcons.checkmark,
                                  size: 18.0,
                                  color: FlumusicColors.accent,
                                )
                              : null,
                          onTap: () {
                            Navigator.of(sheetContext).pop();
                            _selectAppIcon(option);
                          },
                        ),
                      ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Future<void> _showClearCacheSheet(BuildContext context) async {
    if (widget.onClearCacheScope == null) {
      widget.onClearCache?.call();
      return;
    }

    await _showOptionSheet<CacheClearScope>(
      context: context,
      title: 'Limpiar caché',
      selectedValue: CacheClearScope.all,
      options: const <({CacheClearScope value, String label, Key? key})>[
        (
          value: CacheClearScope.all,
          label: 'Todo el caché (sin borrar descargas)',
          key: ValueKey<String>('settings_clear_scope_all'),
        ),
        (
          value: CacheClearScope.streamUrls,
          label: 'Caché de audio y URLs',
          key: ValueKey<String>('settings_clear_scope_audio'),
        ),
        (
          value: CacheClearScope.lyrics,
          label: 'Letras en caché',
          key: ValueKey<String>('settings_clear_scope_lyrics'),
        ),
        (
          value: CacheClearScope.artwork,
          label: 'Portadas en caché',
          key: ValueKey<String>('settings_clear_scope_artwork'),
        ),
        (
          value: CacheClearScope.homeFeed,
          label: 'Inicio y recomendaciones',
          key: ValueKey<String>('settings_clear_scope_home'),
        ),
        (
          value: CacheClearScope.downloads,
          label: 'Todas las descargas sin conexión',
          key: ValueKey<String>('settings_clear_scope_downloads'),
        ),
      ],
      onSelected: (CacheClearScope scope) {
        unawaited(_executeClearScope(context, scope));
      },
    );
  }

  Future<void> _executeClearScope(
    BuildContext context,
    CacheClearScope scope,
  ) async {
    final int cleared = await widget.onClearCacheScope!(scope);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text('Limpieza completada ($cleared elementos)'),
      ),
    );
  }

  Future<void> _handleExportDiagnostics(BuildContext context) async {
    final String report = widget.onExportDiagnostics != null
        ? await widget.onExportDiagnostics!()
        : 'Flumusic Redacted Diagnostics\nVersion: ${widget.appVersion}\n';
    await Clipboard.setData(ClipboardData(text: report));
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Diagnósticos redactados copiados al portapapeles'),
      ),
    );
  }

  Future<void> _openYouTubeAccountFlow(BuildContext context) async {
    if (!_youtubeAuthStatus.signedIn) {
      await _openYouTubeCookieDialog(context);
      return;
    }
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: Colors.transparent,
      builder: (BuildContext sheetContext) {
        final Color mutedColor = Theme.of(sheetContext)
            .colorScheme
            .onSurfaceVariant
            .withValues(alpha: 0.72);
        return _wrapModalSheetSurface(
          sheetContext,
          Padding(
            padding: const EdgeInsets.fromLTRB(
              FlumusicSpacing.md,
              FlumusicSpacing.md,
              FlumusicSpacing.md,
              FlumusicSpacing.lg,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Padding(
                  padding: const EdgeInsets.only(
                    left: FlumusicSpacing.xs,
                    bottom: FlumusicSpacing.smMd,
                  ),
                  child: Text(
                    'YouTube Music · ${_youtubeAuthStatus.cookieCount} cookies',
                    style: FlumusicTypography.titleMd,
                  ),
                ),
                _InsetSettingsGroup(
                  isNormalMode: true,
                  children: <Widget>[
                    _InsetSettingsRow(
                      key: const ValueKey<String>('settings_ytm_update_button'),
                      title: 'Actualizar cookies',
                      trailing: Icon(
                        CupertinoIcons.chevron_forward,
                        size: 16.0,
                        color: mutedColor,
                      ),
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        unawaited(_openYouTubeCookieDialog(context));
                      },
                    ),
                    _InsetSettingsRow(
                      key: const ValueKey<String>(
                        'settings_ytm_sign_out_button',
                      ),
                      title: 'Cerrar sesión',
                      titleColor: FlumusicColors.error,
                      onTap: () {
                        Navigator.of(sheetContext).pop();
                        unawaited(_handleYouTubeSignOut());
                      },
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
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

  Future<void> _showCreditsAndLicenseDialog(BuildContext context) {
    if (widget.onOpenLicense != null) {
      widget.onOpenLicense!();
      return Future<void>.value();
    }
    return showDialog<void>(
      context: context,
      builder: (BuildContext dialogContext) {
        final ColorScheme scheme = Theme.of(dialogContext).colorScheme;
        final TextStyle detailStyle = FlumusicTypography.bodySm.copyWith(
          color: scheme.onSurfaceVariant,
        );
        return AlertDialog(
          backgroundColor: scheme.surfaceContainerLow,
          title: const Text('Licencia y créditos'),
          content: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  'Flumusic se distribuye bajo licencia GNU GPL-3.0.',
                  style: detailStyle,
                ),
                const SizedBox(height: FlumusicSpacing.smMd),
                Text(
                  'Letras: Unison, BetterLyrics, LyricsPlus, LRCLIB, KuGou.',
                  style: detailStyle,
                ),
                const SizedBox(height: FlumusicSpacing.xs),
                Text(
                  'Base: Flutter, Rust, Android Media3 / ExoPlayer, SQLite, '
                  'apple-design-skill (MIT), AndroidLiquidGlass (Apache-2.0), '
                  'LastWave-Native (GPL-3.0), liquidglass (MIT).',
                  style: detailStyle,
                ),
              ],
            ),
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(),
              child: const Text('Cerrar'),
            ),
          ],
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final ThemeData theme = Theme.of(context);
    final Color scaffoldBg = theme.scaffoldBackgroundColor;
    final bool isDark = theme.brightness == Brightness.dark;
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: FlumusicTheme.overlayStyleFor(theme.brightness),
      child: FlumusicVisualStyleScope(
        style: _selectedVisualStyle,
        glassTintLevel: _glassTintLevel,
        scrollLongText: _scrollLongText,
        themeMode: _selectedThemeMode,
        accentColor: Color(_accentColorArgb),
        child: Scaffold(
          backgroundColor: scaffoldBg,
          body: isDark
              ? AmbientBackground(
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
                )
              : SafeArea(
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
    final Color onSurface = Theme.of(context).colorScheme.onSurface;
    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.pageMargin - 8.0,
        vertical: FlumusicSpacing.smMd,
      ),
      child: Row(
        children: <Widget>[
          SizedBox(
            width: 44.0,
            height: 44.0,
            child: IconButton(
              tooltip: 'Back',
              padding: EdgeInsets.zero,
              onPressed: () => Navigator.of(context).maybePop(),
              icon: Icon(
                CupertinoIcons.chevron_back,
                size: 22.0,
                color: onSurface,
              ),
            ),
          ),
          const SizedBox(width: FlumusicSpacing.xs),
          Expanded(
            child: Text(
              'Ajustes',
              style: FlumusicTypography.headlineLg.copyWith(color: onSurface),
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
        final bool isNormalMode =
            _selectedVisualStyle == FlumusicVisualStyle.normal ||
                widget.isPowerSaveMode;
        final int totalStorageBytes = _effectiveTotalStorageBytes(isEmpty);
        final int downloadCount = isEmpty
            ? 0
            : (widget.storageStats?.downloadedTracks.toInt() ??
                widget.downloadedTrackCount);
        final int downloadsBytes =
            isEmpty ? 0 : (widget.storageStats?.downloadsBytes.toInt() ?? 0);
        final bool canClearCache = !isEmpty &&
            (totalStorageBytes > 0 || widget.allowClearWhenZero);
        final bool busyAuth =
            _isSavingYouTubeAuth || widget.isUpdatingYouTubeAuth;

        return ListView(
          padding: const EdgeInsets.fromLTRB(
            FlumusicSpacing.pageMargin,
            FlumusicSpacing.xs,
            FlumusicSpacing.pageMargin,
            FlumusicSpacing.xl + 16.0,
          ),
          children: <Widget>[
            // 1. Reproducción y Audio
            const _InsetSectionHeader(title: 'Reproducción y Audio'),
            _InsetSettingsGroup(
              isNormalMode: isNormalMode,
              children: <Widget>[
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_wifi_quality_row'),
                  title: 'Calidad en Wi-Fi',
                  value: _audioQualityLabel(_prefs.audioQualityWifi),
                  showChevron: true,
                  onTap: () => _showOptionSheet<AudioQuality>(
                    context: context,
                    title: 'Calidad en Wi-Fi',
                    selectedValue: _prefs.audioQualityWifi,
                    options: const <({
                      AudioQuality value,
                      String label,
                      Key? key,
                    })>[
                      (
                        value: AudioQuality.standard,
                        label: 'Estándar',
                        key: ValueKey<String>('settings_wifi_quality_standard'),
                      ),
                      (
                        value: AudioQuality.high,
                        label: 'Alta',
                        key: ValueKey<String>('settings_wifi_quality_high'),
                      ),
                      (
                        value: AudioQuality.lossless,
                        label: 'Sin pérdida',
                        key: ValueKey<String>('settings_wifi_quality_lossless'),
                      ),
                    ],
                    onSelected: (AudioQuality q) =>
                        _applyPrefs(_copyPrefs(audioQualityWifi: q)),
                  ),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_cellular_quality_row'),
                  title: 'Calidad en datos móviles',
                  value: _audioQualityLabel(_prefs.audioQualityCellular),
                  showChevron: true,
                  onTap: () => _showOptionSheet<AudioQuality>(
                    context: context,
                    title: 'Calidad en datos móviles',
                    selectedValue: _prefs.audioQualityCellular,
                    options: const <({
                      AudioQuality value,
                      String label,
                      Key? key,
                    })>[
                      (
                        value: AudioQuality.standard,
                        label: 'Estándar',
                        key: ValueKey<String>(
                          'settings_cellular_quality_standard',
                        ),
                      ),
                      (
                        value: AudioQuality.high,
                        label: 'Alta',
                        key: ValueKey<String>('settings_cellular_quality_high'),
                      ),
                      (
                        value: AudioQuality.lossless,
                        label: 'Sin pérdida',
                        key: ValueKey<String>(
                          'settings_cellular_quality_lossless',
                        ),
                      ),
                    ],
                    onSelected: (AudioQuality q) =>
                        _applyPrefs(_copyPrefs(audioQualityCellular: q)),
                  ),
                ),
                _InsetSettingsRow(
                  title: 'Autoplay continuo',
                  trailing: Switch.adaptive(
                    key: const ValueKey<String>('settings_autoplay_switch'),
                    value: _prefs.autoplayEnabled,
                    activeThumbColor: FlumusicColors.onSurface,
                    activeTrackColor: FlumusicColors.accent,
                    onChanged: (bool enabled) =>
                        _applyPrefs(_copyPrefs(autoplayEnabled: enabled)),
                  ),
                ),
                _InsetSettingsRow(
                  title: 'Modo solo sin conexión',
                  trailing: Switch.adaptive(
                    key: const ValueKey<String>('settings_offline_only_switch'),
                    value: _prefs.offlineOnlyMode,
                    activeThumbColor: FlumusicColors.onSurface,
                    activeTrackColor: FlumusicColors.accent,
                    onChanged: (bool enabled) =>
                        _applyPrefs(_copyPrefs(offlineOnlyMode: enabled)),
                  ),
                ),
                if (widget.onOpenEqualizer != null)
                  _InsetSettingsRow(
                    key: const ValueKey<String>('settings_equalizer_row'),
                    title: 'Ecualizador paramétrico',
                    value: 'PEQ / AutoEq',
                    showChevron: true,
                    onTap: widget.onOpenEqualizer,
                  ),
                if (widget.onOpenSleepTimer != null)
                  _InsetSettingsRow(
                    key: const ValueKey<String>('settings_sleep_timer_row'),
                    title: 'Temporizador de apagado',
                    value: widget.sleepTimerLabel ?? 'Desactivado',
                    showChevron: true,
                    onTap: widget.onOpenSleepTimer,
                  ),
              ],
            ),

            const SizedBox(height: FlumusicSpacing.lg),

            // 2. Descargas y Almacenamiento
            const _InsetSectionHeader(title: 'Descargas y Almacenamiento'),
            _InsetSettingsGroup(
              isNormalMode: isNormalMode,
              children: <Widget>[
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_downloads_count_row'),
                  title: 'Descargas guardadas',
                  value: downloadsBytes > 0
                      ? '$downloadCount pistas · ${_formatBytes(downloadsBytes)}'
                      : '$downloadCount pistas',
                  tabularValue: true,
                ),
                _InsetSettingsRow(
                  title: 'Auto-descarga inteligente',
                  trailing: Switch.adaptive(
                    key: const ValueKey<String>(
                      'settings_smart_download_switch',
                    ),
                    value: _prefs.smartDownloadEnabled,
                    activeThumbColor: FlumusicColors.onSurface,
                    activeTrackColor: FlumusicColors.accent,
                    onChanged: (bool enabled) =>
                        _applyPrefs(_copyPrefs(smartDownloadEnabled: enabled)),
                  ),
                ),
                if (_prefs.smartDownloadEnabled) ...<Widget>[
                  _InsetSettingsRow(
                    title: 'Solo por Wi-Fi',
                    trailing: Switch.adaptive(
                      key: const ValueKey<String>(
                        'settings_smart_download_wifi_switch',
                      ),
                      value: _prefs.smartDownloadWifiOnly,
                      activeThumbColor: FlumusicColors.onSurface,
                      activeTrackColor: FlumusicColors.accent,
                      onChanged: (bool enabled) => _applyPrefs(
                        _copyPrefs(smartDownloadWifiOnly: enabled),
                      ),
                    ),
                  ),
                  _InsetSettingsRow(
                    key: const ValueKey<String>(
                      'settings_smart_download_limit_row',
                    ),
                    title: 'Límite de auto-descarga',
                    value: _formatLimitMb(_prefs.smartDownloadLimitMb),
                    tabularValue: true,
                    showChevron: true,
                    onTap: () => _showOptionSheet<int>(
                      context: context,
                      title: 'Límite de auto-descarga',
                      selectedValue: _prefs.smartDownloadLimitMb,
                      options: _kStorageLimitOptionsMb
                          .map(
                            (int mb) => (
                              value: mb,
                              label: _formatLimitMb(mb),
                              key: ValueKey<String>(
                                'settings_smart_limit_$mb',
                              ),
                            ),
                          )
                          .toList(growable: false),
                      onSelected: (int mb) =>
                          _applyPrefs(_copyPrefs(smartDownloadLimitMb: mb)),
                    ),
                  ),
                ],
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_audio_cache_limit_row'),
                  title: 'Límite de caché de audio',
                  value: _formatLimitMb(_prefs.audioCacheLimitMb),
                  tabularValue: true,
                  showChevron: true,
                  onTap: () => _showOptionSheet<int>(
                    context: context,
                    title: 'Límite de caché de audio',
                    selectedValue: _prefs.audioCacheLimitMb,
                    options: _kStorageLimitOptionsMb
                        .map(
                          (int mb) => (
                            value: mb,
                            label: _formatLimitMb(mb),
                            key: ValueKey<String>('settings_cache_limit_$mb'),
                          ),
                        )
                        .toList(growable: false),
                    onSelected: (int mb) =>
                        _applyPrefs(_copyPrefs(audioCacheLimitMb: mb)),
                  ),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_storage_used_row'),
                  title: 'Uso local',
                  value: _formatBytes(totalStorageBytes),
                  tabularValue: true,
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_clear_cache_row'),
                  title: 'Limpiar caché',
                  titleColor: canClearCache
                      ? FlumusicColors.accent
                      : FlumusicColors.muted,
                  showChevron: canClearCache,
                  onTap: canClearCache
                      ? () => unawaited(_showClearCacheSheet(context))
                      : null,
                ),
              ],
            ),

            const SizedBox(height: FlumusicSpacing.lg),

            // 3. Letras y Apariencia
            const _InsetSectionHeader(title: 'Letras y Apariencia'),
            _InsetSettingsGroup(
              isNormalMode: isNormalMode,
              children: <Widget>[
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_theme_mode_row'),
                  title: 'Tema',
                  value: _selectedThemeMode.label,
                  showChevron: true,
                  onTap: () => _showOptionSheet<AppThemeMode>(
                    context: context,
                    title: 'Tema',
                    selectedValue: _selectedThemeMode,
                    options: const <({
                      AppThemeMode value,
                      String label,
                      Key? key,
                    })>[
                      (
                        value: AppThemeMode.system,
                        label: 'Sistema',
                        key: ValueKey<String>('settings_theme_mode_system'),
                      ),
                      (
                        value: AppThemeMode.dark,
                        label: 'Oscuro',
                        key: ValueKey<String>('settings_theme_mode_dark'),
                      ),
                      (
                        value: AppThemeMode.amoled,
                        label: 'AMOLED (Negro puro)',
                        key: ValueKey<String>('settings_theme_mode_amoled'),
                      ),
                      (
                        value: AppThemeMode.light,
                        label: 'Claro',
                        key: ValueKey<String>('settings_theme_mode_light'),
                      ),
                    ],
                    onSelected: (AppThemeMode mode) {
                      setState(() {
                        _selectedThemeMode = mode;
                      });
                      widget.onThemeModeChanged?.call(mode);
                    },
                  ),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_accent_color_row'),
                  title: 'Color de acento',
                  value: _accentSummaryLabel(),
                  showChevron: true,
                  onTap: () => _showAccentColorSheet(context),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_visual_style_row'),
                  title: 'Estilo visual',
                  subtitle: _selectedVisualStyle == FlumusicVisualStyle.liquidGlass
                      ? 'Experimental — efecto translúcido en fase beta'
                      : null,
                  value: _visualStyleShortLabel(_selectedVisualStyle),
                  showChevron: true,
                  onTap: () => _showVisualStyleSheet(context),
                ),
                if (_selectedVisualStyle == FlumusicVisualStyle.liquidGlass)
                  Padding(
                    key: const ValueKey<String>('settings_glass_tint_section'),
                    padding: const EdgeInsets.fromLTRB(
                      FlumusicSpacing.md,
                      FlumusicSpacing.smMd,
                      FlumusicSpacing.md,
                      FlumusicSpacing.sm,
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            const Expanded(
                              child: Text(
                                'Intensidad del cristal',
                                style: FlumusicTypography.bodyMd,
                              ),
                            ),
                            Text(
                              _glassTintLevel <= 0.25
                                  ? 'Clear'
                                  : _glassTintLevel >= 0.75
                                      ? 'Tinted'
                                      : 'Equilibrado',
                              style: FlumusicTypography.bodySm.copyWith(
                                color: FlumusicColors.accent,
                              ),
                            ),
                          ],
                        ),
                        SliderTheme(
                          data: SliderTheme.of(context).copyWith(
                            activeTrackColor: FlumusicColors.accent,
                            inactiveTrackColor: Theme.of(context)
                                .colorScheme
                                .onSurface
                                .withValues(alpha: 0.16),
                            thumbColor:
                                Theme.of(context).brightness == Brightness.light
                                    ? FlumusicColors.accent
                                    : FlumusicColors.onSurface,
                            overlayColor:
                                FlumusicColors.accent.withValues(alpha: 0.16),
                            trackHeight: 3.0,
                          ),
                          child: Slider(
                            key: const ValueKey<String>(
                              'settings_glass_tint_slider',
                            ),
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
                                color: Theme.of(context)
                                    .colorScheme
                                    .onSurfaceVariant,
                              ),
                            ),
                            Text(
                              'Tinted',
                              style: FlumusicTypography.labelSm.copyWith(
                                color: Theme.of(context)
                                    .colorScheme
                                    .onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                if (_selectedVisualStyle == FlumusicVisualStyle.liquidGlass &&
                    LiquidGlassDebugTuner.isEnabled)
                  _InsetSettingsRow(
                    key: const ValueKey<String>(
                      'settings_liquid_glass_tuner_row',
                    ),
                    title: 'Calibrar Liquid Glass (Live)',
                    value: 'Debug',
                    showChevron: true,
                    onTap: () {
                      LiquidGlassDebugTuner.showPanel();
                      final NavigatorState nav = Navigator.of(context);
                      if (nav.canPop()) {
                        nav.pop();
                      }
                    },
                  ),
                _InsetSettingsRow(
                  title: 'Desplazar texto largo',
                  trailing: Switch.adaptive(
                    key: const ValueKey<String>(
                      'settings_scroll_long_text_switch',
                    ),
                    value: _scrollLongText,
                    activeThumbColor: FlumusicColors.onSurface,
                    activeTrackColor: FlumusicColors.accent,
                    onChanged: _toggleScrollLongText,
                  ),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_lyrics_bg_row'),
                  title: 'Fondo de reproductor y letras',
                  value: _backgroundStyleLabel(_selectedBackgroundStyle),
                  showChevron: true,
                  onTap: () => _showOptionSheet<PlayerBackgroundStyle>(
                    context: context,
                    title: 'Fondo de reproductor y letras',
                    selectedValue: _selectedBackgroundStyle,
                    options: const <({
                      PlayerBackgroundStyle value,
                      String label,
                      Key? key,
                    })>[
                      (
                        value: PlayerBackgroundStyle.square,
                        label: 'Cuadrado',
                        key: ValueKey<String>('settings_player_bg_square'),
                      ),
                      (
                        value: PlayerBackgroundStyle.rotating,
                        label: 'Rotativo (Apple Music)',
                        key: ValueKey<String>('settings_player_bg_rotating'),
                      ),
                    ],
                    onSelected: _selectPlayerBackgroundStyle,
                  ),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_lyrics_appearance_row'),
                  title: 'Apariencia de letras',
                  value: widget.lyricsAppearanceSubtitle ?? '0 ms',
                  showChevron: true,
                  onTap: widget.onOpenLyricsAppearance,
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_lyrics_providers_row'),
                  title: 'Fuentes de letras',
                  value: _lyricsOrderLabel(),
                  showChevron: true,
                  onTap: () => unawaited(
                    showLyricsSourcesSheet(
                      context,
                      initialOrder: _prefs.lyricsProviderOrder,
                      initialDisabled: _prefs.disabledLyricsProviders,
                      initialPreferWordByWord: _prefs.preferWordByWord,
                      onChanged: (
                        List<String> order,
                        List<String> disabledProviders,
                        bool preferWordByWord,
                      ) {
                        _applyPrefs(
                          _copyPrefs(
                            lyricsProviderOrder: order,
                            disabledLyricsProviders: disabledProviders,
                            preferWordByWord: preferWordByWord,
                          ),
                        );
                      },
                    ),
                  ),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_app_icon_row'),
                  title: 'Ícono de la aplicación',
                  value: _selectedAppIcon.label,
                  showChevron: true,
                  onTap: () => unawaited(_showAppIconSheet(context)),
                ),
              ],
            ),

            const SizedBox(height: FlumusicSpacing.lg),

            // 4. Fuentes y Cuenta
            const _InsetSectionHeader(title: 'Fuentes y Cuenta'),
            _InsetSettingsGroup(
              key: const ValueKey<String>('settings_ytm_auth_section'),
              isNormalMode: isNormalMode,
              children: <Widget>[
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_ytm_connect_button'),
                  title: 'YouTube Music',
                  value: _youtubeAuthStatus.signedIn ? 'Conectada' : 'Anónimo',
                  valueColor: _youtubeAuthStatus.signedIn
                      ? FlumusicColors.success
                      : Theme.of(context).colorScheme.onSurfaceVariant,
                  showChevron: true,
                  onTap: busyAuth
                      ? null
                      : () => unawaited(_openYouTubeAccountFlow(context)),
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_region_section'),
                  title: 'Región de contenido',
                  value: _regionDisplayLabel(_countryCode),
                  showChevron: true,
                  onTap: () => _showOptionSheet<String>(
                    context: context,
                    title: 'Región de contenido',
                    selectedValue: _countryCode,
                    options: kFlumusicRecommendationRegions
                        .map(
                          (({String code, String label}) region) => (
                            value: region.code,
                            label: region.code ==
                                    kDefaultRecommendationCountryCode
                                ? 'Global (Predeterminado)'
                                : '${region.label} (${region.code})',
                            key: ValueKey<String>(
                              'settings_region_${region.code}',
                            ),
                          ),
                        )
                        .toList(growable: false),
                    onSelected: _selectCountryCode,
                  ),
                ),
              ],
            ),

            const SizedBox(height: FlumusicSpacing.lg),

            // 5. Sistema
            const _InsetSectionHeader(title: 'Sistema'),
            _InsetSettingsGroup(
              isNormalMode: isNormalMode,
              children: <Widget>[
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_battery_row'),
                  title: 'Optimización de batería',
                  value:
                      widget.isBatteryOptimizationExempt ? 'Exenta' : 'Revisar',
                  valueColor: widget.isBatteryOptimizationExempt
                      ? FlumusicColors.success
                      : FlumusicColors.accent,
                  showChevron: !widget.isBatteryOptimizationExempt,
                  onTap: widget.isBatteryOptimizationExempt
                      ? null
                      : widget.onReviewBatteryOptimization,
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>(
                    'settings_export_diagnostics_row',
                  ),
                  title: 'Exportar diagnósticos',
                  value: 'Sin secretos',
                  showChevron: true,
                  onTap: () => unawaited(_handleExportDiagnostics(context)),
                ),
                _InsetSettingsRow(
                  title: 'Versión',
                  value: widget.appVersion,
                  tabularValue: true,
                ),
                _InsetSettingsRow(
                  key: const ValueKey<String>('settings_credits_row'),
                  title: 'Licencia y créditos',
                  value: 'GPL-3.0',
                  showChevron: true,
                  onTap: () => unawaited(_showCreditsAndLicenseDialog(context)),
                ),
              ],
            ),
          ],
        );
    }
  }
}

class _InsetSectionHeader extends StatelessWidget {
  const _InsetSectionHeader({required this.title});

  final String title;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(
        left: FlumusicSpacing.sm,
        bottom: FlumusicSpacing.sm,
      ),
      child: Text(
        title.toUpperCase(),
        style: FlumusicTypography.labelSm.copyWith(
          color: Theme.of(context).colorScheme.onSurfaceVariant,
          letterSpacing: 0.5,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

class _InsetSettingsGroup extends StatelessWidget {
  const _InsetSettingsGroup({
    super.key,
    required this.children,
    required this.isNormalMode,
  });

  final List<Widget> children;
  final bool isNormalMode;

  @override
  Widget build(BuildContext context) {
    final ThemeData theme = Theme.of(context);
    final ColorScheme scheme = theme.colorScheme;
    final bool isLight = theme.brightness == Brightness.light;
    final Color cardColor = isLight
        ? scheme.surfaceContainerLow
        : (isNormalMode
            ? scheme.surfaceContainer
            : scheme.surfaceContainerLow.withValues(alpha: 0.84));
    final Color dividerColor = isLight
        ? scheme.outline
        : scheme.outline.withValues(alpha: 0.55);

    return ClipRRect(
      borderRadius: FlumusicRadius.lgRadius,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: cardColor,
          borderRadius: FlumusicRadius.lgRadius,
          border: isLight ? Border.all(color: scheme.outline, width: 0.6) : null,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            for (int i = 0; i < children.length; i++) ...<Widget>[
              if (i > 0)
                Divider(
                  height: 1.0,
                  thickness: 1.0,
                  indent: FlumusicSpacing.md,
                  color: dividerColor,
                ),
              children[i],
            ],
          ],
        ),
      ),
    );
  }
}

class _InsetSettingsRow extends StatelessWidget {
  const _InsetSettingsRow({
    super.key,
    required this.title,
    this.subtitle,
    this.leading,
    this.value,
    this.titleColor,
    this.valueColor,
    this.tabularValue = false,
    this.showChevron = false,
    this.trailing,
    this.onTap,
  });

  final String title;
  final String? subtitle;
  final Widget? leading;
  final String? value;
  final Color? titleColor;
  final Color? valueColor;
  final bool tabularValue;
  final bool showChevron;
  final Widget? trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    final TextStyle valueStyle = (tabularValue
            ? FlumusicTypography.tabular(FlumusicTypography.bodySm)
            : FlumusicTypography.bodySm)
        .copyWith(
      color: valueColor ?? scheme.onSurfaceVariant,
      fontSize: 14.0,
    );

    final Widget rowContent = ConstrainedBox(
      constraints: const BoxConstraints(minHeight: 50.0),
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: FlumusicSpacing.md,
          vertical: FlumusicSpacing.smMd,
        ),
        child: Row(
          children: <Widget>[
            if (leading != null) ...<Widget>[
              leading!,
              const SizedBox(width: FlumusicSpacing.smMd),
            ],
            Expanded(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    title,
                    style: FlumusicTypography.bodyMd.copyWith(
                      color: titleColor ?? scheme.onSurface,
                      fontWeight: FontWeight.w500,
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                  if (subtitle != null && subtitle!.isNotEmpty) ...<Widget>[
                    const SizedBox(height: 2.0),
                    Text(
                      subtitle!,
                      style: FlumusicTypography.bodySm.copyWith(
                        color: scheme.onSurfaceVariant,
                        fontSize: 12.0,
                      ),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ],
              ),
            ),
            if (value != null) ...<Widget>[
              const SizedBox(width: FlumusicSpacing.sm),
              Flexible(
                child: Text(
                  value!,
                  style: valueStyle,
                  textAlign: TextAlign.end,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
            if (trailing != null) ...<Widget>[
              const SizedBox(width: FlumusicSpacing.sm),
              trailing!,
            ] else if (showChevron) ...<Widget>[
              const SizedBox(width: FlumusicSpacing.xs),
              Icon(
                CupertinoIcons.chevron_forward,
                size: 16.0,
                color: scheme.onSurfaceVariant.withValues(alpha: 0.7),
              ),
            ],
          ],
        ),
      ),
    );

    if (onTap == null) {
      return rowContent;
    }

    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        onTap: onTap,
        child: rowContent,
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
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      key: const ValueKey<String>('settings_ytm_cookie_dialog'),
      backgroundColor: scheme.surfaceContainerLow,
      title: const Text('Cookies de YouTube Music'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(
              'Pega el encabezado Cookie o cookies.txt de music.youtube.com (requiere __Secure-3PAPISID o SAPISID).',
              style: FlumusicTypography.bodySm.copyWith(
                color: scheme.onSurfaceVariant,
              ),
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
