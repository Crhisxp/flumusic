import 'dart:math' as math;

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/artwork_image.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';

/// Filter categories for [SearchScreen] (`SCR-02`).
enum SearchFilter {
  all,
  tracks,
  artists,
  albums,
  videos,
}

/// Genre or mood browse card displayed in the empty state of [SearchScreen].
class SearchGenreItem {
  const SearchGenreItem({
    required this.label,
    required this.query,
    required this.icon,
    required this.gradientColors,
  });

  final String label;
  final String query;
  final IconData icon;
  final List<Color> gradientColors;
}

/// Curated 12 genres and moods shown when the search input is empty, backed by
/// the 6-tone [FlumusicGenreTones] obsidian token palette.
const List<SearchGenreItem> kSearchGenres = <SearchGenreItem>[
  SearchGenreItem(
    label: 'Pop',
    query: 'Pop',
    icon: CupertinoIcons.star_fill,
    gradientColors: FlumusicGenreTones.rose,
  ),
  SearchGenreItem(
    label: 'Rock',
    query: 'Rock',
    icon: CupertinoIcons.bolt_fill,
    gradientColors: FlumusicGenreTones.crimson,
  ),
  SearchGenreItem(
    label: 'Hip-Hop / Rap',
    query: 'Hip-Hop / Rap',
    icon: CupertinoIcons.mic_fill,
    gradientColors: FlumusicGenreTones.amber,
  ),
  SearchGenreItem(
    label: 'Latina / Reggaetón',
    query: 'Latina / Reggaetón',
    icon: CupertinoIcons.flame_fill,
    gradientColors: FlumusicGenreTones.crimson,
  ),
  SearchGenreItem(
    label: 'Electrónica',
    query: 'Electrónica',
    icon: CupertinoIcons.waveform,
    gradientColors: FlumusicGenreTones.teal,
  ),
  SearchGenreItem(
    label: 'Indie / Alternativo',
    query: 'Indie / Alternativo',
    icon: CupertinoIcons.music_albums_fill,
    gradientColors: FlumusicGenreTones.emerald,
  ),
  SearchGenreItem(
    label: 'R&B / Soul',
    query: 'R&B / Soul',
    icon: CupertinoIcons.moon_stars_fill,
    gradientColors: FlumusicGenreTones.indigo,
  ),
  SearchGenreItem(
    label: 'Baladas',
    query: 'Baladas',
    icon: CupertinoIcons.heart_fill,
    gradientColors: FlumusicGenreTones.rose,
  ),
  SearchGenreItem(
    label: 'Relax / Lo-fi',
    query: 'Relax / Lo-fi',
    icon: CupertinoIcons.headphones,
    gradientColors: FlumusicGenreTones.indigo,
  ),
  SearchGenreItem(
    label: 'Entrenamiento',
    query: 'Entrenamiento',
    icon: CupertinoIcons.sportscourt_fill,
    gradientColors: FlumusicGenreTones.emerald,
  ),
  SearchGenreItem(
    label: 'Focus',
    query: 'Focus',
    icon: CupertinoIcons.scope,
    gradientColors: FlumusicGenreTones.teal,
  ),
  SearchGenreItem(
    label: 'Jazz',
    query: 'Jazz',
    icon: CupertinoIcons.music_note,
    gradientColors: FlumusicGenreTones.amber,
  ),
];

/// Search screen (`SCR-02`) with glass search bar, filter pills, and grouped
/// YouTube Music / Spotify style results.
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
    this.musicSearchResult,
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
    this.onArtistItemTap,
    this.onAlbumTap,
    this.onVideoTap,
    this.onRecentQueryTap,
    this.onGenreTap,
    this.remoteGenres = const <MusicGenreCategory>[],
    this.activeGenreLabel,
    this.genreBrowseResult,
    this.genreBrowseState = FlumusicViewState.empty,
    this.genreBrowseErrorMessage,
    this.onGenreBrowseTap,
    this.onCloseGenreBrowse,
    this.onRetryGenreBrowse,
    this.onGenrePlaylistTap,
  });

  final FlumusicViewState state;
  final EdgeInsetsGeometry contentPadding;
  final bool isPowerSaveMode;
  final String initialQuery;
  final SearchFilter initialFilter;
  final SearchResult? searchResult;
  final MusicSearchResult? musicSearchResult;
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
  final ValueChanged<ArtistSearchItem>? onArtistItemTap;
  final ValueChanged<AlbumSearchItem>? onAlbumTap;
  final ValueChanged<Track>? onVideoTap;
  final ValueChanged<String>? onRecentQueryTap;
  final ValueChanged<String>? onGenreTap;
  final List<MusicGenreCategory> remoteGenres;
  final String? activeGenreLabel;
  final GenreBrowseResult? genreBrowseResult;
  final FlumusicViewState genreBrowseState;
  final String? genreBrowseErrorMessage;
  final void Function(String label, {String? params})? onGenreBrowseTap;
  final VoidCallback? onCloseGenreBrowse;
  final VoidCallback? onRetryGenreBrowse;
  final ValueChanged<GenrePlaylistItem>? onGenrePlaylistTap;

  @override
  State<SearchScreen> createState() => _SearchScreenState();
}

class _SearchScreenState extends State<SearchScreen> {
  late final TextEditingController _controller;
  late SearchFilter _selectedFilter;
  bool _hasQueryText = false;

  @override
  void initState() {
    super.initState();
    _controller = TextEditingController(text: widget.initialQuery);
    _selectedFilter = widget.initialFilter;
    _hasQueryText = widget.initialQuery.trim().isNotEmpty;
  }

  @override
  void didUpdateWidget(covariant SearchScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if ((oldWidget.initialQuery != widget.initialQuery ||
            (_controller.text.isEmpty && widget.initialQuery.trim().isNotEmpty)) &&
        widget.initialQuery != _controller.text) {
      _controller.text = widget.initialQuery;
      _hasQueryText = widget.initialQuery.trim().isNotEmpty;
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
    if (_hasQueryText) {
      setState(() {
        _hasQueryText = false;
      });
    }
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

  String? _matchRemoteParams(String label) {
    final String normalized = label.trim().toLowerCase();
    for (final MusicGenreCategory category in widget.remoteGenres) {
      if (category.title.trim().toLowerCase() == normalized) {
        return category.params;
      }
    }
    return null;
  }

  void _handleGenreTap(SearchGenreItem genre) {
    if (widget.onGenreBrowseTap != null) {
      widget.onGenreBrowseTap!(
        genre.label,
        params: _matchRemoteParams(genre.label),
      );
      return;
    }
    _controller.value = TextEditingValue(
      text: genre.query,
      selection: TextSelection.collapsed(offset: genre.query.length),
    );
    setState(() {});
    final ValueChanged<String>? handler =
        widget.onGenreTap ?? widget.onQueryChanged;
    handler?.call(genre.query);
  }

  @override
  Widget build(BuildContext context) {
    final bool hasText = _controller.text.trim().isNotEmpty;
    final bool showGenreBrowse = widget.activeGenreLabel != null && !hasText;
    final bool hasActiveResults = widget.state == FlumusicViewState.active &&
        (widget.musicSearchResult != null || widget.searchResult != null);
    final bool showFilters = !showGenreBrowse && (hasText || hasActiveResults);
    final EdgeInsets resolvedPadding =
        widget.contentPadding.resolve(Directionality.of(context));
    final double keyboardInset = MediaQuery.viewInsetsOf(context).bottom;
    final double listBottomPadding = math.max(
      resolvedPadding.bottom,
      keyboardInset + FlumusicSpacing.md,
    );

    return Column(
      children: <Widget>[
        SafeArea(
          key: const ValueKey<String>('search_header_safe_area'),
          bottom: false,
          child: Padding(
            padding: EdgeInsets.fromLTRB(
              resolvedPadding.left,
              FlumusicSpacing.md,
              resolvedPadding.right,
              showFilters ? FlumusicSpacing.smMd : FlumusicSpacing.md,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                _SearchBar(
                  controller: _controller,
                  isPowerSaveMode: widget.isPowerSaveMode,
                  onChanged: (String value) {
                    final bool nextHasText = value.trim().isNotEmpty;
                    if (nextHasText != _hasQueryText) {
                      setState(() {
                        _hasQueryText = nextHasText;
                      });
                    }
                    widget.onQueryChanged?.call(value);
                  },
                  onClear: _handleClear,
                ),
                if (showFilters) ...<Widget>[
                  const SizedBox(height: FlumusicSpacing.md),
                  _SearchFilterRow(
                    selectedFilter: _selectedFilter,
                    isPowerSaveMode: widget.isPowerSaveMode,
                    onFilterSelected: _handleFilterTap,
                  ),
                ],
              ],
            ),
          ),
        ),
        Expanded(
          child: ListView(
            key: ValueKey<String>(
              showGenreBrowse
                  ? 'search_genre_browse_list_${widget.activeGenreLabel}'
                  : 'search_results_list',
            ),
            keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
            padding: EdgeInsets.fromLTRB(
              resolvedPadding.left,
              0.0,
              resolvedPadding.right,
              listBottomPadding,
            ),
            children: <Widget>[
              if (showGenreBrowse) _buildGenreBrowseView() else _buildBody(),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildGenreBrowseView() {
    final GenreBrowseResult? result = widget.genreBrowseResult;
    final String title = (result != null && result.title.trim().isNotEmpty)
        ? result.title
        : (widget.activeGenreLabel ?? '');
    final bool usedFallback = result?.usedFallbackSearch == true;

    Widget content;
    switch (widget.genreBrowseState) {
      case FlumusicViewState.loading:
        content = FlumusicSkeletonList(
          isPowerSaveMode: widget.isPowerSaveMode,
          padding: EdgeInsets.zero,
        );
      case FlumusicViewState.error:
        content = FlumusicErrorCard(
          title: 'No se pudo cargar el género',
          message: widget.genreBrowseErrorMessage ??
              'Comprueba tu conexión e inténtalo de nuevo.',
          onRetry: widget.onRetryGenreBrowse ?? () {},
          isPowerSaveMode: widget.isPowerSaveMode,
        );
      case FlumusicViewState.empty:
        content = const FlumusicEmptyState(
          icon: CupertinoIcons.slash_circle,
          title: 'Sin contenido para este género',
          subtitle: 'Prueba con otro género o realiza una búsqueda.',
        );
      case FlumusicViewState.active:
        if (result == null ||
            (result.playlists.isEmpty &&
                result.songs.isEmpty &&
                result.albums.isEmpty)) {
          content = const FlumusicEmptyState(
            icon: CupertinoIcons.slash_circle,
            title: 'Sin contenido para este género',
            subtitle: 'Prueba con otro género o realiza una búsqueda.',
          );
        } else {
          content = Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              if (result.playlists.isNotEmpty) ...<Widget>[
                const Text(
                  'Playlists y mixes',
                  style: FlumusicTypography.headlineMd,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                SizedBox(
                  height: 186.0,
                  child: ListView.separated(
                    scrollDirection: Axis.horizontal,
                    itemCount: result.playlists.length,
                    separatorBuilder: (_, __) =>
                        const SizedBox(width: FlumusicSpacing.sm + 4.0),
                    itemBuilder: (BuildContext context, int index) {
                      final GenrePlaylistItem playlist =
                          result.playlists[index];
                      return _GenrePlaylistCard(
                        playlist: playlist,
                        onTap: widget.onGenrePlaylistTap != null
                            ? () => widget.onGenrePlaylistTap!(playlist)
                            : null,
                      );
                    },
                  ),
                ),
                if (result.songs.isNotEmpty || result.albums.isNotEmpty)
                  const SizedBox(height: FlumusicSpacing.lg),
              ],
              if (result.songs.isNotEmpty) ...<Widget>[
                const Text(
                  'Canciones destacadas',
                  style: FlumusicTypography.headlineMd,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                ...result.songs.map(
                  (Track track) => _SearchTrackRow(
                    track: track,
                    onTap: () => widget.onTrackTap?.call(track),
                    onMenuTap: () => widget.onTrackMenuTap?.call(track),
                  ),
                ),
                if (result.albums.isNotEmpty)
                  const SizedBox(height: FlumusicSpacing.lg),
              ],
              if (result.albums.isNotEmpty) ...<Widget>[
                const Text(
                  'Álbumes',
                  style: FlumusicTypography.headlineMd,
                ),
                const SizedBox(height: FlumusicSpacing.sm),
                ...result.albums.map(
                  (AlbumSearchItem album) => _AlbumSearchRow(
                    album: album,
                    onTap: widget.onAlbumTap != null
                        ? () => widget.onAlbumTap!(album)
                        : null,
                  ),
                ),
              ],
            ],
          );
        }
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            IconButton(
              key: const ValueKey<String>('genre_browse_back_button'),
              icon: const Icon(CupertinoIcons.chevron_back),
              tooltip: 'Volver a géneros',
              onPressed: widget.onCloseGenreBrowse,
            ),
            const SizedBox(width: FlumusicSpacing.xs),
            Expanded(
              child: Text(
                title,
                style: FlumusicTypography.headlineMd,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            if (usedFallback) ...<Widget>[
              const SizedBox(width: FlumusicSpacing.sm),
              const _KindBadge(label: 'Búsqueda'),
            ],
          ],
        ),
        const SizedBox(height: FlumusicSpacing.md),
        content,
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
        if (hasQuery) {
          return const FlumusicEmptyState(
            icon: CupertinoIcons.search,
            title: 'No results found',
            subtitle: 'Try a different track, artist, or album.',
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            if (widget.recentQueries.isNotEmpty) ...<Widget>[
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
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            const Text(
              'Géneros y estados de ánimo',
              style: FlumusicTypography.headlineMd,
            ),
            const SizedBox(height: FlumusicSpacing.sm),
            GridView.builder(
              key: const ValueKey<String>('search_genres_grid'),
              shrinkWrap: true,
              physics: const NeverScrollableScrollPhysics(),
              itemCount: kSearchGenres.length,
              gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                crossAxisCount: 2,
                mainAxisSpacing: FlumusicSpacing.sm,
                crossAxisSpacing: FlumusicSpacing.sm,
                childAspectRatio: 2.35,
              ),
              itemBuilder: (BuildContext context, int index) {
                final SearchGenreItem genre = kSearchGenres[index];
                return _GenreCard(
                  genre: genre,
                  isPowerSaveMode: widget.isPowerSaveMode,
                  onTap: () => _handleGenreTap(genre),
                );
              },
            ),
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
        final MusicSearchResult? musicResult = widget.musicSearchResult;
        if (musicResult != null) {
          return _buildMusicResults(musicResult);
        }

        final SearchResult? result = widget.searchResult;
        if (result == null) {
          return const FlumusicEmptyState(
            icon: CupertinoIcons.search,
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
            icon: CupertinoIcons.search,
            title: 'No results found',
            subtitle: 'Try another filter or search query.',
          );
        }

        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            if (tracks.isNotEmpty) ...<Widget>[
              if (_selectedFilter == SearchFilter.all) ...<Widget>[
                const Text('Canciones', style: FlumusicTypography.headlineMd),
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
              const Text('Artistas', style: FlumusicTypography.headlineMd),
              const SizedBox(height: FlumusicSpacing.sm),
              ...artists.map(
                (String artist) => _MetadataRow(
                  icon: CupertinoIcons.person_fill,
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
              const Text('Álbumes', style: FlumusicTypography.headlineMd),
              const SizedBox(height: FlumusicSpacing.sm),
              ...albums.map(
                (String album) => _MetadataRow(
                  icon: CupertinoIcons.music_albums_fill,
                  label: album,
                  isCircular: false,
                ),
              ),
            ],
          ],
        );
    }
  }

  Widget _buildMusicResults(MusicSearchResult result) {
    final bool isAll = _selectedFilter == SearchFilter.all;
    final TopSearchResult? topResult = isAll ? result.topResult : null;
    final List<ArtistSearchItem> artists =
        (isAll || _selectedFilter == SearchFilter.artists)
            ? result.artists
            : const <ArtistSearchItem>[];
    final List<Track> songs = (isAll || _selectedFilter == SearchFilter.tracks)
        ? result.songs
        : const <Track>[];
    final List<AlbumSearchItem> albums =
        (isAll || _selectedFilter == SearchFilter.albums)
            ? result.albums
            : const <AlbumSearchItem>[];
    final List<Track> videos = (isAll || _selectedFilter == SearchFilter.videos)
        ? result.videos
        : const <Track>[];

    final bool isEmpty = topResult == null &&
        artists.isEmpty &&
        songs.isEmpty &&
        albums.isEmpty &&
        videos.isEmpty;
    if (isEmpty) {
      return const FlumusicEmptyState(
        icon: CupertinoIcons.search,
        title: 'No results found',
        subtitle: 'Prueba con otro filtro o búsqueda.',
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        if (topResult != null) ...<Widget>[
          const Text(
            'Resultado principal',
            style: FlumusicTypography.headlineMd,
          ),
          const SizedBox(height: FlumusicSpacing.sm),
          _TopResultCard(
            topResult: topResult,
            isPowerSaveMode: widget.isPowerSaveMode,
            onTap: () => _handleTopResultTap(topResult),
          ),
          const SizedBox(height: FlumusicSpacing.lg),
        ],
        if (songs.isNotEmpty) ...<Widget>[
          const Text('Canciones', style: FlumusicTypography.headlineMd),
          const SizedBox(height: FlumusicSpacing.sm),
          ...songs.map(
            (Track track) => _SearchTrackRow(
              track: track,
              onTap: () => widget.onTrackTap?.call(track),
              onMenuTap: () => widget.onTrackMenuTap?.call(track),
            ),
          ),
          if (artists.isNotEmpty || albums.isNotEmpty || videos.isNotEmpty)
            const SizedBox(height: FlumusicSpacing.lg),
        ],
        if (artists.isNotEmpty) ...<Widget>[
          const Text('Artistas', style: FlumusicTypography.headlineMd),
          const SizedBox(height: FlumusicSpacing.sm),
          ...artists.map(
            (ArtistSearchItem artist) => _ArtistSearchRow(
              artist: artist,
              onTap: () => _handleArtistItemTap(artist),
            ),
          ),
          if (albums.isNotEmpty || videos.isNotEmpty)
            const SizedBox(height: FlumusicSpacing.lg),
        ],
        if (albums.isNotEmpty) ...<Widget>[
          const Text('Álbumes', style: FlumusicTypography.headlineMd),
          const SizedBox(height: FlumusicSpacing.sm),
          ...albums.map(
            (AlbumSearchItem album) => _AlbumSearchRow(
              album: album,
              onTap: widget.onAlbumTap != null
                  ? () => widget.onAlbumTap!(album)
                  : null,
            ),
          ),
          if (videos.isNotEmpty) const SizedBox(height: FlumusicSpacing.lg),
        ],
        if (videos.isNotEmpty) ...<Widget>[
          Text(
            'Videos',
            style: isAll
                ? FlumusicTypography.labelMd.copyWith(
                    color: Theme.of(context).colorScheme.onSurfaceVariant,
                  )
                : FlumusicTypography.headlineMd,
          ),
          const SizedBox(height: FlumusicSpacing.sm),
          ...videos.map(
            (Track video) => _SearchVideoRow(
              video: video,
              isSecondary: isAll,
              onTap: () {
                if (widget.onVideoTap != null) {
                  widget.onVideoTap!(video);
                } else {
                  widget.onTrackTap?.call(video);
                }
              },
            ),
          ),
        ],
      ],
    );
  }

  void _handleArtistItemTap(ArtistSearchItem artist) {
    if (widget.onArtistItemTap != null) {
      widget.onArtistItemTap!(artist);
    } else {
      widget.onArtistTap?.call(artist.name);
    }
  }

  void _handleTopResultTap(TopSearchResult topResult) {
    switch (topResult.kind) {
      case MusicSearchItemKind.artist:
        final ArtistSearchItem? artist = topResult.artist;
        if (artist != null) {
          _handleArtistItemTap(artist);
        } else {
          widget.onArtistTap?.call(topResult.title);
        }
      case MusicSearchItemKind.album:
        final AlbumSearchItem? album = topResult.album;
        if (album != null) {
          widget.onAlbumTap?.call(album);
        }
      case MusicSearchItemKind.song:
        final Track? track = topResult.track;
        if (track != null) {
          widget.onTrackTap?.call(track);
        }
      case MusicSearchItemKind.video:
        final Track? video = topResult.track;
        if (video != null) {
          if (widget.onVideoTap != null) {
            widget.onVideoTap!(video);
          } else {
            widget.onTrackTap?.call(video);
          }
        }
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
    final ColorScheme scheme = Theme.of(context).colorScheme;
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
          Icon(
            CupertinoIcons.search,
            color: scheme.onSurfaceVariant,
          ),
          const SizedBox(width: FlumusicSpacing.sm),
          Expanded(
            child: TextField(
              controller: controller,
              style: FlumusicTypography.bodyMd.copyWith(
                color: scheme.onSurface,
              ),
              onChanged: onChanged,
              decoration: InputDecoration(
                hintText: 'Search tracks, artists, albums',
                hintStyle: FlumusicTypography.bodyMd.copyWith(
                  color: scheme.onSurfaceVariant.withValues(alpha: 0.72),
                ),
                border: InputBorder.none,
                isDense: true,
              ),
            ),
          ),
          ValueListenableBuilder<TextEditingValue>(
            valueListenable: controller,
            builder: (BuildContext context, TextEditingValue value, _) {
              if (value.text.isEmpty) {
                return const SizedBox.shrink();
              }
              return IconButton(
                icon: Icon(CupertinoIcons.xmark, color: scheme.onSurfaceVariant),
                tooltip: 'Clear search',
                onPressed: onClear,
              );
            },
          ),
        ],
      ),
    );
  }
}

class _SearchFilterRow extends StatelessWidget {
  const _SearchFilterRow({
    required this.selectedFilter,
    required this.isPowerSaveMode,
    required this.onFilterSelected,
  });

  final SearchFilter selectedFilter;
  final bool isPowerSaveMode;
  final ValueChanged<SearchFilter> onFilterSelected;

  static String _labelFor(SearchFilter filter) {
    switch (filter) {
      case SearchFilter.all:
        return 'Todo';
      case SearchFilter.tracks:
        return 'Canciones';
      case SearchFilter.artists:
        return 'Artistas';
      case SearchFilter.albums:
        return 'Álbumes';
      case SearchFilter.videos:
        return 'Videos';
    }
  }

  @override
  Widget build(BuildContext context) {
    final bool isLiquid =
        FlumusicVisualStyleScope.of(context).usesGlass && !isPowerSaveMode;
    final ThemeData theme = Theme.of(context);
    final ColorScheme scheme = theme.colorScheme;
    final bool isLight = theme.brightness == Brightness.light;
    return SingleChildScrollView(
      key: const ValueKey<String>('search_filter_row'),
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
                        ? scheme.primary
                        : (isLight
                            ? scheme.surfaceContainerLow
                            : (isLiquid
                                ? scheme.surfaceContainer
                                    .withValues(alpha: 0.62)
                                : scheme.surfaceContainerLow)),
                    gradient: (!isSelected && isLiquid && !isLight)
                        ? LinearGradient(
                            begin: Alignment.topLeft,
                            end: Alignment.bottomRight,
                            colors: <Color>[
                              Colors.white.withValues(alpha: 0.09),
                              Colors.white.withValues(alpha: 0.03),
                            ],
                          )
                        : null,
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    border: isSelected
                        ? null
                        : Border.all(
                            color: isLight
                                ? scheme.outline
                                : Colors.white
                                    .withValues(alpha: isLiquid ? 0.16 : 0.09),
                            width: 0.75,
                          ),
                  ),
                  child: Text(
                    _labelFor(filter),
                    style: FlumusicTypography.labelMd.copyWith(
                      color: isSelected
                          ? scheme.onPrimary
                          : scheme.onSurfaceVariant,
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
    final ColorScheme scheme = Theme.of(context).colorScheme;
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
            color: scheme.surfaceContainerLow,
            borderRadius: BorderRadius.circular(FlumusicRadius.full),
            border: Border.all(color: scheme.outline),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(
                CupertinoIcons.clock,
                size: 16.0,
                color: scheme.onSurfaceVariant,
              ),
              const SizedBox(width: FlumusicSpacing.xs + 2.0),
              Text(
                query,
                style: FlumusicTypography.bodySm.copyWith(
                  color: scheme.onSurface,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _GenreCard extends StatelessWidget {
  const _GenreCard({
    required this.genre,
    required this.isPowerSaveMode,
    required this.onTap,
  });

  final SearchGenreItem genre;
  final bool isPowerSaveMode;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final bool isLiquid =
        FlumusicVisualStyleScope.of(context).usesGlass && !isPowerSaveMode;
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.base);
    return Semantics(
      button: true,
      label: genre.label,
      child: Material(
        type: MaterialType.transparency,
        child: Ink(
          decoration: BoxDecoration(
            borderRadius: radius,
            border: Border.all(
              color: Colors.white.withValues(alpha: isLiquid ? 0.16 : 0.09),
              width: 0.75,
            ),
            gradient: LinearGradient(
              begin: Alignment.topLeft,
              end: Alignment.bottomRight,
              colors: genre.gradientColors,
            ),
          ),
          child: InkWell(
            borderRadius: radius,
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: FlumusicSpacing.md - 2.0,
                vertical: FlumusicSpacing.sm,
              ),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      genre.label,
                      style: FlumusicTypography.titleMd.copyWith(
                        fontSize: 13.5,
                        height: 1.2,
                        color: FlumusicColors.onSurface,
                      ),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  const SizedBox(width: FlumusicSpacing.xs),
                  Icon(
                    genre.icon,
                    size: 20.0,
                    color: FlumusicColors.onSurface.withValues(alpha: 0.72),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _GenrePlaylistCard extends StatelessWidget {
  const _GenrePlaylistCard({
    required this.playlist,
    this.onTap,
  });

  final GenrePlaylistItem playlist;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      label: playlist.title,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          onTap: onTap,
          child: SizedBox(
            width: 132.0,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                _SquareSearchArtwork(
                  artworkUrl: playlist.artworkUrl,
                  size: 132.0,
                  fallbackIcon: CupertinoIcons.music_note_list,
                ),
                const SizedBox(height: FlumusicSpacing.xs + 2.0),
                Text(
                  playlist.title,
                  style: FlumusicTypography.titleMd.copyWith(fontSize: 13.5),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                if (playlist.subtitle.trim().isNotEmpty)
                  Text(
                    playlist.subtitle,
                    style: FlumusicTypography.bodySm,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
              ],
            ),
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
                icon: const Icon(CupertinoIcons.ellipsis),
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
    final ColorScheme scheme = Theme.of(context).colorScheme;
    final Widget content = Padding(
      padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
      child: Row(
        children: <Widget>[
          Container(
            width: 48.0,
            height: 48.0,
            decoration: BoxDecoration(
              color: scheme.surfaceContainer,
              borderRadius: BorderRadius.circular(
                isCircular ? FlumusicRadius.full : FlumusicRadius.sm,
              ),
            ),
            child: Icon(
              icon,
              color: scheme.onSurfaceVariant,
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
            : FlumusicNetworkImage(
                url: url,
                logicalCacheWidth: 48.0,
                logicalCacheHeight: 48.0,
                maxCacheExtent: 168,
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

class _TopResultCard extends StatelessWidget {
  const _TopResultCard({
    required this.topResult,
    required this.isPowerSaveMode,
    required this.onTap,
  });

  final TopSearchResult topResult;
  final bool isPowerSaveMode;
  final VoidCallback onTap;

  static String _badgeLabel(MusicSearchItemKind kind) {
    switch (kind) {
      case MusicSearchItemKind.artist:
        return 'Artista';
      case MusicSearchItemKind.song:
        return 'Canción';
      case MusicSearchItemKind.album:
        return 'Álbum';
      case MusicSearchItemKind.video:
        return 'Video';
    }
  }

  @override
  Widget build(BuildContext context) {
    final String? artworkUrl = topResult.artworkUrl ??
        topResult.artist?.avatarUrl ??
        topResult.album?.artworkUrl ??
        topResult.track?.artworkUrl;

    final Widget media;
    switch (topResult.kind) {
      case MusicSearchItemKind.artist:
        media = _CircularArtistAvatar(avatarUrl: artworkUrl, size: 64.0);
      case MusicSearchItemKind.video:
        media = _VideoThumbnail(thumbnailUrl: artworkUrl, width: 96.0, height: 54.0);
      case MusicSearchItemKind.song:
      case MusicSearchItemKind.album:
        media = _SquareSearchArtwork(
          artworkUrl: artworkUrl,
          size: 64.0,
          fallbackIcon: topResult.kind == MusicSearchItemKind.album
              ? CupertinoIcons.music_albums_fill
              : CupertinoIcons.music_note,
        );
    }

    return Semantics(
      button: true,
      label: '${_badgeLabel(topResult.kind)} ${topResult.title}',
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          key: const ValueKey<String>('search_top_result_card'),
          borderRadius: BorderRadius.circular(FlumusicRadius.lg),
          onTap: onTap,
          child: GlassSurface(
            borderRadius: FlumusicRadius.lg,
            useBlur: false,
            isPowerSaveMode: isPowerSaveMode,
            padding: const EdgeInsets.all(FlumusicSpacing.md),
            child: Row(
              children: <Widget>[
                media,
                const SizedBox(width: FlumusicSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      _KindBadge(label: _badgeLabel(topResult.kind)),
                      const SizedBox(height: FlumusicSpacing.xs),
                      Text(
                        topResult.title,
                        style: FlumusicTypography.headlineMd,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      if (topResult.subtitle.trim().isNotEmpty)
                        Text(
                          topResult.subtitle,
                          style: FlumusicTypography.bodySm,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                    ],
                  ),
                ),
                const SizedBox(width: FlumusicSpacing.sm),
                Icon(
                  topResult.kind == MusicSearchItemKind.artist ||
                          topResult.kind == MusicSearchItemKind.album
                      ? CupertinoIcons.chevron_forward
                      : CupertinoIcons.play_circle_fill,
                  color: FlumusicColors.accent,
                  size: 32.0,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _KindBadge extends StatelessWidget {
  const _KindBadge({required this.label});

  final String label;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: 8.0,
        vertical: 2.0,
      ),
      decoration: BoxDecoration(
        color: scheme.surfaceContainer,
        borderRadius: BorderRadius.circular(FlumusicRadius.full),
        border: Border.all(color: scheme.outline),
      ),
      child: Text(
        label,
        style: FlumusicTypography.labelSm.copyWith(
          color: scheme.onSurfaceVariant,
          fontSize: 10.0,
        ),
      ),
    );
  }
}

class _ArtistSearchRow extends StatelessWidget {
  const _ArtistSearchRow({
    required this.artist,
    required this.onTap,
  });

  final ArtistSearchItem artist;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final String? subscribers = artist.subscribers?.trim();
    final bool hasSubscribers = subscribers != null && subscribers.isNotEmpty;

    return Semantics(
      button: true,
      label: artist.name,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
            child: Row(
              children: <Widget>[
                _CircularArtistAvatar(avatarUrl: artist.avatarUrl, size: 48.0),
                const SizedBox(width: FlumusicSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        artist.name,
                        style: FlumusicTypography.titleMd,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      if (hasSubscribers)
                        Text(
                          subscribers,
                          style: FlumusicTypography.bodySm,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                    ],
                  ),
                ),
                const Icon(
                  CupertinoIcons.chevron_forward,
                  color: FlumusicColors.muted,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _AlbumSearchRow extends StatelessWidget {
  const _AlbumSearchRow({
    required this.album,
    this.onTap,
  });

  final AlbumSearchItem album;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final String badge = album.isSingle ? 'Sencillo' : 'Álbum';
    final String? year = album.year?.trim();
    final String subtitle = <String>[
      if (album.artist.trim().isNotEmpty) album.artist,
      if (year != null && year.isNotEmpty) year,
    ].join(' · ');

    final Widget content = Padding(
      padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
      child: Row(
        children: <Widget>[
          _SquareSearchArtwork(
            artworkUrl: album.artworkUrl,
            size: 48.0,
            fallbackIcon: CupertinoIcons.music_albums_fill,
          ),
          const SizedBox(width: FlumusicSpacing.md),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  album.title,
                  style: FlumusicTypography.titleMd,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                const SizedBox(height: 2.0),
                Row(
                  children: <Widget>[
                    _KindBadge(label: badge),
                    if (subtitle.isNotEmpty) ...<Widget>[
                      const SizedBox(width: FlumusicSpacing.xs + 2.0),
                      Flexible(
                        child: Text(
                          subtitle,
                          style: FlumusicTypography.bodySm,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ],
                  ],
                ),
              ],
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
      label: album.title,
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

class _SearchVideoRow extends StatelessWidget {
  const _SearchVideoRow({
    required this.video,
    required this.onTap,
    this.isSecondary = false,
  });

  final Track video;
  final VoidCallback onTap;
  final bool isSecondary;

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    final TextStyle titleStyle = isSecondary
        ? FlumusicTypography.titleMd.copyWith(
            fontSize: 14.0,
            color: scheme.onSurfaceVariant,
          )
        : FlumusicTypography.titleMd.copyWith(
            color: scheme.onSurface,
          );

    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
          child: Row(
            children: <Widget>[
              _VideoThumbnail(
                thumbnailUrl: video.artworkUrl,
                width: isSecondary ? 80.0 : 96.0,
                height: isSecondary ? 45.0 : 54.0,
              ),
              const SizedBox(width: FlumusicSpacing.md),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      video.title,
                      style: titleStyle,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    Text(
                      video.artist,
                      style: FlumusicTypography.bodySm.copyWith(
                        color: scheme.onSurfaceVariant.withValues(
                          alpha: isSecondary ? 0.78 : 1.0,
                        ),
                      ),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              Text(
                _formatDuration(video.durationMs),
                style: FlumusicTypography.tabular(FlumusicTypography.bodySm)
                    .copyWith(
                  color: scheme.onSurfaceVariant.withValues(
                    alpha: isSecondary ? 0.78 : 1.0,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _CircularArtistAvatar extends StatelessWidget {
  const _CircularArtistAvatar({
    required this.avatarUrl,
    required this.size,
  });

  final String? avatarUrl;
  final double size;

  @override
  Widget build(BuildContext context) {
    final String? url = avatarUrl?.trim();
    final bool hasUrl = url != null && url.isNotEmpty;

    return ClipOval(
      child: SizedBox(
        width: size,
        height: size,
        child: hasUrl
            ? FlumusicNetworkImage(
                url: url,
                logicalCacheWidth: size,
                logicalCacheHeight: size,
                maxCacheExtent: 168,
                fit: BoxFit.cover,
                errorBuilder: (BuildContext ctx, _, __) => _placeholder(ctx),
              )
            : _placeholder(context),
      ),
    );
  }

  Widget _placeholder(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      color: scheme.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        CupertinoIcons.person_fill,
        color: scheme.onSurfaceVariant,
        size: size * 0.5,
      ),
    );
  }
}

class _SquareSearchArtwork extends StatelessWidget {
  const _SquareSearchArtwork({
    required this.artworkUrl,
    required this.size,
    required this.fallbackIcon,
  });

  final String? artworkUrl;
  final double size;
  final IconData fallbackIcon;

  @override
  Widget build(BuildContext context) {
    final String? url = artworkUrl?.trim();
    final bool hasUrl = url != null && url.isNotEmpty;

    return ClipRRect(
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: SizedBox(
        width: size,
        height: size,
        child: hasUrl
            ? FlumusicNetworkImage(
                url: url,
                logicalCacheWidth: size,
                logicalCacheHeight: size,
                maxCacheExtent: 168,
                fit: BoxFit.cover,
                errorBuilder: (BuildContext ctx, _, __) => _placeholder(ctx),
              )
            : _placeholder(context),
      ),
    );
  }

  Widget _placeholder(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      color: scheme.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        fallbackIcon,
        color: scheme.onSurfaceVariant,
        size: size * 0.45,
      ),
    );
  }
}

class _VideoThumbnail extends StatelessWidget {
  const _VideoThumbnail({
    required this.thumbnailUrl,
    required this.width,
    required this.height,
  });

  final String? thumbnailUrl;
  final double width;
  final double height;

  @override
  Widget build(BuildContext context) {
    final String? url = thumbnailUrl?.trim();
    final bool hasUrl = url != null && url.isNotEmpty;

    return ClipRRect(
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: SizedBox(
        width: width,
        height: height,
        child: hasUrl
            ? FlumusicNetworkImage(
                url: url,
                logicalCacheWidth: width,
                logicalCacheHeight: height,
                maxCacheExtent: 180,
                fit: BoxFit.cover,
                errorBuilder: (_, __, ___) => const _VideoPlaceholder(),
              )
            : const _VideoPlaceholder(),
      ),
    );
  }
}

class _VideoPlaceholder extends StatelessWidget {
  const _VideoPlaceholder();

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      color: scheme.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        CupertinoIcons.play_circle,
        color: scheme.onSurfaceVariant,
        size: 24.0,
      ),
    );
  }
}

class _ArtworkPlaceholder extends StatelessWidget {
  const _ArtworkPlaceholder();

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      color: scheme.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        CupertinoIcons.music_note,
        color: scheme.onSurfaceVariant,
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
