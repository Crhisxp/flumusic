// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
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
    this.errorTitle = 'Library unavailable',
    this.errorMessage = 'Failed to read your local library. Please retry.',
    this.errorCode,
    this.onTabChanged,
    this.onCreatePlaylist,
    this.onImportPlaylist,
    this.onTrackTap,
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
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final ValueChanged<LibraryTab>? onTabChanged;
  final VoidCallback? onCreatePlaylist;
  final VoidCallback? onImportPlaylist;
  final ValueChanged<Track>? onTrackTap;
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
            return _TrackListSection(
              tracks: widget.favorites,
              onTrackTap: widget.onTrackTap,
            );
          case LibraryTab.history:
            if (widget.history.isEmpty) {
              return _buildTabEmptyState();
            }
            return _TrackListSection(
              tracks: widget.history,
              onTrackTap: widget.onTrackTap,
            );
        }
    }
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
            (Playlist playlist) => Padding(
              padding: const EdgeInsets.only(bottom: FlumusicSpacing.sm + 4.0),
              child: _PlaylistCard(
                playlist: playlist,
                artworkUrls:
                    widget.playlistArtworkUrls[playlist.id] ?? const <String>[],
                durationMs: widget.playlistDurationsMs[playlist.id],
                isPowerSaveMode: widget.isPowerSaveMode,
                onTap: () => widget.onPlaylistTap?.call(playlist),
                onRename: widget.onRenamePlaylist == null
                    ? null
                    : () => widget.onRenamePlaylist!(playlist),
                onDelete: widget.onDeletePlaylist == null
                    ? null
                    : () => widget.onDeletePlaylist!(playlist),
              ),
            ),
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
                    color: isActive
                        ? FlumusicColors.surfaceContainer
                        : Colors.transparent,
                    borderRadius:
                        BorderRadius.circular(FlumusicRadius.sm + 2.0),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    _labelFor(tab),
                    style: FlumusicTypography.labelMd.copyWith(
                      color: isActive
                          ? FlumusicColors.onSurface
                          : FlumusicColors.onSurfaceVariant,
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
    required this.onTap,
    this.onRename,
    this.onDelete,
  });

  final Playlist playlist;
  final List<String> artworkUrls;
  final BigInt? durationMs;
  final bool isPowerSaveMode;
  final VoidCallback onTap;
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
                if (onRename != null || onDelete != null)
                  PopupMenuButton<String>(
                    tooltip: 'Playlist actions',
                    icon: const Icon(
                      CupertinoIcons.ellipsis,
                      color: FlumusicColors.onSurfaceVariant,
                    ),
                    color: FlumusicColors.surfaceContainer,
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
  const _PlaylistCollage({required this.artworkUrls});

  final List<String> artworkUrls;

  String? _urlAt(int index) {
    if (index < artworkUrls.length) {
      return artworkUrls[index];
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    return ClipRRect(
      borderRadius: BorderRadius.circular(FlumusicRadius.sm),
      child: SizedBox(
        width: 56.0,
        height: 56.0,
        child: Column(
          children: <Widget>[
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(child: _ArtworkCell(artworkUrl: _urlAt(0))),
                  const SizedBox(width: 1.0),
                  Expanded(child: _ArtworkCell(artworkUrl: _urlAt(1))),
                ],
              ),
            ),
            const SizedBox(height: 1.0),
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(child: _ArtworkCell(artworkUrl: _urlAt(2))),
                  const SizedBox(width: 1.0),
                  Expanded(child: _ArtworkCell(artworkUrl: _urlAt(3))),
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
    required this.onTrackTap,
  });

  final List<Track> tracks;
  final ValueChanged<Track>? onTrackTap;

  @override
  Widget build(BuildContext context) {
    return Column(
      children: tracks
          .map(
            (Track track) => Material(
              type: MaterialType.transparency,
              child: InkWell(
                borderRadius: BorderRadius.circular(FlumusicRadius.base),
                onTap: () => onTrackTap?.call(track),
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
                      const SizedBox(width: FlumusicSpacing.sm),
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
            ),
          )
          .toList(growable: false),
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
    return Container(
      color: FlumusicColors.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        CupertinoIcons.music_note,
        color: FlumusicColors.onSurfaceVariant,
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
