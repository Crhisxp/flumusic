// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/artwork_image.dart';
import '../widgets/player_controls.dart';
import '../widgets/state_views.dart';
import 'settings_screen.dart';

/// Deduplicates recently played [tracks] by canonical track identity
/// (`provider` + `externalId` / `videoId`), keeping only the first (most recent)
/// occurrence while preserving newest-to-oldest order.
List<Track> deduplicateRecentTracks(List<Track> tracks) {
  if (tracks.length <= 1) {
    return List<Track>.unmodifiable(tracks);
  }
  final Set<String> seenKeys = <String>{};
  final List<Track> unique = <Track>[];
  for (final Track track in tracks) {
    final String trimmedId = track.id.externalId.trim();
    final String key = trimmedId.isNotEmpty
        ? '${track.id.provider.name}:$trimmedId'
        : '${track.id.provider.name}:${track.title.trim().toLowerCase()}::${track.artist.trim().toLowerCase()}';
    if (seenKeys.add(key)) {
      unique.add(track);
    }
  }
  return unique;
}

/// Quick mood & genre pills shown in Home for immediate exploration without login.
const List<String> kHomeMoodChips = <String>[
  'Pop',
  'Latino',
  'Urbano',
  'Rock',
  'Chill',
  'Focus',
  'Workout',
  'Electrónica',
];

/// Home screen (`SCR-01`) with quick resume, deduplicated compact recently
/// played columns, moods & genres, regional trends, and curated collections.
class HomeScreen extends StatelessWidget {
  const HomeScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.contentPadding = const EdgeInsets.fromLTRB(
      FlumusicSpacing.pageMargin,
      FlumusicSpacing.md,
      FlumusicSpacing.pageMargin,
      FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer,
    ),
    this.isPowerSaveMode = false,
    this.quickResumeTrack,
    this.recentlyPlayed = const <Track>[],
    this.playlists = const <Playlist>[],
    this.playlistArtworkUrls = const <String, List<String>>{},
    this.homeFeed,
    this.errorTitle = 'Unable to load Home',
    this.errorMessage = 'Check your connection or local storage and try again.',
    this.errorCode,
    this.onRetry,
    this.onOpenSettings,
    this.onOpenSearch,
    this.onMoodTap,
    this.onTrackTap,
    this.onPlayTracks,
    this.onPlayAllRecentlyPlayed,
    this.onCollectionTap,
    this.onPlaylistTap,
  });

  final FlumusicViewState state;
  final EdgeInsetsGeometry contentPadding;
  final bool isPowerSaveMode;
  final Track? quickResumeTrack;
  final List<Track> recentlyPlayed;
  final List<Playlist> playlists;
  final Map<String, List<String>> playlistArtworkUrls;
  final HomeFeed? homeFeed;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final VoidCallback? onRetry;
  final VoidCallback? onOpenSettings;
  final VoidCallback? onOpenSearch;
  final ValueChanged<String>? onMoodTap;
  final ValueChanged<Track>? onTrackTap;
  final void Function(List<Track> tracks, int startIndex)? onPlayTracks;
  final ValueChanged<List<Track>>? onPlayAllRecentlyPlayed;
  final ValueChanged<HomePlaylistItem>? onCollectionTap;
  final ValueChanged<Playlist>? onPlaylistTap;

  void _handleOpenSettings(BuildContext context) {
    if (onOpenSettings != null) {
      onOpenSettings!();
      return;
    }
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => const SettingsScreen(),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ListView(
      padding: contentPadding,
      children: <Widget>[
        _HomeHeader(
          isPowerSaveMode: isPowerSaveMode,
          onSettingsPressed: () => _handleOpenSettings(context),
        ),
        const SizedBox(height: FlumusicSpacing.lg),
        _buildBody(context),
      ],
    );
  }

  Widget _buildBody(BuildContext context) {
    switch (state) {
      case FlumusicViewState.loading:
        return FlumusicSkeletonList(
          isPowerSaveMode: isPowerSaveMode,
          padding: EdgeInsets.zero,
        );
      case FlumusicViewState.empty:
        return FlumusicEmptyState(
          icon: Icons.library_music_outlined,
          title: 'Welcome to Flumusic',
          subtitle:
              'Search for tracks, artists, or albums to start building your library.',
          actionLabel: 'Explore Search',
          onAction: onOpenSearch,
        );
      case FlumusicViewState.error:
        return FlumusicErrorCard(
          title: errorTitle,
          message: errorMessage,
          errorCode: errorCode,
          onRetry: onRetry ?? () {},
          isPowerSaveMode: isPowerSaveMode,
        );
      case FlumusicViewState.active:
        final List<Track> uniqueRecent =
            deduplicateRecentTracks(recentlyPlayed);
        final List<HomePlaylistItem> allCollections =
            homeFeed?.recommendedCollections ?? const <HomePlaylistItem>[];
        final List<HomePlaylistItem> featuredAlbums = allCollections
            .where((HomePlaylistItem item) => item.isAlbum)
            .toList(growable: false);
        final List<HomePlaylistItem> recommendedPlaylists = allCollections
            .where((HomePlaylistItem item) => !item.isAlbum)
            .toList(growable: false);
        final bool hasHistory = uniqueRecent.isNotEmpty || quickResumeTrack != null;

        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            if (quickResumeTrack != null) ...<Widget>[
              _QuickResumeCard(
                track: quickResumeTrack!,
                isPowerSaveMode: isPowerSaveMode,
                onTap: () => onTrackTap?.call(quickResumeTrack!),
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (uniqueRecent.isNotEmpty) ...<Widget>[
              _RecentlyPlayedSection(
                tracks: uniqueRecent,
                isPowerSaveMode: isPowerSaveMode,
                onTrackTap: onTrackTap,
                onPlayAll: () {
                  if (onPlayAllRecentlyPlayed != null) {
                    onPlayAllRecentlyPlayed!(uniqueRecent);
                  } else {
                    onTrackTap?.call(uniqueRecent.first);
                  }
                },
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (hasHistory &&
                homeFeed != null &&
                homeFeed!.basedOnTracks.isNotEmpty) ...<Widget>[
              _BasedOnListeningSection(
                seedTitle: homeFeed!.basedOnSeedTitle,
                tracks: homeFeed!.basedOnTracks,
                onTrackTap: (int idx) {
                  if (onPlayTracks != null) {
                    onPlayTracks!(homeFeed!.basedOnTracks, idx);
                  } else {
                    onTrackTap?.call(homeFeed!.basedOnTracks[idx]);
                  }
                },
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (homeFeed != null &&
                homeFeed!.trendingTracks.isNotEmpty) ...<Widget>[
              _RegionalTrendingSection(
                countryCode: homeFeed!.countryCode,
                tracks: homeFeed!.trendingTracks,
                onTrackTap: (int idx) {
                  if (onPlayTracks != null) {
                    onPlayTracks!(homeFeed!.trendingTracks, idx);
                  } else {
                    onTrackTap?.call(homeFeed!.trendingTracks[idx]);
                  }
                },
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            _HomeMoodsRow(
              isPowerSaveMode: isPowerSaveMode,
              onMoodTap: (String mood) {
                if (onMoodTap != null) {
                  onMoodTap!(mood);
                } else {
                  onOpenSearch?.call();
                }
              },
            ),
            const SizedBox(height: FlumusicSpacing.lg),
            if (featuredAlbums.isNotEmpty) ...<Widget>[
              _RecommendedCollectionsSection(
                sectionKey: const ValueKey<String>(
                  'home_featured_albums_section',
                ),
                title: 'Álbumes y Singles destacados',
                items: featuredAlbums,
                onItemTap: onCollectionTap,
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (recommendedPlaylists.isNotEmpty) ...<Widget>[
              _RecommendedCollectionsSection(
                sectionKey: const ValueKey<String>(
                  'home_recommended_playlists_section',
                ),
                title: 'Playlists recomendadas',
                items: recommendedPlaylists,
                onItemTap: onCollectionTap,
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (!hasHistory &&
                homeFeed != null &&
                homeFeed!.basedOnTracks.isNotEmpty) ...<Widget>[
              _BasedOnListeningSection(
                seedTitle: homeFeed!.basedOnSeedTitle,
                tracks: homeFeed!.basedOnTracks,
                onTrackTap: (int idx) {
                  if (onPlayTracks != null) {
                    onPlayTracks!(homeFeed!.basedOnTracks, idx);
                  } else {
                    onTrackTap?.call(homeFeed!.basedOnTracks[idx]);
                  }
                },
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (homeFeed != null &&
                homeFeed!.userPlaylists.isNotEmpty) ...<Widget>[
              _RecommendedCollectionsSection(
                sectionKey: const ValueKey<String>(
                  'home_user_ytm_playlists_section',
                ),
                title: 'Tus playlists de YouTube Music',
                items: homeFeed!.userPlaylists,
                onItemTap: onCollectionTap,
              ),
              const SizedBox(height: FlumusicSpacing.lg),
            ],
            if (playlists.isNotEmpty) ...<Widget>[
              const Text(
                'Playlists',
                style: FlumusicTypography.headlineMd,
              ),
              const SizedBox(height: FlumusicSpacing.md),
              GridView.builder(
                shrinkWrap: true,
                physics: const NeverScrollableScrollPhysics(),
                itemCount: playlists.length,
                gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                  crossAxisCount: 2,
                  crossAxisSpacing: FlumusicSpacing.md,
                  mainAxisSpacing: FlumusicSpacing.md,
                  childAspectRatio: 0.78,
                ),
                itemBuilder: (BuildContext context, int index) {
                  final Playlist playlist = playlists[index];
                  final List<String> artworkUrls =
                      playlistArtworkUrls[playlist.id] ?? const <String>[];
                  return _PlaylistGridCard(
                    playlist: playlist,
                    artworkUrls: artworkUrls,
                    isPowerSaveMode: isPowerSaveMode,
                    onTap: () => onPlaylistTap?.call(playlist),
                  );
                },
              ),
            ],
          ],
        );
    }
  }
}

class _HomeHeader extends StatelessWidget {
  const _HomeHeader({
    required this.isPowerSaveMode,
    required this.onSettingsPressed,
  });

  final bool isPowerSaveMode;
  final VoidCallback onSettingsPressed;

  @override
  Widget build(BuildContext context) {
    final bool isDarkSolid =
        FlumusicVisualStyleScope.of(context) == FlumusicVisualStyle.darkSolid ||
            isPowerSaveMode;
    return Row(
      children: <Widget>[
        const Expanded(
          child: Text(
            'Flumusic',
            style: FlumusicTypography.headlineLg,
          ),
        ),
        LivelyPressButton(
          isPowerSaveMode: isPowerSaveMode,
          child: DecoratedBox(
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: FlumusicColors.surfaceContainerLow.withValues(
                alpha: isDarkSolid ? 0.92 : 0.62,
              ),
            ),
            child: IconButton(
              icon: const Icon(Icons.settings_rounded),
              tooltip: 'Settings',
              onPressed: onSettingsPressed,
            ),
          ),
        ),
      ],
    );
  }
}

class _QuickResumeCard extends StatelessWidget {
  const _QuickResumeCard({
    required this.track,
    required this.isPowerSaveMode,
    required this.onTap,
  });

  final Track track;
  final bool isPowerSaveMode;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final bool isDarkSolid =
        FlumusicVisualStyleScope.of(context) == FlumusicVisualStyle.darkSolid ||
            isPowerSaveMode;
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.lg);
    return DecoratedBox(
      decoration: BoxDecoration(
        borderRadius: radius,
        color: FlumusicColors.surfaceContainerLow.withValues(
          alpha: isDarkSolid ? 0.94 : 0.56,
        ),
      ),
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: radius,
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(FlumusicSpacing.sm + 4.0),
            child: Row(
              children: <Widget>[
                _ArtworkBox(
                  artworkUrl: track.artworkUrl,
                  size: 52.0,
                  borderRadius: FlumusicRadius.sm + 2.0,
                ),
                const SizedBox(width: FlumusicSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        'Quick Resume',
                        style: FlumusicTypography.labelSm.copyWith(
                          color: FlumusicColors.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(height: FlumusicSpacing.xs),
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
                Container(
                  width: 40.0,
                  height: 40.0,
                  decoration: BoxDecoration(
                    color: FlumusicColors.primary.withValues(alpha: 0.94),
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                  ),
                  child: const Icon(
                    Icons.play_arrow_rounded,
                    color: FlumusicColors.onPrimary,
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

class _RecentlyPlayedSection extends StatelessWidget {
  const _RecentlyPlayedSection({
    required this.tracks,
    required this.isPowerSaveMode,
    required this.onTrackTap,
    required this.onPlayAll,
  });

  static const int _rowsPerColumn = 4;
  static const double _rowHeight = 60.0;
  static const double _rowGap = 8.0;

  final List<Track> tracks;
  final bool isPowerSaveMode;
  final ValueChanged<Track>? onTrackTap;
  final VoidCallback onPlayAll;

  @override
  Widget build(BuildContext context) {
    final bool isDarkSolid =
        FlumusicVisualStyleScope.of(context) == FlumusicVisualStyle.darkSolid ||
            isPowerSaveMode;
    final int columnCount =
        (tracks.length + _rowsPerColumn - 1) ~/ _rowsPerColumn;
    final int visibleRows =
        tracks.length < _rowsPerColumn ? tracks.length : _rowsPerColumn;
    final double sectionHeight =
        visibleRows * _rowHeight + (visibleRows - 1) * _rowGap;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            const Expanded(
              child: Text(
                'Recently Played',
                style: FlumusicTypography.headlineMd,
              ),
            ),
            const SizedBox(width: FlumusicSpacing.sm),
            LivelyPressButton(
              isPowerSaveMode: isPowerSaveMode,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: FlumusicColors.surfaceContainer.withValues(
                    alpha: isDarkSolid ? 0.95 : 0.68,
                  ),
                  borderRadius: BorderRadius.circular(FlumusicRadius.full),
                ),
                child: Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    key: const ValueKey<String>(
                      'home_recently_played_play_all',
                    ),
                    borderRadius: BorderRadius.circular(FlumusicRadius.full),
                    onTap: onPlayAll,
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12.0,
                        vertical: 7.0,
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          const Icon(
                            Icons.play_arrow_rounded,
                            size: 16.0,
                            color: FlumusicColors.onSurface,
                          ),
                          const SizedBox(width: 4.0),
                          Text(
                            'Reproducir todo',
                            style: FlumusicTypography.labelSm.copyWith(
                              color: FlumusicColors.onSurface,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: FlumusicSpacing.md),
        LayoutBuilder(
          builder: (BuildContext context, BoxConstraints constraints) {
            final double maxW =
                constraints.maxWidth.isFinite && constraints.maxWidth > 0
                    ? constraints.maxWidth
                    : 320.0;
            final double columnWidth = columnCount > 1
                ? (maxW * 0.86).clamp(220.0, 340.0)
                : maxW;

            return SizedBox(
              key: const ValueKey<String>('home_recently_played_columns'),
              height: sectionHeight,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: columnCount,
                separatorBuilder: (BuildContext context, int index) =>
                    const SizedBox(width: FlumusicSpacing.md),
                itemBuilder: (BuildContext context, int colIndex) {
                  final int start = colIndex * _rowsPerColumn;
                  final int end = (start + _rowsPerColumn).clamp(0, tracks.length);
                  final List<Track> columnTracks = tracks.sublist(start, end);

                  return SizedBox(
                    width: columnWidth,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        for (int i = 0; i < columnTracks.length; i++) ...<Widget>[
                          if (i > 0) const SizedBox(height: _rowGap),
                          _RecentlyPlayedCompactRow(
                            track: columnTracks[i],
                            isPowerSaveMode: isPowerSaveMode,
                            onTap: () => onTrackTap?.call(columnTracks[i]),
                          ),
                        ],
                      ],
                    ),
                  );
                },
              ),
            );
          },
        ),
      ],
    );
  }
}

class _RecentlyPlayedCompactRow extends StatelessWidget {
  const _RecentlyPlayedCompactRow({
    required this.track,
    required this.isPowerSaveMode,
    required this.onTap,
  });

  final Track track;
  final bool isPowerSaveMode;
  final VoidCallback onTap;

  static String _formatDuration(BigInt durationMs) {
    final int totalSeconds = durationMs.toInt() ~/ 1000;
    if (totalSeconds <= 0) {
      return '';
    }
    final int minutes = totalSeconds ~/ 60;
    final int seconds = totalSeconds % 60;
    return '$minutes:${seconds.toString().padLeft(2, '0')}';
  }

  String _subtitleForTrack() {
    final String artist = track.artist.trim();
    final String? album = track.album?.trim();
    final String duration = _formatDuration(track.durationMs);
    if (album != null &&
        album.isNotEmpty &&
        album.toLowerCase() != track.title.trim().toLowerCase()) {
      return '$artist · $album';
    }
    if (duration.isNotEmpty) {
      return '$artist · $duration';
    }
    return artist;
  }

  @override
  Widget build(BuildContext context) {
    final String durationLabel = _formatDuration(track.durationMs);
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.base);

    return SizedBox(
      height: _RecentlyPlayedSection._rowHeight,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: radius,
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: 2.0,
              vertical: 6.0,
            ),
            child: Row(
              children: <Widget>[
                _ArtworkBox(
                  artworkUrl: track.artworkUrl,
                  size: 48.0,
                  borderRadius: FlumusicRadius.sm,
                ),
                const SizedBox(width: 12.0),
                Expanded(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        track.title,
                        style: FlumusicTypography.titleMd.copyWith(
                          fontSize: 14.5,
                          height: 1.2,
                        ),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      const SizedBox(height: 2.0),
                      Text(
                        _subtitleForTrack(),
                        style: FlumusicTypography.bodySm.copyWith(
                          fontSize: 12.0,
                          color: FlumusicColors.onSurfaceVariant,
                        ),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ],
                  ),
                ),
                if (durationLabel.isNotEmpty) ...<Widget>[
                  const SizedBox(width: FlumusicSpacing.sm),
                  Text(
                    durationLabel,
                    style: FlumusicTypography.tabular(
                      FlumusicTypography.labelSm.copyWith(
                        color: FlumusicColors.muted,
                        fontSize: 11.5,
                      ),
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _PlaylistGridCard extends StatelessWidget {
  const _PlaylistGridCard({
    required this.playlist,
    required this.artworkUrls,
    required this.isPowerSaveMode,
    required this.onTap,
  });

  final Playlist playlist;
  final List<String> artworkUrls;
  final bool isPowerSaveMode;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.md);
    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: radius,
        onTap: onTap,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Expanded(
              child: ClipRRect(
                borderRadius: radius,
                child: _PlaylistArtworkCollage(artworkUrls: artworkUrls),
              ),
            ),
            const SizedBox(height: FlumusicSpacing.sm),
            Text(
              playlist.name,
              style: FlumusicTypography.titleMd,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            const SizedBox(height: 2.0),
            Text(
              '${playlist.trackIds.length} tracks',
              style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      ),
    );
  }
}

class _PlaylistArtworkCollage extends StatelessWidget {
  const _PlaylistArtworkCollage({required this.artworkUrls});

  final List<String> artworkUrls;

  @override
  Widget build(BuildContext context) {
    if (artworkUrls.isEmpty) {
      return const _ArtworkPlaceholder(iconSize: 32.0);
    }
    if (artworkUrls.length < 4) {
      return _NetworkArtwork(
        artworkUrl: artworkUrls.first,
        iconSize: 32.0,
      );
    }
    return Column(
      children: <Widget>[
        Expanded(
          child: Row(
            children: <Widget>[
              Expanded(
                child: _NetworkArtwork(
                  artworkUrl: artworkUrls[0],
                  iconSize: 18.0,
                ),
              ),
              const SizedBox(width: 2.0),
              Expanded(
                child: _NetworkArtwork(
                  artworkUrl: artworkUrls[1],
                  iconSize: 18.0,
                ),
              ),
            ],
          ),
        ),
        const SizedBox(height: 2.0),
        Expanded(
          child: Row(
            children: <Widget>[
              Expanded(
                child: _NetworkArtwork(
                  artworkUrl: artworkUrls[2],
                  iconSize: 18.0,
                ),
              ),
              const SizedBox(width: 2.0),
              Expanded(
                child: _NetworkArtwork(
                  artworkUrl: artworkUrls[3],
                  iconSize: 18.0,
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

class _ArtworkBox extends StatelessWidget {
  const _ArtworkBox({
    required this.artworkUrl,
    required this.size,
    required this.borderRadius,
  });

  final String? artworkUrl;
  final double size;
  final double borderRadius;

  @override
  Widget build(BuildContext context) {
    return ClipRRect(
      borderRadius: BorderRadius.circular(borderRadius),
      child: SizedBox(
        width: size,
        height: size,
        child: _NetworkArtwork(
          artworkUrl: artworkUrl,
          iconSize: size * 0.45,
          logicalSize: size,
        ),
      ),
    );
  }
}

class _NetworkArtwork extends StatelessWidget {
  const _NetworkArtwork({
    required this.artworkUrl,
    required this.iconSize,
    this.logicalSize = 140.0,
  });

  final String? artworkUrl;
  final double iconSize;
  final double logicalSize;

  @override
  Widget build(BuildContext context) {
    final String? url = artworkUrl;
    if (url == null || url.isEmpty) {
      return _ArtworkPlaceholder(iconSize: iconSize);
    }
    return FlumusicNetworkImage(
      url: url,
      logicalCacheWidth: logicalSize,
      logicalCacheHeight: logicalSize,
      fit: BoxFit.cover,
      errorBuilder: (
        BuildContext context,
        Object error,
        StackTrace? stackTrace,
      ) =>
          _ArtworkPlaceholder(iconSize: iconSize),
    );
  }
}

class _ArtworkPlaceholder extends StatelessWidget {
  const _ArtworkPlaceholder({required this.iconSize});

  final double iconSize;

  @override
  Widget build(BuildContext context) {
    return Container(
      color: FlumusicColors.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        Icons.music_note_rounded,
        color: FlumusicColors.onSurfaceVariant,
        size: iconSize,
      ),
    );
  }
}

class _HomeMoodsRow extends StatelessWidget {
  const _HomeMoodsRow({
    required this.isPowerSaveMode,
    required this.onMoodTap,
  });

  final bool isPowerSaveMode;
  final ValueChanged<String> onMoodTap;

  @override
  Widget build(BuildContext context) {
    final bool isDarkSolid =
        FlumusicVisualStyleScope.of(context) == FlumusicVisualStyle.darkSolid ||
            isPowerSaveMode;
    return Column(
      key: const ValueKey<String>('home_moods_and_genres_section'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        const Text(
          'Estados de ánimo y géneros',
          style: FlumusicTypography.headlineMd,
        ),
        const SizedBox(height: FlumusicSpacing.sm + 4.0),
        SizedBox(
          height: 38.0,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            itemCount: kHomeMoodChips.length,
            separatorBuilder: (BuildContext context, int index) =>
                const SizedBox(width: FlumusicSpacing.sm),
            itemBuilder: (BuildContext context, int index) {
              final String label = kHomeMoodChips[index];
              final BorderRadius radius =
                  BorderRadius.circular(FlumusicRadius.full);
              return DecoratedBox(
                decoration: BoxDecoration(
                  color: FlumusicColors.surfaceContainerLow.withValues(
                    alpha: isDarkSolid ? 0.94 : 0.72,
                  ),
                  borderRadius: radius,
                ),
                child: Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    key: ValueKey<String>('home_mood_chip_$label'),
                    borderRadius: radius,
                    onTap: () => onMoodTap(label),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14.0,
                        vertical: 8.0,
                      ),
                      child: Center(
                        child: Text(
                          label,
                          style: FlumusicTypography.labelMd.copyWith(
                            color: FlumusicColors.onSurface,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}

class _BasedOnListeningSection extends StatelessWidget {
  const _BasedOnListeningSection({
    required this.seedTitle,
    required this.tracks,
    required this.onTrackTap,
  });

  final String? seedTitle;
  final List<Track> tracks;
  final ValueChanged<int> onTrackTap;

  @override
  Widget build(BuildContext context) {
    final String? subtitle =
        (seedTitle != null && seedTitle!.trim().isNotEmpty)
            ? 'Porque escuchaste ${seedTitle!.trim()}'
            : null;
    return Column(
      key: const ValueKey<String>('home_based_on_listening_section'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        const Text(
          'Basado en lo que escuchas',
          style: FlumusicTypography.headlineMd,
        ),
        if (subtitle != null) ...<Widget>[
          const SizedBox(height: 2.0),
          Text(
            subtitle,
            style: FlumusicTypography.bodySm.copyWith(
              color: FlumusicColors.onSurfaceVariant,
            ),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ],
        const SizedBox(height: FlumusicSpacing.md),
        SizedBox(
          height: 192.0,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            itemCount: tracks.length,
            separatorBuilder: (BuildContext context, int index) =>
                const SizedBox(width: FlumusicSpacing.sm + 4.0),
            itemBuilder: (BuildContext context, int index) {
              final Track track = tracks[index];
              final BorderRadius radius = BorderRadius.circular(12.0);
              return SizedBox(
                width: 136.0,
                child: Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    borderRadius: radius,
                    onTap: () => onTrackTap(index),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        _ArtworkBox(
                          artworkUrl: track.artworkUrl,
                          size: 136.0,
                          borderRadius: 12.0,
                        ),
                        const SizedBox(height: 8.0),
                        Text(
                          track.title,
                          style: FlumusicTypography.titleMd.copyWith(
                            fontSize: 13.5,
                            height: 1.2,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        const SizedBox(height: 2.0),
                        Text(
                          track.artist,
                          style: FlumusicTypography.bodySm.copyWith(
                            fontSize: 12.0,
                            color: FlumusicColors.onSurfaceVariant,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ],
                    ),
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}

class _RegionalTrendingSection extends StatelessWidget {
  const _RegionalTrendingSection({
    required this.countryCode,
    required this.tracks,
    required this.onTrackTap,
  });

  final String countryCode;
  final List<Track> tracks;
  final ValueChanged<int> onTrackTap;

  static String _regionHeading(String code) {
    switch (code.toUpperCase()) {
      case 'PE':
        return 'Top en Perú · Tendencias';
      case 'MX':
        return 'Top en México · Tendencias';
      case 'CO':
        return 'Top en Colombia · Tendencias';
      case 'AR':
        return 'Top en Argentina · Tendencias';
      case 'CL':
        return 'Top en Chile · Tendencias';
      case 'ES':
        return 'Top en España · Tendencias';
      case 'US':
        return 'Top en EE. UU. · Tendencias';
      default:
        return 'Top $code · Tendencias';
    }
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      key: const ValueKey<String>('home_trending_section'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(
          _regionHeading(countryCode),
          style: FlumusicTypography.headlineMd,
        ),
        const SizedBox(height: FlumusicSpacing.md),
        SizedBox(
          height: 178.0,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            itemCount: tracks.length,
            separatorBuilder: (BuildContext context, int index) =>
                const SizedBox(width: FlumusicSpacing.sm + 6.0),
            itemBuilder: (BuildContext context, int index) {
              final Track track = tracks[index];
              final BorderRadius radius = BorderRadius.circular(14.0);
              return SizedBox(
                width: 214.0,
                child: Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    borderRadius: radius,
                    onTap: () => onTrackTap(index),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        ClipRRect(
                          borderRadius: radius,
                          child: SizedBox(
                            width: 214.0,
                            height: 120.0,
                            child: Stack(
                              fit: StackFit.expand,
                              children: <Widget>[
                                _NetworkArtwork(
                                  artworkUrl: track.artworkUrl,
                                  iconSize: 36.0,
                                  logicalSize: 220.0,
                                ),
                                IgnorePointer(
                                  child: DecoratedBox(
                                    decoration: BoxDecoration(
                                      gradient: LinearGradient(
                                        begin: Alignment.topCenter,
                                        end: Alignment.bottomCenter,
                                        colors: <Color>[
                                          const Color(0x00000000),
                                          FlumusicColors.obsidian
                                              .withValues(alpha: 0.65),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                                Positioned(
                                  left: 10.0,
                                  bottom: 8.0,
                                  child: Text(
                                    '#${index + 1}',
                                    style: FlumusicTypography.tabular(
                                      FlumusicTypography.titleMd.copyWith(
                                        fontSize: 13.0,
                                        fontWeight: FontWeight.w700,
                                        color: FlumusicColors.onSurface,
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                        const SizedBox(height: 8.0),
                        Text(
                          track.title,
                          style: FlumusicTypography.titleMd.copyWith(
                            fontSize: 14.0,
                            height: 1.2,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        const SizedBox(height: 2.0),
                        Text(
                          track.artist,
                          style: FlumusicTypography.bodySm.copyWith(
                            fontSize: 12.0,
                            color: FlumusicColors.onSurfaceVariant,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ],
                    ),
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}

class _RecommendedCollectionsSection extends StatelessWidget {
  const _RecommendedCollectionsSection({
    required this.sectionKey,
    required this.title,
    required this.items,
    required this.onItemTap,
  });

  final Key sectionKey;
  final String title;
  final List<HomePlaylistItem> items;
  final ValueChanged<HomePlaylistItem>? onItemTap;

  @override
  Widget build(BuildContext context) {
    return Column(
      key: sectionKey,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(
          title,
          style: FlumusicTypography.headlineMd,
        ),
        const SizedBox(height: FlumusicSpacing.md),
        SizedBox(
          height: 204.0,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            itemCount: items.length,
            separatorBuilder: (BuildContext context, int index) =>
                const SizedBox(width: FlumusicSpacing.sm + 4.0),
            itemBuilder: (BuildContext context, int index) {
              final HomePlaylistItem item = items[index];
              final BorderRadius radius = BorderRadius.circular(14.0);
              return SizedBox(
                width: 144.0,
                child: Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    borderRadius: radius,
                    onTap: () => onItemTap?.call(item),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        _ArtworkBox(
                          artworkUrl: item.artworkUrl,
                          size: 144.0,
                          borderRadius: 14.0,
                        ),
                        const SizedBox(height: 8.0),
                        Text(
                          item.title,
                          style: FlumusicTypography.titleMd.copyWith(
                            fontSize: 13.5,
                            height: 1.2,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        const SizedBox(height: 2.0),
                        Text(
                          item.subtitle.isNotEmpty
                              ? item.subtitle
                              : (item.isAlbum ? 'Álbum' : 'Playlist'),
                          style: FlumusicTypography.bodySm.copyWith(
                            fontSize: 12.0,
                            color: FlumusicColors.onSurfaceVariant,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ],
                    ),
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}
