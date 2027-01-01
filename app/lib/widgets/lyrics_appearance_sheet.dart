import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../state/lyrics_font_service.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import 'glass_surface.dart';

/// Formats a lyrics synchronization offset in milliseconds with explicit sign
/// (e.g., `+200 ms`, `0 ms`, `-300 ms`).
String formatLyricsOffsetMs(int offsetMs) {
  if (offsetMs > 0) {
    return '+$offsetMs ms';
  }
  return '$offsetMs ms';
}

/// Opens the compact lyrics appearance modal sheet containing Bluetooth offset
/// adjustment, lyrics text size slider, and SIL OFL / local font management.
Future<void> showLyricsAppearanceSheet(
  BuildContext context, {
  required LyricsFontService fontService,
  required int lyricsOffsetMs,
  required ValueChanged<int> onOffsetChanged,
  required VoidCallback onResetOffset,
  Future<ImportedLyricsFont?> Function()? onImportFont,
  bool isPowerSaveMode = false,
  Listenable? externalListenable,
  int Function()? offsetReader,
  String? lyricsSourceLabel,
  bool autoRomanize = false,
  bool autoTranslate = false,
  String translationLangCode = kSystemLyricsTranslationLang,
  ValueChanged<bool>? onAutoRomanizeChanged,
  ValueChanged<bool>? onAutoTranslateChanged,
  ValueChanged<String>? onTranslationLangChanged,
}) {
  return showModalBottomSheet<void>(
    context: context,
    backgroundColor: Colors.transparent,
    isScrollControlled: true,
    builder: (BuildContext sheetContext) {
      if (externalListenable != null) {
        return ListenableBuilder(
          listenable: externalListenable,
          builder: (BuildContext innerContext, _) => LyricsAppearanceSheet(
            fontService: fontService,
            lyricsOffsetMs: offsetReader?.call() ?? lyricsOffsetMs,
            onOffsetChanged: onOffsetChanged,
            onResetOffset: onResetOffset,
            onImportFont: onImportFont,
            isPowerSaveMode: isPowerSaveMode,
            lyricsSourceLabel: lyricsSourceLabel,
            autoRomanize: autoRomanize,
            autoTranslate: autoTranslate,
            translationLangCode: translationLangCode,
            onAutoRomanizeChanged: onAutoRomanizeChanged,
            onAutoTranslateChanged: onAutoTranslateChanged,
            onTranslationLangChanged: onTranslationLangChanged,
          ),
        );
      }
      return LyricsAppearanceSheet(
        fontService: fontService,
        lyricsOffsetMs: lyricsOffsetMs,
        onOffsetChanged: onOffsetChanged,
        onResetOffset: onResetOffset,
        onImportFont: onImportFont,
        isPowerSaveMode: isPowerSaveMode,
        lyricsSourceLabel: lyricsSourceLabel,
        autoRomanize: autoRomanize,
        autoTranslate: autoTranslate,
        translationLangCode: translationLangCode,
        onAutoRomanizeChanged: onAutoRomanizeChanged,
        onAutoTranslateChanged: onAutoTranslateChanged,
        onTranslationLangChanged: onTranslationLangChanged,
      );
    },
  );
}

/// Compact modal sheet for configuring Bluetooth lyrics offset, lyrics text
/// scale, and custom SIL OFL or user-imported `.ttf`/`.otf` fonts.
class LyricsAppearanceSheet extends StatefulWidget {
  const LyricsAppearanceSheet({
    super.key,
    required this.fontService,
    required this.lyricsOffsetMs,
    required this.onOffsetChanged,
    required this.onResetOffset,
    this.onImportFont,
    this.isPowerSaveMode = false,
    this.lyricsSourceLabel,
    this.autoRomanize = false,
    this.autoTranslate = false,
    this.translationLangCode = kSystemLyricsTranslationLang,
    this.onAutoRomanizeChanged,
    this.onAutoTranslateChanged,
    this.onTranslationLangChanged,
  });

  final LyricsFontService fontService;
  final int lyricsOffsetMs;
  final ValueChanged<int> onOffsetChanged;
  final VoidCallback onResetOffset;
  final Future<ImportedLyricsFont?> Function()? onImportFont;
  final bool isPowerSaveMode;
  final String? lyricsSourceLabel;
  final bool autoRomanize;
  final bool autoTranslate;
  final String translationLangCode;
  final ValueChanged<bool>? onAutoRomanizeChanged;
  final ValueChanged<bool>? onAutoTranslateChanged;
  final ValueChanged<String>? onTranslationLangChanged;

  @override
  State<LyricsAppearanceSheet> createState() => _LyricsAppearanceSheetState();
}

class _LyricsAppearanceSheetState extends State<LyricsAppearanceSheet> {
  final TextEditingController _fontSearchController = TextEditingController();
  late int _offsetMs;
  late double _fontScale;
  late bool _autoRomanize;
  late bool _autoTranslate;
  late String _translationLangCode;
  String _fontSearchQuery = '';
  String? _inlineError;
  bool _importing = false;

  @override
  void initState() {
    super.initState();
    _offsetMs = widget.lyricsOffsetMs.clamp(-1500, 1500);
    _fontScale = widget.fontService.fontScale
        .clamp(kLyricsFontScaleMin, kLyricsFontScaleMax);
    _autoRomanize = widget.autoRomanize;
    _autoTranslate = widget.autoTranslate;
    _translationLangCode = widget.translationLangCode;
  }

  @override
  void dispose() {
    _fontSearchController.dispose();
    super.dispose();
  }

  @override
  void didUpdateWidget(covariant LyricsAppearanceSheet oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.lyricsOffsetMs != widget.lyricsOffsetMs) {
      _offsetMs = widget.lyricsOffsetMs.clamp(-1500, 1500);
    }
    if (oldWidget.fontService != widget.fontService) {
      _fontScale = widget.fontService.fontScale
          .clamp(kLyricsFontScaleMin, kLyricsFontScaleMax);
    }
    if (oldWidget.autoRomanize != widget.autoRomanize) {
      _autoRomanize = widget.autoRomanize;
    }
    if (oldWidget.autoTranslate != widget.autoTranslate) {
      _autoTranslate = widget.autoTranslate;
    }
    if (oldWidget.translationLangCode != widget.translationLangCode) {
      _translationLangCode = widget.translationLangCode;
    }
  }

  void _applyOffset(int nextOffset) {
    final int clamped = nextOffset.clamp(-1500, 1500);
    setState(() {
      _offsetMs = clamped;
    });
    widget.onOffsetChanged(clamped);
  }

  void _resetOffset() {
    setState(() {
      _offsetMs = 0;
    });
    widget.onResetOffset();
  }

  Future<void> _downloadCatalogFont(String fontId) async {
    setState(() {
      _inlineError = null;
    });
    try {
      await widget.fontService.downloadCatalogFont(fontId);
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _inlineError =
            widget.fontService.lastError ?? 'No se pudo descargar la fuente.';
      });
    }
  }

  Future<void> _handleImportFont() async {
    final Future<ImportedLyricsFont?> Function()? importCallback =
        widget.onImportFont;
    if (importCallback == null || _importing) {
      return;
    }
    setState(() {
      _importing = true;
      _inlineError = null;
    });
    try {
      await importCallback();
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _inlineError = widget.fontService.lastError ??
            'No se pudo importar el archivo de fuente.';
      });
    } finally {
      if (mounted) {
        setState(() {
          _importing = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final double maxHeight = MediaQuery.sizeOf(context).height * 0.84;

    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.all(FlumusicSpacing.sm),
        child: ConstrainedBox(
          constraints: BoxConstraints(maxHeight: maxHeight),
          child: GlassSurface(
            borderRadius: FlumusicRadius.xl,
            useBlur: false,
            variant: GlassSurfaceVariant.regular,
            showOuterShadow: true,
            isPowerSaveMode: widget.isPowerSaveMode,
            backgroundColor: FlumusicColors.surfaceContainer,
            child: Material(
              type: MaterialType.transparency,
              child: ListenableBuilder(
                listenable: widget.fontService,
                builder: (BuildContext context, _) {
                  final LyricsFontService fontService = widget.fontService;
                  final int scalePercent = (_fontScale * 100).round();
                  final String? selectedFontId = fontService.selectedFontId;
                  final String? errorMessage =
                      _inlineError ?? fontService.lastError;

                  return Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      _buildHeader(context),
                      const Divider(
                        color: FlumusicColors.glassBorder,
                        height: 1.0,
                      ),
                      Flexible(
                        child: SingleChildScrollView(
                          padding: const EdgeInsets.fromLTRB(
                            FlumusicSpacing.md,
                            FlumusicSpacing.md,
                            FlumusicSpacing.md,
                            FlumusicSpacing.lg,
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              _buildOffsetSection(),
                              const SizedBox(height: FlumusicSpacing.lg),
                              _buildScaleSection(scalePercent),
                              const SizedBox(height: FlumusicSpacing.lg),
                              _buildFontSection(
                                fontService,
                                selectedFontId,
                                errorMessage,
                              ),
                            ],
                          ),
                        ),
                      ),
                    ],
                  );
                },
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildHeader(BuildContext context) {
    final String? sourceLabel = widget.lyricsSourceLabel?.trim();
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        FlumusicSpacing.md,
        FlumusicSpacing.sm + 4.0,
        FlumusicSpacing.sm,
        FlumusicSpacing.sm,
      ),
      child: Row(
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                const Text(
                  'Apariencia de letras',
                  style: FlumusicTypography.headlineMd,
                ),
                if (sourceLabel != null && sourceLabel.isNotEmpty) ...<Widget>[
                  const SizedBox(height: 2.0),
                  Text(
                    'Fuente · $sourceLabel',
                    key: const ValueKey<String>('lyrics_appearance_source_label'),
                    style: FlumusicTypography.labelSm.copyWith(
                      fontSize: 11.5,
                      color: FlumusicColors.muted,
                    ),
                  ),
                ],
              ],
            ),
          ),
          IconButton(
            tooltip: 'Cerrar',
            onPressed: () => Navigator.of(context).maybePop(),
            icon: const Icon(
              CupertinoIcons.xmark,
              color: FlumusicColors.onSurfaceVariant,
              size: 20.0,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildOffsetSection() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Row(
          children: <Widget>[
            const Expanded(
              child: Text(
                'Offset Bluetooth',
                style: FlumusicTypography.titleMd,
              ),
            ),
            Text(
              formatLyricsOffsetMs(_offsetMs),
              key: const ValueKey<String>('lyrics_offset_value'),
              style: FlumusicTypography.tabular(
                FlumusicTypography.labelMd.copyWith(
                  color: FlumusicColors.accent,
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: FlumusicSpacing.xs),
        const Text(
          'Adelanta o retrasa las letras para compensar latencia de audio.',
          style: FlumusicTypography.bodySm,
        ),
        const SizedBox(height: FlumusicSpacing.sm),
        SliderTheme(
          data: SliderTheme.of(context).copyWith(
            trackHeight: 3.0,
            activeTrackColor: FlumusicColors.accent,
            inactiveTrackColor: FlumusicColors.onSurface.withValues(alpha: 0.16),
            thumbColor: FlumusicColors.onSurface,
            overlayColor: FlumusicColors.accent.withValues(alpha: 0.16),
          ),
          child: Slider(
            key: const ValueKey<String>('lyrics_offset_slider'),
            value: _offsetMs.toDouble(),
            min: -1500.0,
            max: 1500.0,
            divisions: 60,
            onChanged: (double value) {
              setState(() {
                _offsetMs = value.round().clamp(-1500, 1500);
              });
            },
            onChangeEnd: (double value) {
              _applyOffset(value.round());
            },
          ),
        ),
        Row(
          children: <Widget>[
            Expanded(
              child: OutlinedButton(
                key: const ValueKey<String>('lyrics_offset_minus_100'),
                onPressed: _offsetMs > -1500
                    ? () => _applyOffset(_offsetMs - 100)
                    : null,
                style: OutlinedButton.styleFrom(
                  padding: const EdgeInsets.symmetric(vertical: 10.0),
                ),
                child: const Text('-100 ms'),
              ),
            ),
            const SizedBox(width: FlumusicSpacing.sm),
            Expanded(
              child: TextButton(
                key: const ValueKey<String>('lyrics_offset_reset'),
                onPressed: _offsetMs != 0 ? _resetOffset : null,
                child: const Text('Reset'),
              ),
            ),
            const SizedBox(width: FlumusicSpacing.sm),
            Expanded(
              child: OutlinedButton(
                key: const ValueKey<String>('lyrics_offset_plus_100'),
                onPressed: _offsetMs < 1500
                    ? () => _applyOffset(_offsetMs + 100)
                    : null,
                style: OutlinedButton.styleFrom(
                  padding: const EdgeInsets.symmetric(vertical: 10.0),
                ),
                child: const Text('+100 ms'),
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildScaleSection(int scalePercent) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Row(
          children: <Widget>[
            const Expanded(
              child: Text(
                'Tamaño de texto',
                style: FlumusicTypography.titleMd,
              ),
            ),
            Text(
              '$scalePercent%',
              key: const ValueKey<String>('lyrics_scale_value'),
              style: FlumusicTypography.tabular(
                FlumusicTypography.labelMd.copyWith(
                  color: FlumusicColors.onSurfaceVariant,
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: FlumusicSpacing.xs),
        SliderTheme(
          data: SliderTheme.of(context).copyWith(
            trackHeight: 3.0,
            activeTrackColor: FlumusicColors.primary,
            inactiveTrackColor: FlumusicColors.onSurface.withValues(alpha: 0.16),
            thumbColor: FlumusicColors.onSurface,
            overlayColor: FlumusicColors.onSurface.withValues(alpha: 0.14),
          ),
          child: Slider(
            key: const ValueKey<String>('lyrics_scale_slider'),
            value: _fontScale.clamp(kLyricsFontScaleMin, kLyricsFontScaleMax),
            min: kLyricsFontScaleMin,
            max: kLyricsFontScaleMax,
            divisions: 12,
            onChanged: (double value) {
              setState(() {
                _fontScale = value.clamp(kLyricsFontScaleMin, kLyricsFontScaleMax);
              });
              unawaited(widget.fontService.setFontScale(_fontScale));
            },
          ),
        ),
      ],
    );
  }

  void _clearFontSearch() {
    _fontSearchController.clear();
    setState(() {
      _fontSearchQuery = '';
    });
  }

  Widget _buildFontSection(
    LyricsFontService fontService,
    String? selectedFontId,
    String? errorMessage,
  ) {
    final String normalizedQuery = _fontSearchQuery.trim().toLowerCase();
    final bool hasQuery = normalizedQuery.isNotEmpty;

    final bool matchesDefault =
        !hasQuery || 'predeterminada'.contains(normalizedQuery);
    final List<CatalogLyricsFont> filteredCatalog = fontService.catalog
        .where((CatalogLyricsFont font) {
          if (!hasQuery) return true;
          final bool nameMatch =
              font.displayName.toLowerCase().contains(normalizedQuery);
          final bool styleMatch =
              font.styleNote?.toLowerCase().contains(normalizedQuery) ?? false;
          return nameMatch || styleMatch;
        })
        .toList(growable: false);
    final List<ImportedLyricsFont> filteredImported = fontService.importedFonts
        .where((ImportedLyricsFont imported) {
          if (!hasQuery) return true;
          return imported.displayName.toLowerCase().contains(normalizedQuery);
        })
        .toList(growable: false);

    final List<Widget> fontItems = <Widget>[
      if (matchesDefault)
        _FontSelectionTile(
          key: const ValueKey<String>('lyrics_font_default'),
          title: 'Predeterminada',
          subtitle: 'Tipografía del sistema',
          isSelected: selectedFontId == null,
          onTap: () => unawaited(fontService.selectFont(null)),
          trailing: selectedFontId == null ? const _ActiveBadge() : null,
        ),
      for (final CatalogLyricsFont font in filteredCatalog)
        _CatalogFontTile(
          font: font,
          isDownloaded: fontService.isCatalogFontDownloaded(font.id),
          isDownloading: fontService.isDownloading(font.id),
          isSelected: selectedFontId == font.id,
          onSelect: () => unawaited(fontService.selectFont(font.id)),
          onDownload: () => unawaited(_downloadCatalogFont(font.id)),
          onDelete: () => unawaited(fontService.deleteCatalogFont(font.id)),
        ),
      if (filteredImported.isNotEmpty) ...<Widget>[
        const Padding(
          padding: EdgeInsets.only(top: FlumusicSpacing.xs),
          child: Text(
            'Fuentes importadas',
            style: FlumusicTypography.labelMd,
          ),
        ),
        for (final ImportedLyricsFont imported in filteredImported)
          _FontSelectionTile(
            key: ValueKey<String>('lyrics_font_imported_${imported.id}'),
            title: imported.displayName,
            subtitle: 'Local · .${imported.extension}',
            isSelected: selectedFontId == imported.id,
            onTap: () => unawaited(fontService.selectFont(imported.id)),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                if (selectedFontId == imported.id) const _ActiveBadge(),
                IconButton(
                  tooltip: 'Eliminar fuente',
                  onPressed: () =>
                      unawaited(fontService.deleteImportedFont(imported.id)),
                  icon: const Icon(
                    CupertinoIcons.trash,
                    size: 20.0,
                    color: FlumusicColors.onSurfaceVariant,
                  ),
                ),
              ],
            ),
          ),
      ],
    ];

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        const Text(
          'Tipografía de letras',
          style: FlumusicTypography.titleMd,
        ),
        const SizedBox(height: FlumusicSpacing.xs),
        const Text(
          'Las fuentes solo se descargan bajo demanda. Nunca afectan el resto de la app.',
          style: FlumusicTypography.bodySm,
        ),
        if (errorMessage != null) ...<Widget>[
          const SizedBox(height: FlumusicSpacing.sm),
          Text(
            errorMessage,
            style: FlumusicTypography.bodySm.copyWith(
              color: FlumusicColors.error,
            ),
          ),
        ],
        const SizedBox(height: FlumusicSpacing.sm + 4.0),
        TextField(
          key: const ValueKey<String>('lyrics_font_search_field'),
          controller: _fontSearchController,
          onChanged: (String value) {
            setState(() {
              _fontSearchQuery = value;
            });
          },
          textInputAction: TextInputAction.search,
          decoration: InputDecoration(
            hintText: 'Buscar fuente...',
            prefixIcon: const Icon(CupertinoIcons.search, size: 20.0),
            suffixIcon: _fontSearchQuery.isNotEmpty
                ? IconButton(
                    tooltip: 'Limpiar búsqueda',
                    onPressed: _clearFontSearch,
                    icon: const Icon(CupertinoIcons.xmark_circle_fill, size: 18.0),
                  )
                : null,
            isDense: true,
            contentPadding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.md,
              vertical: FlumusicSpacing.sm + 2.0,
            ),
          ),
        ),
        const SizedBox(height: FlumusicSpacing.sm + 4.0),
        if (fontItems.isEmpty)
          Container(
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.md,
              vertical: FlumusicSpacing.lg,
            ),
            decoration: BoxDecoration(
              color: FlumusicColors.surfaceContainer.withValues(alpha: 0.45),
              borderRadius: BorderRadius.circular(FlumusicRadius.base),
              border: Border.all(color: FlumusicColors.glassBorder),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                const Icon(
                  CupertinoIcons.search,
                  size: 28.0,
                  color: FlumusicColors.onSurfaceVariant,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                Text(
                  "No se encontraron fuentes para '${_fontSearchQuery.trim()}'",
                  style: FlumusicTypography.bodySm,
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                TextButton(
                  key: const ValueKey<String>('lyrics_font_clear_filter'),
                  onPressed: _clearFontSearch,
                  child: const Text('Limpiar filtro'),
                ),
              ],
            ),
          )
        else
          ConstrainedBox(
            constraints: const BoxConstraints(maxHeight: 280.0),
            child: ListView.separated(
              shrinkWrap: true,
              physics: const BouncingScrollPhysics(
                parent: AlwaysScrollableScrollPhysics(),
              ),
              itemCount: fontItems.length,
              separatorBuilder: (_, __) =>
                  const SizedBox(height: FlumusicSpacing.sm),
              itemBuilder: (BuildContext context, int index) => fontItems[index],
            ),
          ),
        const SizedBox(height: FlumusicSpacing.sm + 4.0),
        OutlinedButton.icon(
          key: const ValueKey<String>('lyrics_import_font_button'),
          onPressed: widget.onImportFont != null && !_importing
              ? _handleImportFont
              : null,
          icon: _importing
              ? const SizedBox(
                  width: 16.0,
                  height: 16.0,
                  child: CircularProgressIndicator(strokeWidth: 2.0),
                )
              : const Icon(CupertinoIcons.arrow_up_doc, size: 18.0),
          label: const Text('Importar fuente (.ttf / .otf)'),
        ),
        if (widget.onAutoRomanizeChanged != null ||
            widget.onAutoTranslateChanged != null ||
            widget.onTranslationLangChanged != null) ...<Widget>[
          const SizedBox(height: FlumusicSpacing.md),
          const Divider(
            height: 1.0,
            thickness: 1.0,
            color: FlumusicColors.glassBorder,
          ),
          const SizedBox(height: FlumusicSpacing.sm),
          if (widget.onAutoRomanizeChanged != null)
            SwitchListTile.adaptive(
              key: const ValueKey<String>('lyrics_auto_romanize_switch'),
              contentPadding: EdgeInsets.zero,
              title: const Text(
                'Auto-romanizar',
                style: FlumusicTypography.bodyMd,
              ),
              value: _autoRomanize,
              activeThumbColor: FlumusicColors.onSurface,
              activeTrackColor: FlumusicColors.accent,
              onChanged: (bool enabled) {
                setState(() => _autoRomanize = enabled);
                widget.onAutoRomanizeChanged!(enabled);
              },
            ),
          if (widget.onAutoTranslateChanged != null)
            SwitchListTile.adaptive(
              key: const ValueKey<String>('lyrics_auto_translate_switch'),
              contentPadding: EdgeInsets.zero,
              title: const Text(
                'Auto-traducir',
                style: FlumusicTypography.bodyMd,
              ),
              value: _autoTranslate,
              activeThumbColor: FlumusicColors.onSurface,
              activeTrackColor: FlumusicColors.accent,
              onChanged: (bool enabled) {
                setState(() => _autoTranslate = enabled);
                widget.onAutoTranslateChanged!(enabled);
              },
            ),
          if (widget.onTranslationLangChanged != null)
            ListTile(
              key: const ValueKey<String>('lyrics_translation_lang_row'),
              contentPadding: EdgeInsets.zero,
              title: const Text(
                'Idioma de traducción',
                style: FlumusicTypography.bodyMd,
              ),
              subtitle: Text(
                lyricsTranslationLangLabel(_translationLangCode),
                style: FlumusicTypography.bodySm,
              ),
              trailing: const Icon(
                CupertinoIcons.chevron_right,
                size: 16.0,
                color: FlumusicColors.onSurfaceVariant,
              ),
              onTap: () => showModalBottomSheet<void>(
                context: context,
                backgroundColor: Colors.transparent,
                isScrollControlled: true,
                builder: (BuildContext langCtx) => SafeArea(
                  top: false,
                  child: Container(
                    margin: const EdgeInsets.all(FlumusicSpacing.sm),
                    padding: const EdgeInsets.symmetric(
                      vertical: FlumusicSpacing.sm,
                    ),
                    decoration: BoxDecoration(
                      color: FlumusicColors.surfaceContainer,
                      borderRadius: BorderRadius.circular(FlumusicRadius.xl),
                      border: Border.all(color: FlumusicColors.glassBorder),
                    ),
                    child: Material(
                      type: MaterialType.transparency,
                      child: ListView(
                        shrinkWrap: true,
                        children: <Widget>[
                          for (final ({String code, String label}) item
                              in kFlumusicLyricsTranslationLanguages)
                            ListTile(
                              title: Text(
                                item.label,
                                style: FlumusicTypography.bodyMd,
                              ),
                              trailing: _translationLangCode == item.code
                                  ? const Icon(
                                      CupertinoIcons.check_mark,
                                      size: 18.0,
                                      color: FlumusicColors.accent,
                                    )
                                  : null,
                              onTap: () {
                                setState(
                                  () => _translationLangCode = item.code,
                                );
                                widget.onTranslationLangChanged!(item.code);
                                Navigator.of(langCtx).pop();
                              },
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ],
    );
  }
}

class _FontSelectionTile extends StatelessWidget {
  const _FontSelectionTile({
    super.key,
    required this.title,
    required this.subtitle,
    required this.isSelected,
    required this.onTap,
    this.badge,
    this.trailing,
  });

  final String title;
  final String subtitle;
  final bool isSelected;
  final VoidCallback? onTap;
  final String? badge;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final BorderRadius radius = FlumusicRadius.baseRadius;
    return Material(
      color: isSelected
          ? FlumusicColors.accent.withValues(alpha: 0.12)
          : FlumusicColors.surfaceContainer.withValues(alpha: 0.65),
      shape: RoundedRectangleBorder(
        borderRadius: radius,
        side: BorderSide(
          color: isSelected ? FlumusicColors.accent : FlumusicColors.glassBorder,
          width: isSelected ? 1.4 : 1.0,
        ),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        borderRadius: radius,
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.md,
            vertical: FlumusicSpacing.smMd,
          ),
          child: Row(
            children: <Widget>[
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Flexible(
                          child: Text(
                            title,
                            style: FlumusicTypography.titleMd,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        if (badge != null) ...<Widget>[
                          const SizedBox(width: FlumusicSpacing.sm),
                          ClipRRect(
                            borderRadius: FlumusicRadius.smRadius,
                            child: ColoredBox(
                              color: FlumusicColors.obsidian
                                  .withValues(alpha: 0.55),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 6.0,
                                  vertical: 2.0,
                                ),
                                child: Text(
                                  badge!,
                                  style: FlumusicTypography.labelSm.copyWith(
                                    fontSize: 10.0,
                                    color: FlumusicColors.onSurfaceVariant,
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                    const SizedBox(height: 2.0),
                    Text(
                      subtitle,
                      style: FlumusicTypography.bodySm,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
              if (trailing != null) ...<Widget>[
                const SizedBox(width: FlumusicSpacing.sm),
                trailing!,
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _CatalogFontTile extends StatelessWidget {
  const _CatalogFontTile({
    required this.font,
    required this.isDownloaded,
    required this.isDownloading,
    required this.isSelected,
    required this.onSelect,
    required this.onDownload,
    required this.onDelete,
  });

  final CatalogLyricsFont font;
  final bool isDownloaded;
  final bool isDownloading;
  final bool isSelected;
  final VoidCallback onSelect;
  final VoidCallback onDownload;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    final Widget trailing;
    if (isDownloading) {
      trailing = const Padding(
        padding: EdgeInsets.symmetric(horizontal: 10.0),
        child: SizedBox(
          width: 18.0,
          height: 18.0,
          child: CircularProgressIndicator(strokeWidth: 2.0),
        ),
      );
    } else if (isDownloaded) {
      trailing = Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          if (isSelected) const _ActiveBadge(),
          IconButton(
            key: ValueKey<String>('lyrics_font_delete_${font.id}'),
            tooltip: 'Eliminar ${font.displayName}',
            onPressed: onDelete,
            icon: const Icon(
              CupertinoIcons.trash,
              size: 20.0,
              color: FlumusicColors.onSurfaceVariant,
            ),
          ),
        ],
      );
    } else {
      trailing = TextButton(
        key: ValueKey<String>('lyrics_font_download_${font.id}'),
        onPressed: onDownload,
        child: const Text('Descargar'),
      );
    }

    return _FontSelectionTile(
      key: ValueKey<String>('lyrics_font_tile_${font.id}'),
      title: font.displayName,
      subtitle: font.styleNote != null
          ? '${font.styleNote} · ${font.weightsLabel}'
          : font.weightsLabel,
      badge: 'SIL OFL',
      isSelected: isSelected,
      onTap: isDownloaded ? onSelect : null,
      trailing: trailing,
    );
  }
}

class _ActiveBadge extends StatelessWidget {
  const _ActiveBadge();

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: 8.0,
        vertical: 3.0,
      ),
      decoration: BoxDecoration(
        color: FlumusicColors.accent.withValues(alpha: 0.18),
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(
          color: FlumusicColors.accent.withValues(alpha: 0.45),
        ),
      ),
      child: Text(
        'Activa',
        style: FlumusicTypography.labelSm.copyWith(
          fontSize: 11.0,
          color: FlumusicColors.accent,
        ),
      ),
    );
  }
}
