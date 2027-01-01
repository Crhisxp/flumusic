// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';

/// Metadata describing a configurable lyrics source in Settings.
@immutable
class LyricsSourceDescriptor {
  const LyricsSourceDescriptor({
    required this.id,
    required this.label,
    required this.isWordByWord,
  });

  final String id;
  final String label;
  final bool isWordByWord;

  String get capabilityLabel => isWordByWord ? 'Word by word' : 'Line Synced';
}

/// Canonical list of all 8 lyrics sources supported by the Rust lyrics engine.
const List<LyricsSourceDescriptor> kLyricsSourcesCatalog =
    <LyricsSourceDescriptor>[
  LyricsSourceDescriptor(
    id: 'unison',
    label: 'Unison',
    isWordByWord: true,
  ),
  LyricsSourceDescriptor(
    id: 'better_lyrics',
    label: 'BetterLyrics',
    isWordByWord: true,
  ),
  LyricsSourceDescriptor(
    id: 'lrc_red',
    label: 'lrc.red',
    isWordByWord: true,
  ),
  LyricsSourceDescriptor(
    id: 'lyrics_plus',
    label: 'LyricsPlus',
    isWordByWord: true,
  ),
  LyricsSourceDescriptor(
    id: 'netease',
    label: 'NetEase',
    isWordByWord: true,
  ),
  LyricsSourceDescriptor(
    id: 'kugou',
    label: 'KuGou',
    isWordByWord: true,
  ),
  LyricsSourceDescriptor(
    id: 'lrclib',
    label: 'LRCLIB',
    isWordByWord: false,
  ),
  LyricsSourceDescriptor(
    id: 'youtube_transcript',
    label: 'YouTube Transcript',
    isWordByWord: false,
  ),
];

/// Default ordered provider IDs matching Rust `DEFAULT_LYRICS_PROVIDER_ORDER`.
const List<String> kDefaultLyricsSourcesOrder = <String>[
  'unison',
  'better_lyrics',
  'lrc_red',
  'lyrics_plus',
  'netease',
  'kugou',
  'lrclib',
  'youtube_transcript',
];

LyricsSourceDescriptor? lyricsSourceDescriptorById(String id) {
  final String norm = id.trim().toLowerCase();
  for (final LyricsSourceDescriptor desc in kLyricsSourcesCatalog) {
    if (desc.id == norm) {
      return desc;
    }
  }
  return null;
}

/// Normalizes a user order list so all 8 known providers appear once in order
/// (appending any newly introduced providers at the end).
List<String> normalizeLyricsSourcesOrder(List<String> order) {
  final List<String> result = <String>[];
  for (final String raw in order) {
    final String key = raw.trim().toLowerCase();
    if (lyricsSourceDescriptorById(key) != null && !result.contains(key)) {
      result.add(key);
    }
  }
  for (final String key in kDefaultLyricsSourcesOrder) {
    if (!result.contains(key)) {
      result.add(key);
    }
  }
  return result;
}

/// Callback invoked whenever the user reorders or toggles lyrics sources or
/// changes the `preferWordByWord` setting.
typedef LyricsSourcesChangedCallback = void Function(
  List<String> order,
  List<String> disabledProviders,
  bool preferWordByWord,
);

/// Opens the modal "Fuentes de letras" sheet with drag-and-drop reordering,
/// per-source enable switches, capability badges (`Word by word` vs
/// `Line Synced`), and the `Preferir palabra por palabra` toggle.
Future<void> showLyricsSourcesSheet(
  BuildContext context, {
  required List<String> initialOrder,
  required List<String> initialDisabled,
  required bool initialPreferWordByWord,
  required LyricsSourcesChangedCallback onChanged,
}) {
  return showModalBottomSheet<void>(
    context: context,
    useRootNavigator: true,
    isScrollControlled: true,
    backgroundColor: Colors.transparent,
    builder: (BuildContext sheetContext) {
      return FractionallySizedBox(
        heightFactor: 0.82,
        child: LyricsSourcesSheet(
          initialOrder: initialOrder,
          initialDisabled: initialDisabled,
          initialPreferWordByWord: initialPreferWordByWord,
          onChanged: onChanged,
        ),
      );
    },
  );
}

/// Interactive "Fuentes de letras" panel body (also testable standalone).
class LyricsSourcesSheet extends StatefulWidget {
  const LyricsSourcesSheet({
    super.key,
    required this.initialOrder,
    required this.initialDisabled,
    required this.initialPreferWordByWord,
    required this.onChanged,
  });

  final List<String> initialOrder;
  final List<String> initialDisabled;
  final bool initialPreferWordByWord;
  final LyricsSourcesChangedCallback onChanged;

  @override
  State<LyricsSourcesSheet> createState() => _LyricsSourcesSheetState();
}

class _LyricsSourcesSheetState extends State<LyricsSourcesSheet> {
  late List<String> _order;
  late Set<String> _disabled;
  late bool _preferWordByWord;

  @override
  void initState() {
    super.initState();
    _order = normalizeLyricsSourcesOrder(widget.initialOrder);
    _disabled = widget.initialDisabled
        .map((String e) => e.trim().toLowerCase())
        .where((String id) => lyricsSourceDescriptorById(id) != null)
        .toSet();
    if (_order.every(_disabled.contains) && _order.isNotEmpty) {
      _disabled.remove(_order.first);
    }
    _preferWordByWord = widget.initialPreferWordByWord;
  }

  int get _enabledCount =>
      _order.where((String id) => !_disabled.contains(id)).length;

  void _emit() {
    widget.onChanged(
      List<String>.unmodifiable(_order),
      _order.where(_disabled.contains).toList(growable: false),
      _preferWordByWord,
    );
  }

  void _handleReorderItem(int oldIndex, int newIndex) {
    setState(() {
      final String moved = _order.removeAt(oldIndex);
      _order.insert(newIndex, moved);
    });
    _emit();
  }

  void _handleToggleSource(String id, bool enabled) {
    if (!enabled && _enabledCount <= 1) {
      return;
    }
    setState(() {
      if (enabled) {
        _disabled.remove(id);
      } else {
        _disabled.add(id);
      }
    });
    _emit();
  }

  void _handleTogglePreferWordByWord(bool value) {
    setState(() {
      _preferWordByWord = value;
    });
    _emit();
  }

  @override
  Widget build(BuildContext context) {
    final ThemeData theme = Theme.of(context);
    final bool isLight = theme.brightness == Brightness.light;
    final Color sheetBg = isLight
        ? FlumusicLightColors.surfaceContainerLow
        : FlumusicColors.surfaceContainer;
    final Color cardBg = isLight
        ? FlumusicLightColors.surfaceContainer
        : FlumusicColors.surfaceContainerLow;
    final Color primaryInk =
        isLight ? FlumusicLightColors.onSurface : FlumusicColors.onSurface;
    final Color secondaryInk = isLight
        ? FlumusicLightColors.onSurfaceVariant
        : FlumusicColors.onSurfaceVariant;
    final Color outline =
        isLight ? FlumusicLightColors.outline : FlumusicColors.glassBorder;
    final Color accent = theme.colorScheme.tertiary;

    return SafeArea(
      top: false,
      child: Container(
        key: const ValueKey<String>('settings_lyrics_sources_sheet'),
        margin: const EdgeInsets.all(FlumusicSpacing.sm),
        decoration: BoxDecoration(
          color: sheetBg,
          borderRadius: BorderRadius.circular(FlumusicRadius.xl),
          border: Border.all(color: outline),
        ),
        child: Material(
          type: MaterialType.transparency,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.fromLTRB(
                  FlumusicSpacing.md,
                  FlumusicSpacing.md,
                  FlumusicSpacing.sm,
                  FlumusicSpacing.xs,
                ),
                child: Row(
                  children: <Widget>[
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Text(
                            'Fuentes de letras',
                            style: FlumusicTypography.titleMd.copyWith(
                              color: primaryInk,
                            ),
                          ),
                          const SizedBox(height: 2.0),
                          Text(
                            'Arrastra para priorizar o activa/desactiva fuentes',
                            style: FlumusicTypography.labelSm.copyWith(
                              color: secondaryInk,
                            ),
                          ),
                        ],
                      ),
                    ),
                    IconButton(
                      tooltip: 'Cerrar',
                      onPressed: () => Navigator.of(context).maybePop(),
                      icon: Icon(
                        CupertinoIcons.xmark,
                        size: 18.0,
                        color: secondaryInk,
                      ),
                    ),
                  ],
                ),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(
                  FlumusicSpacing.md,
                  FlumusicSpacing.xs,
                  FlumusicSpacing.md,
                  FlumusicSpacing.sm,
                ),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.md,
                    vertical: FlumusicSpacing.sm,
                  ),
                  decoration: BoxDecoration(
                    color: cardBg,
                    borderRadius: BorderRadius.circular(FlumusicRadius.md),
                    border: Border.all(color: outline),
                  ),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Text(
                              'Preferir palabra por palabra',
                              style: FlumusicTypography.bodyMd.copyWith(
                                color: primaryInk,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            const SizedBox(height: 2.0),
                            Text(
                              'Sigue buscando karaoke si una fuente superior solo devuelve línea por línea',
                              style: FlumusicTypography.labelSm.copyWith(
                                color: secondaryInk,
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(width: FlumusicSpacing.sm),
                      Switch.adaptive(
                        key: const ValueKey<String>(
                          'settings_lyrics_prefer_wbw_switch',
                        ),
                        value: _preferWordByWord,
                        activeThumbColor: FlumusicColors.onSurface,
                        activeTrackColor: accent,
                        onChanged: _handleTogglePreferWordByWord,
                      ),
                    ],
                  ),
                ),
              ),
              Expanded(
                child: ReorderableListView.builder(
                  key: const ValueKey<String>('settings_lyrics_sources_list'),
                  buildDefaultDragHandles: false,
                  padding: const EdgeInsets.fromLTRB(
                    FlumusicSpacing.md,
                    FlumusicSpacing.xs,
                    FlumusicSpacing.md,
                    FlumusicSpacing.md,
                  ),
                  itemCount: _order.length,
                  onReorderItem: _handleReorderItem,
                  itemBuilder: (BuildContext context, int index) {
                    final String id = _order[index];
                    final LyricsSourceDescriptor desc =
                        lyricsSourceDescriptorById(id)!;
                    final bool enabled = !_disabled.contains(id);
                    final bool canDisable = _enabledCount > 1 || !enabled;

                    return Container(
                      key: ValueKey<String>('settings_lyrics_source_row_$id'),
                      margin: const EdgeInsets.only(bottom: FlumusicSpacing.xs),
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.smMd,
                        vertical: FlumusicSpacing.sm,
                      ),
                      decoration: BoxDecoration(
                        color: cardBg,
                        borderRadius: BorderRadius.circular(FlumusicRadius.md),
                        border: Border.all(color: outline),
                      ),
                      child: Row(
                        children: <Widget>[
                          ReorderableDragStartListener(
                            index: index,
                            child: Padding(
                              key: ValueKey<String>(
                                'settings_lyrics_source_drag_$id',
                              ),
                              padding: const EdgeInsets.only(
                                right: FlumusicSpacing.smMd,
                                top: 4.0,
                                bottom: 4.0,
                              ),
                              child: Icon(
                                Icons.drag_handle_rounded,
                                size: 20.0,
                                color: secondaryInk,
                              ),
                            ),
                          ),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                Text(
                                  desc.label,
                                  style: FlumusicTypography.bodyMd.copyWith(
                                    color: enabled
                                        ? primaryInk
                                        : secondaryInk.withValues(alpha: 0.65),
                                    fontWeight: FontWeight.w500,
                                  ),
                                ),
                                const SizedBox(height: 4.0),
                                Container(
                                  key: ValueKey<String>(
                                    'settings_lyrics_source_badge_$id',
                                  ),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 7.0,
                                    vertical: 2.0,
                                  ),
                                  decoration: BoxDecoration(
                                    color: desc.isWordByWord
                                        ? accent.withValues(alpha: 0.16)
                                        : secondaryInk.withValues(alpha: 0.14),
                                    borderRadius: BorderRadius.circular(999.0),
                                  ),
                                  child: Text(
                                    desc.capabilityLabel,
                                    style: FlumusicTypography.labelSm.copyWith(
                                      fontSize: 10.5,
                                      fontWeight: FontWeight.w600,
                                      color: desc.isWordByWord
                                          ? accent
                                          : secondaryInk,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                          Switch.adaptive(
                            key: ValueKey<String>(
                              'settings_lyrics_source_switch_$id',
                            ),
                            value: enabled,
                            activeThumbColor: FlumusicColors.onSurface,
                            activeTrackColor: accent,
                            onChanged: canDisable
                                ? (bool next) => _handleToggleSource(id, next)
                                : null,
                          ),
                        ],
                      ),
                    );
                  },
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
