// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/artwork_image.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';
import 'settings_screen.dart';

/// Home screen (`SCR-01`) with quick resume, recently played, and playlists.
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
    this.errorTitle = 'Unable to load Home',
    this.errorMessage = 'Check your connection or local storage and try again.',
    this.errorCode,
    this.onRetry,
    this.onOpenSettings,
    this.onOpenSearch,
    this.onTrackTap,
    this.onPlaylistTap,
  });

  final FlumusicViewState state;
  final EdgeInsetsGeometry contentPadding;
  final bool isPowerSaveMode;
  final Track? quickResumeTrack;
  final List<Track> recentlyPlayed;
  final List<Playlist> playlists;
  final Map<String, List<String>> playlistArtworkUrls;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final VoidCallback? onRetry;
  final VoidCallback? onOpenSettings;
  final VoidCallback? onOpenSearch;
  final ValueChanged<Track>? onTrackTap;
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
        _buildBody(),
      ],
    );
  }

  Widget _buildBody() {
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
            if (recentlyPlayed.isNotEmpty) ...<Widget>[
              const Text(
                'Recently Played',
                style: FlumusicTypography.headlineMd,
              ),
              const SizedBox(height: FlumusicSpacing.md),
              SizedBox(
                height: 204.0,
                child: ListView.separated(
                  scrollDirection: Axis.horizontal,
                  itemCount: recentlyPlayed.length,
                  separatorBuilder: (BuildContext context, int index) =>
                      const SizedBox(width: FlumusicSpacing.md),
                  itemBuilder: (BuildContext context, int index) {
                    final Track track = recentlyPlayed[index];
                    return _RecentlyPlayedCard(
                      track: track,
                      onTap: () => onTrackTap?.call(track),
                    );
                  },
                ),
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
    return Row(
      children: <Widget>[
        const Expanded(
          child: Text(
            'Flumusic',
            style: FlumusicTypography.headlineLg,
          ),
        ),
        GlassSurface(
          borderRadius: FlumusicRadius.full,
          useBlur: false,
          isPowerSaveMode: isPowerSaveMode,
          child: IconButton(
            icon: const Icon(Icons.settings_rounded),
            tooltip: 'Settings',
            onPressed: onSettingsPressed,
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
    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: isPowerSaveMode,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.lg),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(FlumusicSpacing.sm + 4.0),
            child: Row(
              children: <Widget>[
                _ArtworkBox(
                  artworkUrl: track.artworkUrl,
                  size: 48.0,
                  borderRadius: FlumusicRadius.sm,
                ),
                const SizedBox(width: FlumusicSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      const Text(
                        'Quick Resume',
                        style: FlumusicTypography.labelSm,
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
                    color: FlumusicColors.primary,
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

class _RecentlyPlayedCard extends StatelessWidget {
  const _RecentlyPlayedCard({
    required this.track,
    required this.onTap,
  });

  final Track track;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: 136.0,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.md),
          onTap: onTap,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              _ArtworkBox(
                artworkUrl: track.artworkUrl,
                size: 136.0,
                borderRadius: FlumusicRadius.md,
              ),
              const SizedBox(height: FlumusicSpacing.xs),
              Text(
                track.title,
                style: FlumusicTypography.titleMd,
                maxLines: 2,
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
    return GlassSurface(
      borderRadius: FlumusicRadius.lg,
      useBlur: false,
      isPowerSaveMode: isPowerSaveMode,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.lg),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(FlumusicSpacing.sm + 4.0),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Expanded(
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(FlumusicRadius.md),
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
                Text(
                  '${playlist.trackIds.length} tracks',
                  style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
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
