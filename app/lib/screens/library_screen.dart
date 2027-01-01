// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/artwork_image.dart';
import '../widgets/glass_surface.dart';
import '../widgets/state_views.dart';

/// Tabs available in [LibraryScreen] (`SCR-03`).
enum LibraryTab {
  favorites,
  playlists,
  history,
}

/// Library screen (`SCR-03`) with Favorites, Playlists, and History tabs.
class LibraryScreen extends StatefulWidget {
  const LibraryScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.initialTab = LibraryTab.playlists,
    this.contentPadding = const EdgeInsets.fromLTRB(
      FlumusicSpacing.pageMargin,
      FlumusicSpacing.md,
      FlumusicSpacing.pageMargin,
      FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer,
    ),
    this.isPowerSaveMode = false,
    this.favorites = const <Track>[],
    this.playlists = const <Playlist>[],
    this.history = const <Track>[],
    this.playlistArtworkUrls = const <String, List<String>>{},
    this.playlistDurationsMs = const <String, BigInt>{},
    this.playlistTracksById = const <String, List<Track>>{},
    this.trackDownloadStatus,
    this.errorTitle = 'Library unavailable',
    this.errorMessage = 'Failed to read your local library. Please retry.',
    this.errorCode,
    this.onTabChanged,
    this.onCreatePlaylist,
    this.onImportPlaylist,
    this.onTrackTap,
    this.onTrackMenuTap,
    this.onToggleTrackDownload,
    this.onDownloadTracks,
    this.onPlaylistTap,
    this.onRenamePlaylist,
    this.onDeletePlaylist,
    this.onRetry,
  });

  final FlumusicViewState state;
  final LibraryTab initialTab;
  final EdgeInsetsGeometry contentPadding;
  final bool isPowerSaveMode;
  final List<Track> favorites;
  final List<Playlist> playlists;
  final List<Track> history;
  final Map<String, List<String>> playlistArtworkUrls;
  final Map<String, BigInt> playlistDurationsMs;
  final Map<String, List<Track>> playlistTracksById;
  final DownloadStatus Function(TrackId trackId)? trackDownloadStatus;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final ValueChanged<LibraryTab>? onTabChanged;
  final VoidCallback? onCreatePlaylist;
  final VoidCallback? onImportPlaylist;
  final ValueChanged<Track>? onTrackTap;
  final ValueChanged<Track>? onTrackMenuTap;
  final ValueChanged<Track>? onToggleTrackDownload;
  final ValueChanged<List<Track>>? onDownloadTracks;
  final ValueChanged<Playlist>? onPlaylistTap;
  final ValueChanged<Playlist>? onRenamePlaylist;
  final ValueChanged<Playlist>? onDeletePlaylist;
  final VoidCallback? onRetry;

  @override
  State<LibraryScreen> createState() => _LibraryScreenState();
}

class _LibraryScreenState extends State<LibraryScreen> {
  late LibraryTab _activeTab;

  @override
  void initState() {
    super.initState();
    _activeTab = widget.initialTab;
  }

  @override
  void didUpdateWidget(covariant LibraryScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialTab != widget.initialTab) {
      _activeTab = widget.initialTab;
    }
  }

  void _selectTab(LibraryTab tab) {
    if (_activeTab == tab) {
      return;
    }
    setState(() {
      _activeTab = tab;
    });
    widget.onTabChanged?.call(tab);
  }

  @override
  Widget build(BuildContext context) {
    return ListView(
      padding: widget.contentPadding,
      children: <Widget>[
        _LibrarySegmentedControl(
          activeTab: _activeTab,
          isPowerSaveMode: widget.isPowerSaveMode,
          onTabSelected: _selectTab,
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
      case FlumusicViewState.error:
        return FlumusicErrorCard(
          title: widget.errorTitle,
          message: widget.errorMessage,
          errorCode: widget.errorCode,
          onRetry: widget.onRetry ?? () {},
          isPowerSaveMode: widget.isPowerSaveMode,
        );
      case FlumusicViewState.empty:
        return _buildTabEmptyState();
      case FlumusicViewState.active:
        switch (_activeTab) {
          case LibraryTab.playlists:
            return _buildPlaylistsTab();
          case LibraryTab.favorites:
            if (widget.favorites.isEmpty) {
              return const FlumusicEmptyState.favorites();
            }
            return _buildFavoritesTab();
          case LibraryTab.history:
            if (widget.history.isEmpty) {
              return _buildTabEmptyState();
            }
            return _TrackListSection(
              tracks: widget.history,
              trackDownloadStatus: widget.trackDownloadStatus,
              onToggleTrackDownload: widget.onToggleTrackDownload,
              onTrackTap: widget.onTrackTap,
              onTrackLongPress: widget.onTrackMenuTap,
            );
        }
    }
  }

  Widget _buildFavoritesTab() {
    final bool allDownloaded = widget.favorites.isNotEmpty &&
        widget.trackDownloadStatus != null &&
        widget.favorites.every(
          (Track t) =>
              widget.trackDownloadStatus!(t.id) == DownloadStatus.downloaded,
        );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        if (widget.onDownloadTracks != null) ...<Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Text(
                  '${widget.favorites.length} canciones',
                  style: FlumusicTypography.tabular(FlumusicTypography.bodySm)
                      .copyWith(color: FlumusicColors.muted),
                ),
              ),
              OutlinedButton.icon(
                key: const ValueKey<String>(
                  'library_favorites_download_all_button',
                ),
                onPressed: () => widget.onDownloadTracks!(widget.favorites),
                style: OutlinedButton.styleFrom(
                  foregroundColor: allDownloaded
                      ? FlumusicColors.accent
                      : Theme.of(context).colorScheme.onSurface,
                  side: BorderSide(
                    color: Theme.of(context).colorScheme.outline,
                  ),
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.smMd,
                    vertical: FlumusicSpacing.xs + 2.0,
                  ),
                  minimumSize: Size.zero,
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                ),
                icon: Icon(
                  allDownloaded
                      ? CupertinoIcons.checkmark_circle_fill
                      : CupertinoIcons.arrow_down_circle,
                  size: 16.0,
                ),
                label: Text(
                  allDownloaded ? 'Descargado' : 'Descargar todo',
                ),
              ),
            ],
          ),
          const SizedBox(height: FlumusicSpacing.smMd),
        ],
        _TrackListSection(
          tracks: widget.favorites,
          trackDownloadStatus: widget.trackDownloadStatus,
          onToggleTrackDownload: widget.onToggleTrackDownload,
          onTrackTap: widget.onTrackTap,
          onTrackLongPress: widget.onTrackMenuTap,
        ),
      ],
    );
  }

  Widget _buildTabEmptyState({bool showImportButton = true}) {
    switch (_activeTab) {
      case LibraryTab.favorites:
        return const FlumusicEmptyState.favorites();
      case LibraryTab.playlists:
        return Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            FlumusicEmptyState(
              icon: CupertinoIcons.music_note_list,
              title: 'Create your first playlist',
              subtitle: 'Organize your tracks into local playlists.',
              actionLabel: '+ New Playlist',
              onAction: widget.onCreatePlaylist,
            ),
            if (showImportButton) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.sm),
              OutlinedButton.icon(
                key: const ValueKey<String>('library_import_url_button'),
                onPressed: widget.onImportPlaylist,
                icon: const Icon(CupertinoIcons.link, size: 16.0),
                label: const Text('Importar por URL'),
              ),
            ],
          ],
        );
      case LibraryTab.history:
        return const FlumusicEmptyState(
          icon: CupertinoIcons.clock,
          title: 'No listening history yet',
          subtitle: 'Tracks you play will appear here.',
        );
    }
  }

  Widget _buildPlaylistsTab() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        SizedBox(
          width: double.infinity,
          child: Wrap(
            spacing: FlumusicSpacing.sm,
            runSpacing: FlumusicSpacing.sm,
            crossAxisAlignment: WrapCrossAlignment.center,
            alignment: WrapAlignment.spaceBetween,
            children: <Widget>[
              const Text(
                'Playlists',
                style: FlumusicTypography.headlineMd,
              ),
              Wrap(
                spacing: FlumusicSpacing.sm,
                runSpacing: FlumusicSpacing.sm,
                children: <Widget>[
                  OutlinedButton.icon(
                    key: const ValueKey<String>('library_import_url_button'),
                    style: OutlinedButton.styleFrom(
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.md,
                        vertical: FlumusicSpacing.sm,
                      ),
                      minimumSize: Size.zero,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    ),
                    onPressed: widget.onImportPlaylist,
                    icon: const Icon(CupertinoIcons.link, size: 16.0),
                    label: const Text('Importar por URL'),
                  ),
                  FilledButton(
                    style: FilledButton.styleFrom(
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.md,
                        vertical: FlumusicSpacing.sm,
                      ),
                      minimumSize: Size.zero,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    ),
                    onPressed: widget.onCreatePlaylist,
                    child: const Text('+ New Playlist'),
                  ),
                ],
              ),
            ],
          ),
        ),
        const SizedBox(height: FlumusicSpacing.md),
        if (widget.playlists.isEmpty)
          _buildTabEmptyState(showImportButton: false)
        else
          ...widget.playlists.map(
            (Playlist playlist) {
              final List<Track> playlistTracks =
                  widget.playlistTracksById[playlist.id] ?? const <Track>[];
              final bool allDownloaded = playlistTracks.isNotEmpty &&
                  widget.trackDownloadStatus != null &&
                  playlistTracks.every(
                    (Track t) =>
                        widget.trackDownloadStatus!(t.id) ==
                        DownloadStatus.downloaded,
                  );
              return Padding(
                padding:
                    const EdgeInsets.only(bottom: FlumusicSpacing.sm + 4.0),
                child: _PlaylistCard(
                  playlist: playlist,
                  artworkUrls: widget.playlistArtworkUrls[playlist.id] ??
                      const <String>[],
                  durationMs: widget.playlistDurationsMs[playlist.id],
                  isPowerSaveMode: widget.isPowerSaveMode,
                  allDownloaded: allDownloaded,
                  onTap: () => widget.onPlaylistTap?.call(playlist),
                  onDownloadAll: (widget.onDownloadTracks != null &&
                          playlistTracks.isNotEmpty)
                      ? () => widget.onDownloadTracks!(playlistTracks)
                      : null,
                  onRename: widget.onRenamePlaylist == null
                      ? null
                      : () => widget.onRenamePlaylist!(playlist),
                  onDelete: widget.onDeletePlaylist == null
                      ? null
                      : () => widget.onDeletePlaylist!(playlist),
                ),
              );
            },
          ),
      ],
    );
  }
}

class _LibrarySegmentedControl extends StatelessWidget {
  const _LibrarySegmentedControl({
    required this.activeTab,
    required this.isPowerSaveMode,
    required this.onTabSelected,
  });

  final LibraryTab activeTab;
  final bool isPowerSaveMode;
  final ValueChanged<LibraryTab> onTabSelected;

  static String _labelFor(LibraryTab tab) {
    switch (tab) {
      case LibraryTab.favorites:
        return 'Favorites';
      case LibraryTab.playlists:
        return 'Playlists';
      case LibraryTab.history:
        return 'History';
    }
  }

  @override
  Widget build(BuildContext context) {
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return GlassSurface(
      borderRadius: FlumusicRadius.base,
      useBlur: false,
      isPowerSaveMode: isPowerSaveMode,
      padding: const EdgeInsets.all(FlumusicSpacing.xs),
      child: Row(
        children: LibraryTab.values.map((LibraryTab tab) {
          final bool isActive = tab == activeTab;
          return Expanded(
            child: Material(
              type: MaterialType.transparency,
              child: InkWell(
                borderRadius: BorderRadius.circular(FlumusicRadius.sm + 2.0),
                onTap: () => onTabSelected(tab),
                child: AnimatedContainer(
                  duration: FlumusicMotion.stateChange,
                  curve: FlumusicMotion.stateChangeCurve,
                  padding: const EdgeInsets.symmetric(
                    vertical: FlumusicSpacing.sm + 2.0,
                  ),
                  decoration: BoxDecoration(
                    color:
                        isActive ? scheme.surfaceContainer : Colors.transparent,
                    borderRadius:
                        BorderRadius.circular(FlumusicRadius.sm + 2.0),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    _labelFor(tab),
                    style: FlumusicTypography.labelMd.copyWith(
                      color: isActive
                          ? scheme.onSurface
                          : scheme.onSurfaceVariant,
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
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

class _PlaylistCard extends StatelessWidget {
  const _PlaylistCard({
    required this.playlist,
    required this.artworkUrls,
    required this.durationMs,
    required this.isPowerSaveMode,
    this.allDownloaded = false,
    required this.onTap,
    this.onDownloadAll,
    this.onRename,
    this.onDelete,
  });

  final Playlist playlist;
  final List<String> artworkUrls;
  final BigInt? durationMs;
  final bool isPowerSaveMode;
  final bool allDownloaded;
  final VoidCallback onTap;
  final VoidCallback? onDownloadAll;
  final VoidCallback? onRename;
  final VoidCallback? onDelete;

  @override
  Widget build(BuildContext context) {
    final String trackCountLabel = '${playlist.trackIds.length} tracks';
    final String subtitle = durationMs != null
        ? '$trackCountLabel · ${_formatPlaylistDuration(durationMs!)}'
        : trackCountLabel;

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
                _PlaylistCollage(artworkUrls: artworkUrls),
                const SizedBox(width: FlumusicSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        playlist.name,
                        style: FlumusicTypography.titleMd,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      const SizedBox(height: FlumusicSpacing.xs),
                      Text(
                        subtitle,
                        style: FlumusicTypography.tabular(
                          FlumusicTypography.bodySm,
                        ),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: FlumusicSpacing.sm),
                if (onDownloadAll != null)
                  IconButton(
                    key: ValueKey<String>(
                      'library_playlist_download_${playlist.id}',
                    ),
                    onPressed: onDownloadAll,
                    visualDensity: VisualDensity.compact,
                    tooltip: allDownloaded
                        ? 'Playlist descargada'
                        : 'Descargar playlist',
                    icon: Icon(
                      allDownloaded
                          ? CupertinoIcons.checkmark_circle_fill
                          : CupertinoIcons.arrow_down_circle,
                      size: 20.0,
                      color: allDownloaded
                          ? FlumusicColors.accent
                          : FlumusicColors.onSurfaceVariant,
                    ),
                  ),
                if (onRename != null || onDelete != null)
                  PopupMenuButton<String>(
                    tooltip: 'Playlist actions',
                    icon: Icon(
                      CupertinoIcons.ellipsis,
                      color: Theme.of(context).colorScheme.onSurfaceVariant,
                    ),
                    color: Theme.of(context).colorScheme.surfaceContainerLow,
                    onSelected: (String value) {
                      if (value == 'rename') {
                        onRename?.call();
                      } else if (value == 'delete') {
                        onDelete?.call();
                      }
                    },
                    itemBuilder: (BuildContext context) => <PopupMenuEntry<String>>[
                      if (onRename != null)
                        const PopupMenuItem<String>(
                          value: 'rename',
                          child: Text('Rename'),
                        ),
                      if (onDelete != null)
                        const PopupMenuItem<String>(
                          value: 'delete',
                          child: Text('Delete'),
                        ),
                    ],
                  )
                else
                  const Icon(
                    CupertinoIcons.chevron_forward,
                    color: FlumusicColors.onSurfaceVariant,
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _PlaylistCollage extends StatelessWidget {
  const _PlaylistCollage({
    required this.artworkUrls,
    this.size = 56.0,
  });

  final List<String> artworkUrls;
  final double size;

  String? _urlAt(int index) {
    if (index < artworkUrls.length) {
      return artworkUrls[index];
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final double cellLogicalSize = size * 0.5;
    final double cellIconSize = (size * 0.25).clamp(14.0, 32.0);
    return ClipRRect(
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: SizedBox(
        width: size,
        height: size,
        child: Column(
          children: <Widget>[
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: _ArtworkCell(
                      artworkUrl: _urlAt(0),
                      iconSize: cellIconSize,
                      logicalSize: cellLogicalSize,
                    ),
                  ),
                  const SizedBox(width: 1.0),
                  Expanded(
                    child: _ArtworkCell(
                      artworkUrl: _urlAt(1),
                      iconSize: cellIconSize,
                      logicalSize: cellLogicalSize,
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 1.0),
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: _ArtworkCell(
                      artworkUrl: _urlAt(2),
                      iconSize: cellIconSize,
                      logicalSize: cellLogicalSize,
                    ),
                  ),
                  const SizedBox(width: 1.0),
                  Expanded(
                    child: _ArtworkCell(
                      artworkUrl: _urlAt(3),
                      iconSize: cellIconSize,
                      logicalSize: cellLogicalSize,
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _TrackListSection extends StatelessWidget {
  const _TrackListSection({
    required this.tracks,
    this.trackDownloadStatus,
    this.onToggleTrackDownload,
    required this.onTrackTap,
    this.onTrackLongPress,
  });

  final List<Track> tracks;
  final DownloadStatus Function(TrackId trackId)? trackDownloadStatus;
  final ValueChanged<Track>? onToggleTrackDownload;
  final ValueChanged<Track>? onTrackTap;
  final ValueChanged<Track>? onTrackLongPress;

  @override
  Widget build(BuildContext context) {
    return Column(
      children: tracks.map((Track track) {
        final DownloadStatus status =
            trackDownloadStatus?.call(track.id) ?? DownloadStatus.available;
        return Material(
          type: MaterialType.transparency,
          child: InkWell(
            borderRadius: BorderRadius.circular(FlumusicRadius.base),
            onTap: () => onTrackTap?.call(track),
            onLongPress: onTrackLongPress == null
                ? null
                : () => onTrackLongPress!(track),
            child: Padding(
              padding: const EdgeInsets.symmetric(
                vertical: FlumusicSpacing.sm,
              ),
              child: Row(
                children: <Widget>[
                  ClipRRect(
                    borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                    child: SizedBox(
                      width: 48.0,
                      height: 48.0,
                      child: _ArtworkCell(
                        artworkUrl: track.artworkUrl,
                        iconSize: 22.0,
                        logicalSize: 48.0,
                      ),
                    ),
                  ),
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
                  if (onToggleTrackDownload != null)
                    _TrackDownloadButton(
                      trackId: track.id.externalId,
                      status: status,
                      onPressed: () => onToggleTrackDownload!(track),
                    ),
                  const SizedBox(width: FlumusicSpacing.xs),
                  Text(
                    _formatTrackDuration(track.durationMs),
                    style: FlumusicTypography.tabular(
                      FlumusicTypography.bodySm,
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      }).toList(growable: false),
    );
  }
}

class _TrackDownloadButton extends StatelessWidget {
  const _TrackDownloadButton({
    required this.trackId,
    required this.status,
    required this.onPressed,
  });

  final String trackId;
  final DownloadStatus status;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return IconButton(
      key: ValueKey<String>('track_download_button_$trackId'),
      onPressed: onPressed,
      visualDensity: VisualDensity.compact,
      tooltip: switch (status) {
        DownloadStatus.downloaded => 'Eliminar descarga',
        DownloadStatus.downloading => 'Cancelar descarga',
        DownloadStatus.available || DownloadStatus.failed => 'Descargar',
      },
      icon: switch (status) {
        DownloadStatus.downloading => const SizedBox(
            width: 18.0,
            height: 18.0,
            child: CircularProgressIndicator(
              strokeWidth: 2.0,
              color: FlumusicColors.accent,
            ),
          ),
        DownloadStatus.downloaded => const Icon(
            CupertinoIcons.checkmark_circle_fill,
            size: 20.0,
            color: FlumusicColors.accent,
          ),
        DownloadStatus.available || DownloadStatus.failed => Icon(
            CupertinoIcons.arrow_down_circle,
            size: 20.0,
            color: status == DownloadStatus.failed
                ? FlumusicColors.error
                : FlumusicColors.muted,
          ),
      },
    );
  }
}

/// Detail view for a user-created local [Playlist] with 1-tap full playlist
/// download and per-track offline download actions.
class LocalPlaylistDetailScreen extends StatelessWidget {
  const LocalPlaylistDetailScreen({
    super.key,
    required this.playlist,
    required this.tracks,
    this.artworkUrls = const <String>[],
    this.isPowerSaveMode = false,
    this.ambientPalette,
    this.bottomPadding = FlumusicSpacing.section,
    this.trackDownloadStatus,
    this.onPlayAll,
    this.onShufflePlay,
    this.onDownloadAll,
    this.onTrackTap,
    this.onToggleTrackDownload,
    this.onTrackMenuTap,
  });

  final Playlist playlist;
  final List<Track> tracks;
  final List<String> artworkUrls;
  final bool isPowerSaveMode;
  final AlbumPalette? ambientPalette;
  final double bottomPadding;
  final DownloadStatus Function(TrackId trackId)? trackDownloadStatus;
  final ValueChanged<List<Track>>? onPlayAll;
  final ValueChanged<List<Track>>? onShufflePlay;
  final ValueChanged<List<Track>>? onDownloadAll;
  final void Function(List<Track> tracks, int index)? onTrackTap;
  final ValueChanged<Track>? onToggleTrackDownload;
  final ValueChanged<Track>? onTrackMenuTap;

  @override
  Widget build(BuildContext context) {
    final double topInset = MediaQuery.paddingOf(context).top;
    final bool allDownloaded = tracks.isNotEmpty &&
        trackDownloadStatus != null &&
        tracks.every(
          (Track t) =>
              trackDownloadStatus!(t.id) == DownloadStatus.downloaded,
        );

    final ThemeData theme = Theme.of(context);
    final ColorScheme scheme = theme.colorScheme;
    return Scaffold(
      backgroundColor: theme.scaffoldBackgroundColor,
      body: AmbientBackground(
        palette: ambientPalette,
        isPowerSaveMode: isPowerSaveMode,
        child: SafeArea(
          top: false,
          child: CustomScrollView(
            slivers: <Widget>[
              SliverToBoxAdapter(
                child: Padding(
                  padding: EdgeInsets.fromLTRB(
                    FlumusicSpacing.pageMargin,
                    topInset + FlumusicSpacing.sm,
                    FlumusicSpacing.pageMargin,
                    FlumusicSpacing.md,
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.center,
                    children: <Widget>[
                      Align(
                        alignment: Alignment.centerLeft,
                        child: Container(
                          width: 40.0,
                          height: 40.0,
                          decoration: BoxDecoration(
                            color: scheme.surfaceContainerLow.withValues(
                              alpha: 0.75,
                            ),
                            borderRadius: BorderRadius.circular(
                              FlumusicRadius.full,
                            ),
                            border: Border.all(
                              color: scheme.outline,
                            ),
                          ),
                          child: IconButton(
                            onPressed: () => Navigator.of(context).maybePop(),
                            tooltip: 'Atrás',
                            padding: EdgeInsets.zero,
                            icon: Icon(
                              CupertinoIcons.chevron_back,
                              color: scheme.onSurface,
                              size: 22.0,
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(height: FlumusicSpacing.md),
                      ClipRRect(
                        borderRadius: FlumusicRadius.xlRadius,
                        child: _PlaylistCollage(
                          artworkUrls: artworkUrls,
                          size: 180.0,
                        ),
                      ),
                      const SizedBox(height: FlumusicSpacing.lg),
                      Text(
                        playlist.name,
                        style: FlumusicTypography.displayLgMobile,
                        textAlign: TextAlign.center,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                      ),
                      const SizedBox(height: FlumusicSpacing.xs),
                      Text(
                        tracks.length == 1
                            ? '1 canción'
                            : '${tracks.length} canciones',
                        style: FlumusicTypography.tabular(
                          FlumusicTypography.bodySm,
                        ).copyWith(color: FlumusicColors.muted),
                      ),
                      const SizedBox(height: FlumusicSpacing.lg),
                      Wrap(
                        alignment: WrapAlignment.center,
                        spacing: FlumusicSpacing.sm + 4.0,
                        runSpacing: FlumusicSpacing.sm,
                        children: <Widget>[
                          FilledButton.icon(
                            onPressed: tracks.isNotEmpty
                                ? () => onPlayAll?.call(tracks)
                                : null,
                            style: FilledButton.styleFrom(
                              backgroundColor: FlumusicColors.primary,
                              foregroundColor: FlumusicColors.onPrimary,
                              padding: const EdgeInsets.symmetric(
                                horizontal: FlumusicSpacing.lg,
                                vertical: FlumusicSpacing.sm + 4.0,
                              ),
                              shape: const StadiumBorder(),
                            ),
                            icon: const Icon(
                              CupertinoIcons.play_fill,
                              size: 20.0,
                            ),
                            label: const Text('Reproducir todo'),
                          ),
                          OutlinedButton.icon(
                            onPressed: tracks.isNotEmpty
                                ? () => onShufflePlay?.call(tracks)
                                : null,
                            style: OutlinedButton.styleFrom(
                              foregroundColor: FlumusicColors.onSurface,
                              side: const BorderSide(
                                color: FlumusicColors.glassBorder,
                              ),
                              backgroundColor: FlumusicColors
                                  .surfaceContainerLow
                                  .withValues(alpha: 0.7),
                              padding: const EdgeInsets.symmetric(
                                horizontal: FlumusicSpacing.lg,
                                vertical: FlumusicSpacing.sm + 4.0,
                              ),
                              shape: const StadiumBorder(),
                            ),
                            icon: const Icon(
                              CupertinoIcons.shuffle,
                              size: 18.0,
                            ),
                            label: const Text('Aleatorio'),
                          ),
                          if (onDownloadAll != null && tracks.isNotEmpty)
                            IconButton(
                              key: const ValueKey<String>(
                                'playlist_detail_download_all_button',
                              ),
                              onPressed: () => onDownloadAll!(tracks),
                              tooltip: allDownloaded
                                  ? 'Playlist descargada'
                                  : 'Descargar playlist completa',
                              style: IconButton.styleFrom(
                                foregroundColor: allDownloaded
                                    ? FlumusicColors.accent
                                    : FlumusicColors.onSurface,
                                backgroundColor: FlumusicColors
                                    .surfaceContainerLow
                                    .withValues(alpha: 0.7),
                                side: const BorderSide(
                                  color: FlumusicColors.glassBorder,
                                ),
                              ),
                              icon: Icon(
                                allDownloaded
                                    ? CupertinoIcons.checkmark_circle_fill
                                    : CupertinoIcons.arrow_down_circle,
                                size: 22.0,
                              ),
                            ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
              if (tracks.isEmpty)
                const SliverFillRemaining(
                  hasScrollBody: false,
                  child: FlumusicEmptyState(
                    icon: CupertinoIcons.music_note_list,
                    title: 'Playlist vacía',
                    subtitle: 'Agrega canciones desde Buscar o Inicio.',
                  ),
                )
              else
                SliverPadding(
                  padding: EdgeInsets.fromLTRB(
                    FlumusicSpacing.pageMargin,
                    FlumusicSpacing.sm,
                    FlumusicSpacing.pageMargin,
                    bottomPadding,
                  ),
                  sliver: SliverList.builder(
                    itemCount: tracks.length,
                    itemBuilder: (BuildContext context, int index) {
                      final Track track = tracks[index];
                      final DownloadStatus status =
                          trackDownloadStatus?.call(track.id) ??
                              DownloadStatus.available;
                      return Material(
                        type: MaterialType.transparency,
                        child: InkWell(
                          borderRadius:
                              BorderRadius.circular(FlumusicRadius.base),
                          onTap: () => onTrackTap?.call(tracks, index),
                          onLongPress: onTrackMenuTap == null
                              ? null
                              : () => onTrackMenuTap!(track),
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                              vertical: FlumusicSpacing.sm,
                            ),
                            child: Row(
                              children: <Widget>[
                                ClipRRect(
                                  borderRadius:
                                      BorderRadius.circular(FlumusicRadius.sm),
                                  child: SizedBox(
                                    width: 48.0,
                                    height: 48.0,
                                    child: _ArtworkCell(
                                      artworkUrl: track.artworkUrl,
                                      iconSize: 22.0,
                                      logicalSize: 48.0,
                                    ),
                                  ),
                                ),
                                const SizedBox(width: FlumusicSpacing.md),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: <Widget>[
                                      Text(
                                        track.title,
                                        style: FlumusicTypography.titleMd,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                      if (track.artist.trim().isNotEmpty)
                                        Text(
                                          track.artist,
                                          style: FlumusicTypography.bodySm,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                        ),
                                    ],
                                  ),
                                ),
                                if (onToggleTrackDownload != null)
                                  _TrackDownloadButton(
                                    trackId: track.id.externalId,
                                    status: status,
                                    onPressed: () =>
                                        onToggleTrackDownload!(track),
                                  ),
                                const SizedBox(width: FlumusicSpacing.xs),
                                Text(
                                  _formatTrackDuration(track.durationMs),
                                  style: FlumusicTypography.tabular(
                                    FlumusicTypography.bodySm,
                                  ),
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
          ),
        ),
      ),
    );
  }
}

class _ArtworkCell extends StatelessWidget {
  const _ArtworkCell({
    required this.artworkUrl,
    this.iconSize = 14.0,
    this.logicalSize = 32.0,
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
    final ColorScheme scheme = Theme.of(context).colorScheme;
    return Container(
      color: scheme.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        CupertinoIcons.music_note,
        color: scheme.onSurfaceVariant,
        size: iconSize,
      ),
    );
  }
}

String _formatTrackDuration(BigInt durationMs) {
  final int totalSeconds = (durationMs ~/ BigInt.from(1000)).toInt();
  final int minutes = totalSeconds ~/ 60;
  final int seconds = totalSeconds % 60;
  final String paddedSeconds = seconds.toString().padLeft(2, '0');
  return '$minutes:$paddedSeconds';
}

String _formatPlaylistDuration(BigInt durationMs) {
  final int totalMinutes = (durationMs ~/ BigInt.from(60000)).toInt();
  final int hours = totalMinutes ~/ 60;
  final int minutes = totalMinutes % 60;
  if (hours > 0) {
    return '${hours}h ${minutes}m';
  }
  return '${minutes}m';
}
