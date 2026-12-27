// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';

/// Filter categories for [SearchScreen] (`SCR-02`).
enum SearchFilter {
  all,
  tracks,
  artists,
  albums,
}

/// Search screen (`SCR-02`) with glass search bar, filter pills, and results.
class SearchScreen extends StatefulWidget {
  const SearchScreen({
    super.key,
    this.state = FlumusicViewState.empty,
    this.contentPadding = const EdgeInsets.fromLTRB(
      FlumusicSpacing.pageMargin,
      FlumusicSpacing.md,
      FlumusicSpacing.pageMargin,
      FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer,
    ),
    this.isPowerSaveMode = false,
    this.initialQuery = '',
    this.initialFilter = SearchFilter.all,
    this.searchResult,
    this.recentQueries = const <String>[],
    this.errorTitle = 'Search unavailable',
    this.errorMessage =
        'Could not complete your search. Check your connection and retry.',
    this.errorCode,
    this.onQueryChanged,
    this.onClearQuery,
    this.onFilterChanged,
    this.onRetry,
    this.onTrackTap,
    this.onTrackMenuTap,
    this.onArtistTap,
    this.onRecentQueryTap,
  });

  final FlumusicViewState state;
  final EdgeInsetsGeometry contentPadding;
  final bool isPowerSaveMode;
  final String initialQuery;
  final SearchFilter initialFilter;
  final SearchResult? searchResult;
  final List<String> recentQueries;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final ValueChanged<String>? onQueryChanged;
  final VoidCallback? onClearQuery;
  final ValueChanged<SearchFilter>? onFilterChanged;
  final VoidCallback? onRetry;
  final ValueChanged<Track>? onTrackTap;
  final ValueChanged<Track>? onTrackMenuTap;
  final ValueChanged<String>? onArtistTap;
  final ValueChanged<String>? onRecentQueryTap;

  @override
  State<SearchScreen> createState() => _SearchScreenState();
}

class _SearchScreenState extends State<SearchScreen> {
  late final TextEditingController _controller;
  late SearchFilter _selectedFilter;

  @override
  void initState() {
    super.initState();
    _controller = TextEditingController(text: widget.initialQuery);
    _selectedFilter = widget.initialFilter;
  }

  @override
  void didUpdateWidget(covariant SearchScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialQuery != widget.initialQuery &&
        widget.initialQuery != _controller.text) {
      _controller.text = widget.initialQuery;
    }
    if (oldWidget.initialFilter != widget.initialFilter) {
      _selectedFilter = widget.initialFilter;
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _handleClear() {
    _controller.clear();
    setState(() {});
    widget.onQueryChanged?.call('');
    widget.onClearQuery?.call();
  }

  void _handleFilterTap(SearchFilter filter) {
    if (_selectedFilter == filter) {
      return;
    }
    setState(() {
      _selectedFilter = filter;
    });
    widget.onFilterChanged?.call(filter);
  }

  @override
  Widget build(BuildContext context) {
    return ListView(
      padding: widget.contentPadding,
      children: <Widget>[
        _SearchBar(
          controller: _controller,
          isPowerSaveMode: widget.isPowerSaveMode,
          onChanged: (String value) {
            setState(() {});
            widget.onQueryChanged?.call(value);
          },
          onClear: _handleClear,
        ),
        const SizedBox(height: FlumusicSpacing.md),
        _SearchFilterRow(
          selectedFilter: _selectedFilter,
          onFilterSelected: _handleFilterTap,
        ),
        const SizedBox(height: FlumusicSpacing.lg),
        _buildBody(),
      ],
    );
  }

  Widget _buildBody() {
    switch (widget.state) {
      case FlumusicViewState.loading:
        return FlumusicSkeletonList(
          isPowerSaveMode: widget.isPowerSaveMode,
          padding: EdgeInsets.zero,
        );
      case FlumusicViewState.empty:
        final bool hasQuery = _controller.text.trim().isNotEmpty;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            FlumusicEmptyState(
              icon: hasQuery ? Icons.search_off_rounded : Icons.search_rounded,
              title: hasQuery ? 'No results found' : 'Search Flumusic',
              subtitle: hasQuery
                  ? 'Try a different track, artist, or album.'
                  : 'Find tracks, artists, and albums across your providers.',
            ),
            if (!hasQuery && widget.recentQueries.isNotEmpty) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.md),
              const Text(
                'Recent Searches',
                style: FlumusicTypography.labelMd,
              ),
              const SizedBox(height: FlumusicSpacing.sm),
              Wrap(
                spacing: FlumusicSpacing.sm,
                runSpacing: FlumusicSpacing.sm,
                children: widget.recentQueries
                    .map(
                      (String query) => _RecentQueryChip(
                        query: query,
                        onTap: () => widget.onRecentQueryTap?.call(query),
                      ),
                    )
                    .toList(growable: false),
              ),
            ],
          ],
        );
      case FlumusicViewState.error:
        return FlumusicErrorCard(
          title: widget.errorTitle,
          message: widget.errorMessage,
          errorCode: widget.errorCode,
          onRetry: widget.onRetry ?? () {},
          isPowerSaveMode: widget.isPowerSaveMode,
        );
      case FlumusicViewState.active:
        final SearchResult? result = widget.searchResult;
        if (result == null) {
          return const FlumusicEmptyState(
            icon: Icons.search_off_rounded,
            title: 'No results found',
            subtitle: 'Try a different track, artist, or album.',
          );
        }

        final bool showTracks = _selectedFilter == SearchFilter.all ||
            _selectedFilter == SearchFilter.tracks;
        final bool showArtists = _selectedFilter == SearchFilter.all ||
            _selectedFilter == SearchFilter.artists;
        final bool showAlbums = _selectedFilter == SearchFilter.all ||
            _selectedFilter == SearchFilter.albums;

        final List<Track> tracks = showTracks ? result.tracks : const <Track>[];
        final List<String> artists =
            showArtists ? result.artists : const <String>[];
        final List<String> albums =
            showAlbums ? result.albums : const <String>[];

        if (tracks.isEmpty && artists.isEmpty && albums.isEmpty) {
          return const FlumusicEmptyState(
            icon: Icons.search_off_rounded,
            title: 'No results found',
            subtitle: 'Try another filter or search query.',
          );
        }

        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            if (tracks.isNotEmpty) ...<Widget>[
              if (_selectedFilter == SearchFilter.all) ...<Widget>[
                const Text('Tracks', style: FlumusicTypography.headlineMd),
                const SizedBox(height: FlumusicSpacing.sm),
              ],
              ...tracks.map(
                (Track track) => _SearchTrackRow(
                  track: track,
                  onTap: () => widget.onTrackTap?.call(track),
                  onMenuTap: () => widget.onTrackMenuTap?.call(track),
                ),
              ),
              if (artists.isNotEmpty || albums.isNotEmpty)
                const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (artists.isNotEmpty) ...<Widget>[
              const Text('Artists', style: FlumusicTypography.headlineMd),
              const SizedBox(height: FlumusicSpacing.sm),
              ...artists.map(
                (String artist) => _MetadataRow(
                  icon: Icons.person_rounded,
                  label: artist,
                  isCircular: true,
                  onTap: widget.onArtistTap != null
                      ? () => widget.onArtistTap!(artist)
                      : null,
                ),
              ),
              if (albums.isNotEmpty) const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (albums.isNotEmpty) ...<Widget>[
              const Text('Albums', style: FlumusicTypography.headlineMd),
              const SizedBox(height: FlumusicSpacing.sm),
              ...albums.map(
                (String album) => _MetadataRow(
                  icon: Icons.album_rounded,
                  label: album,
                  isCircular: false,
                ),
              ),
            ],
          ],
        );
    }
  }
}

class _SearchBar extends StatelessWidget {
  const _SearchBar({
    required this.controller,
    required this.isPowerSaveMode,
    required this.onChanged,
    required this.onClear,
  });

  final TextEditingController controller;
  final bool isPowerSaveMode;
  final ValueChanged<String> onChanged;
  final VoidCallback onClear;

  @override
  Widget build(BuildContext context) {
    return GlassSurface(
      borderRadius: FlumusicRadius.base,
      useBlur: false,
      isPowerSaveMode: isPowerSaveMode,
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.md,
        vertical: FlumusicSpacing.xs,
      ),
      child: Row(
        children: <Widget>[
          const Icon(
            Icons.search_rounded,
            color: FlumusicColors.onSurfaceVariant,
          ),
          const SizedBox(width: FlumusicSpacing.sm),
          Expanded(
            child: TextField(
              controller: controller,
              style: FlumusicTypography.bodyMd,
              onChanged: onChanged,
              decoration: InputDecoration(
                hintText: 'Search tracks, artists, albums',
                hintStyle: FlumusicTypography.bodyMd.copyWith(
                  color: FlumusicColors.muted,
                ),
                border: InputBorder.none,
                isDense: true,
              ),
            ),
          ),
          if (controller.text.isNotEmpty)
            IconButton(
              icon: const Icon(Icons.close_rounded),
              tooltip: 'Clear search',
              onPressed: onClear,
            ),
        ],
      ),
    );
  }
}

class _SearchFilterRow extends StatelessWidget {
  const _SearchFilterRow({
    required this.selectedFilter,
    required this.onFilterSelected,
  });

  final SearchFilter selectedFilter;
  final ValueChanged<SearchFilter> onFilterSelected;

  static String _labelFor(SearchFilter filter) {
    switch (filter) {
      case SearchFilter.all:
        return 'All';
      case SearchFilter.tracks:
        return 'Tracks';
      case SearchFilter.artists:
        return 'Artists';
      case SearchFilter.albums:
        return 'Albums';
    }
  }

  @override
  Widget build(BuildContext context) {
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: SearchFilter.values.map((SearchFilter filter) {
          final bool isSelected = filter == selectedFilter;
          return Padding(
            padding: const EdgeInsets.only(right: FlumusicSpacing.sm),
            child: Material(
              type: MaterialType.transparency,
              child: InkWell(
                borderRadius: BorderRadius.circular(FlumusicRadius.full),
                onTap: () => onFilterSelected(filter),
                child: AnimatedContainer(
                  duration: FlumusicMotion.stateChange,
                  curve: FlumusicMotion.stateChangeCurve,
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.md,
                    vertical: FlumusicSpacing.sm,
                  ),
                  decoration: BoxDecoration(
                    color: isSelected
                        ? FlumusicColors.primary
                        : FlumusicColors.surfaceContainerLow,
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    border: isSelected
                        ? null
                        : Border.all(color: FlumusicColors.glassBorder),
                  ),
                  child: Text(
                    _labelFor(filter),
                    style: FlumusicTypography.labelMd.copyWith(
                      color: isSelected
                          ? FlumusicColors.onPrimary
                          : FlumusicColors.onSurfaceVariant,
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

class _RecentQueryChip extends StatelessWidget {
  const _RecentQueryChip({
    required this.query,
    required this.onTap,
  });

  final String query;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.md,
            vertical: FlumusicSpacing.sm,
          ),
          decoration: BoxDecoration(
            color: FlumusicColors.surfaceContainerLow,
            borderRadius: BorderRadius.circular(FlumusicRadius.full),
            border: Border.all(color: FlumusicColors.glassBorder),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              const Icon(
                Icons.history_rounded,
                size: 16.0,
                color: FlumusicColors.onSurfaceVariant,
              ),
              const SizedBox(width: FlumusicSpacing.xs + 2.0),
              Text(
                query,
                style: FlumusicTypography.bodySm.copyWith(
                  color: FlumusicColors.onSurface,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SearchTrackRow extends StatelessWidget {
  const _SearchTrackRow({
    required this.track,
    required this.onTap,
    required this.onMenuTap,
  });

  final Track track;
  final VoidCallback onTap;
  final VoidCallback onMenuTap;

  @override
  Widget build(BuildContext context) {
    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
          child: Row(
            children: <Widget>[
              _TrackArtwork(artworkUrl: track.artworkUrl),
              const SizedBox(width: FlumusicSpacing.md),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      track.title,
                      style: FlumusicTypography.titleMd,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    Text(
                      track.artist,
                      style: FlumusicTypography.bodySm,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              Text(
                _formatDuration(track.durationMs),
                style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
              ),
              IconButton(
                icon: const Icon(Icons.more_vert_rounded),
                tooltip: 'More options',
                onPressed: onMenuTap,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _MetadataRow extends StatelessWidget {
  const _MetadataRow({
    required this.icon,
    required this.label,
    required this.isCircular,
    this.onTap,
  });

  final IconData icon;
  final String label;
  final bool isCircular;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final Widget content = Padding(
      padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
      child: Row(
        children: <Widget>[
          Container(
            width: 48.0,
            height: 48.0,
            decoration: BoxDecoration(
              color: FlumusicColors.surfaceContainer,
              borderRadius: BorderRadius.circular(
                isCircular ? FlumusicRadius.full : FlumusicRadius.sm,
              ),
            ),
            child: Icon(
              icon,
              color: FlumusicColors.onSurfaceVariant,
            ),
          ),
          const SizedBox(width: FlumusicSpacing.md),
          Expanded(
            child: Text(
              label,
              style: FlumusicTypography.titleMd,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    );

    if (onTap == null) {
      return content;
    }

    return Semantics(
      button: true,
      label: label,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          onTap: onTap,
          child: content,
        ),
      ),
    );
  }
}

class _TrackArtwork extends StatelessWidget {
  const _TrackArtwork({required this.artworkUrl});

  final String? artworkUrl;

  @override
  Widget build(BuildContext context) {
    final String? url = artworkUrl;
    return ClipRRect(
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: SizedBox(
        width: 48.0,
        height: 48.0,
        child: url == null || url.isEmpty
            ? const _ArtworkPlaceholder()
            : Image.network(
                url,
                fit: BoxFit.cover,
                errorBuilder: (
                  BuildContext context,
                  Object error,
                  StackTrace? stackTrace,
                ) =>
                    const _ArtworkPlaceholder(),
              ),
      ),
    );
  }
}

class _ArtworkPlaceholder extends StatelessWidget {
  const _ArtworkPlaceholder();

  @override
  Widget build(BuildContext context) {
    return Container(
      color: FlumusicColors.surfaceContainer,
      alignment: Alignment.center,
      child: const Icon(
        Icons.music_note_rounded,
        color: FlumusicColors.onSurfaceVariant,
        size: 22.0,
      ),
    );
  }
}

String _formatDuration(BigInt durationMs) {
  final int totalSeconds = (durationMs ~/ BigInt.from(1000)).toInt();
  final int minutes = totalSeconds ~/ 60;
  final int seconds = totalSeconds % 60;
  final String paddedSeconds = seconds.toString().padLeft(2, '0');
  return '$minutes:$paddedSeconds';
}
