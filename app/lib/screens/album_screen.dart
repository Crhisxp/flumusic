import 'dart:async';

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
import '../widgets/state_views.dart';

/// Callback used to fetch an [AlbumDetail] by InnerTube browse ID.
typedef AlbumDetailFetcher = Future<AlbumDetail> Function(String browseId);

/// Album detail screen displaying square artwork, tappable artist metadata,
/// play/shuffle controls, and a numbered track listing.
class AlbumScreen extends StatefulWidget {
  const AlbumScreen({
    super.key,
    required this.browseId,
    this.initialTitle,
    this.initialArtist,
    this.initialArtworkUrl,
    this.fetchAlbumDetail,
    this.detail,
    this.onPlayAll,
    this.onShufflePlay,
    this.onDownloadAll,
    this.trackDownloadStatus,
    this.onToggleTrackDownload,
    this.onTrackTap,
    this.onArtistTap,
    this.isPowerSaveMode = false,
    this.ambientPalette,
    this.bottomPadding = FlumusicSpacing.section,
  });

  final String browseId;
  final String? initialTitle;
  final String? initialArtist;
  final String? initialArtworkUrl;
  final AlbumDetailFetcher? fetchAlbumDetail;
  final AlbumDetail? detail;
  final ValueChanged<List<Track>>? onPlayAll;
  final ValueChanged<List<Track>>? onShufflePlay;
  final ValueChanged<List<Track>>? onDownloadAll;
  final DownloadStatus Function(TrackId trackId)? trackDownloadStatus;
  final ValueChanged<Track>? onToggleTrackDownload;
  final void Function(List<Track> tracks, int index)? onTrackTap;
  final void Function(String artistName, String? browseId)? onArtistTap;
  final bool isPowerSaveMode;
  final AlbumPalette? ambientPalette;
  final double bottomPadding;

  @override
  State<AlbumScreen> createState() => _AlbumScreenState();
}

class _AlbumScreenState extends State<AlbumScreen> {
  AlbumDetail? _detail;
  FlumusicViewState _viewState = FlumusicViewState.loading;
  String? _errorMessage;
  int _loadGeneration = 0;

  @override
  void initState() {
    super.initState();
    if (widget.detail != null) {
      _detail = widget.detail;
      _viewState = FlumusicViewState.active;
    } else if (widget.fetchAlbumDetail != null) {
      unawaited(_loadDetail());
    } else {
      _viewState = FlumusicViewState.empty;
    }
  }

  @override
  void didUpdateWidget(covariant AlbumScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.detail != null && widget.detail != oldWidget.detail) {
      _detail = widget.detail;
      _viewState = FlumusicViewState.active;
      _errorMessage = null;
    } else if (oldWidget.browseId != widget.browseId) {
      if (widget.detail != null) {
        _detail = widget.detail;
        _viewState = FlumusicViewState.active;
        _errorMessage = null;
      } else if (widget.fetchAlbumDetail != null) {
        unawaited(_loadDetail());
      }
    }
  }

  Future<void> _loadDetail() async {
    final AlbumDetailFetcher? fetcher = widget.fetchAlbumDetail;
    if (fetcher == null) {
      return;
    }
    final int generation = ++_loadGeneration;
    setState(() {
      _viewState = FlumusicViewState.loading;
      _errorMessage = null;
    });
    try {
      final AlbumDetail result = await fetcher(widget.browseId);
      if (!mounted || generation != _loadGeneration) {
        return;
      }
      setState(() {
        _detail = result;
        _viewState = FlumusicViewState.active;
        _errorMessage = null;
      });
    } catch (_) {
      if (!mounted || generation != _loadGeneration) {
        return;
      }
      setState(() {
        _viewState = FlumusicViewState.error;
        _errorMessage =
            'No se pudo cargar la información del álbum. Intenta nuevamente.';
      });
    }
  }

  void _handleBack() {
    Navigator.of(context).maybePop();
  }

  String _displayTitle(AlbumDetail? detail) {
    final String? loaded = detail?.title.trim();
    if (loaded != null && loaded.isNotEmpty) {
      return loaded;
    }
    final String? initial = widget.initialTitle?.trim();
    if (initial != null && initial.isNotEmpty) {
      return initial;
    }
    return 'Álbum';
  }

  String _displayArtist(AlbumDetail? detail) {
    final String? loaded = detail?.artist.trim();
    if (loaded != null && loaded.isNotEmpty) {
      return loaded;
    }
    final String? initial = widget.initialArtist?.trim();
    if (initial != null && initial.isNotEmpty) {
      return initial;
    }
    return '';
  }

  String? _displayArtworkUrl(AlbumDetail? detail) {
    final String? loaded = detail?.artworkUrl?.trim();
    if (loaded != null && loaded.isNotEmpty) {
      return loaded;
    }
    final String? initial = widget.initialArtworkUrl?.trim();
    if (initial != null && initial.isNotEmpty) {
      return initial;
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final AlbumDetail? detail = _detail;
    return Scaffold(
      backgroundColor: FlumusicColors.obsidian,
      body: AmbientBackground(
        palette: widget.ambientPalette,
        isPowerSaveMode: widget.isPowerSaveMode,
        child: SafeArea(
          top: false,
          child: _buildBody(context, detail),
        ),
      ),
    );
  }

  Widget _buildBody(BuildContext context, AlbumDetail? detail) {
    final String title = _displayTitle(detail);
    final String artist = _displayArtist(detail);
    final String? artworkUrl = _displayArtworkUrl(detail);

    switch (_viewState) {
      case FlumusicViewState.loading:
        return Column(
          children: <Widget>[
            _AlbumHeader(
              title: title,
              artist: artist,
              artistBrowseId: null,
              year: null,
              trackCount: null,
              artworkUrl: artworkUrl,
              onBack: _handleBack,
              onArtistTap: null,
              onPlayAll: null,
              onShufflePlay: null,
            ),
            Expanded(
              child: FlumusicSkeletonList(
                isPowerSaveMode: widget.isPowerSaveMode,
              ),
            ),
          ],
        );
      case FlumusicViewState.error:
        return Column(
          children: <Widget>[
            _AlbumHeader(
              title: title,
              artist: artist,
              artistBrowseId: null,
              year: null,
              trackCount: null,
              artworkUrl: artworkUrl,
              onBack: _handleBack,
              onArtistTap: null,
              onPlayAll: null,
              onShufflePlay: null,
            ),
            Expanded(
              child: Center(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.all(FlumusicSpacing.pageMargin),
                  child: FlumusicErrorCard(
                    title: 'Error al cargar álbum',
                    message: _errorMessage ??
                        'No se pudo cargar la información del álbum.',
                    onRetry: () => unawaited(_loadDetail()),
                    isPowerSaveMode: widget.isPowerSaveMode,
                  ),
                ),
              ),
            ),
          ],
        );
      case FlumusicViewState.empty:
        return Column(
          children: <Widget>[
            _AlbumHeader(
              title: title,
              artist: artist,
              artistBrowseId: null,
              year: null,
              trackCount: 0,
              artworkUrl: artworkUrl,
              onBack: _handleBack,
              onArtistTap: null,
              onPlayAll: null,
              onShufflePlay: null,
            ),
            const Expanded(
              child: FlumusicEmptyState(
                icon: CupertinoIcons.music_albums,
                title: 'Álbum sin pistas',
                subtitle: 'No se encontraron canciones para este lanzamiento.',
              ),
            ),
          ],
        );
      case FlumusicViewState.active:
        if (detail == null) {
          return const SizedBox.shrink();
        }
        final List<Track> tracks = detail.tracks;
        final VoidCallback? artistTap =
            (artist.isNotEmpty && widget.onArtistTap != null)
                ? () => widget.onArtistTap!(artist, detail.artistBrowseId)
                : null;

        return CustomScrollView(
          slivers: <Widget>[
            SliverToBoxAdapter(
              child: _AlbumHeader(
                title: title,
                artist: artist,
                artistBrowseId: detail.artistBrowseId,
                year: detail.year,
                trackCount: tracks.length,
                artworkUrl: artworkUrl,
                onBack: _handleBack,
                onArtistTap: artistTap,
                onPlayAll: tracks.isNotEmpty
                    ? () => widget.onPlayAll?.call(tracks)
                    : null,
                onShufflePlay: tracks.isNotEmpty
                    ? () => widget.onShufflePlay?.call(tracks)
                    : null,
                onDownloadAll:
                    (tracks.isNotEmpty && widget.onDownloadAll != null)
                        ? () => widget.onDownloadAll!(tracks)
                        : null,
                allDownloaded: tracks.isNotEmpty &&
                    widget.trackDownloadStatus != null &&
                    tracks.every(
                      (Track t) =>
                          widget.trackDownloadStatus!(t.id) ==
                          DownloadStatus.downloaded,
                    ),
              ),
            ),
            if (tracks.isEmpty)
              const SliverFillRemaining(
                hasScrollBody: false,
                child: FlumusicEmptyState(
                  icon: CupertinoIcons.music_albums,
                  title: 'Álbum sin pistas',
                  subtitle: 'No se encontraron canciones para este lanzamiento.',
                ),
              )
            else
              SliverPadding(
                padding: EdgeInsets.fromLTRB(
                  FlumusicSpacing.pageMargin,
                  FlumusicSpacing.sm,
                  FlumusicSpacing.pageMargin,
                  widget.bottomPadding,
                ),
                sliver: SliverList.builder(
                  itemCount: tracks.length,
                  itemBuilder: (BuildContext context, int index) {
                    final Track track = tracks[index];
                    return _AlbumTrackRow(
                      trackNumber: index + 1,
                      track: track,
                      downloadStatus:
                          widget.trackDownloadStatus?.call(track.id) ??
                              DownloadStatus.available,
                      onToggleDownload: widget.onToggleTrackDownload == null
                          ? null
                          : () => widget.onToggleTrackDownload!(track),
                      onTap: () => widget.onTrackTap?.call(tracks, index),
                    );
                  },
                ),
              ),
          ],
        );
    }
  }
}

class _AlbumHeader extends StatelessWidget {
  const _AlbumHeader({
    required this.title,
    required this.artist,
    required this.artistBrowseId,
    required this.year,
    required this.trackCount,
    required this.artworkUrl,
    required this.onBack,
    required this.onArtistTap,
    required this.onPlayAll,
    required this.onShufflePlay,
    this.onDownloadAll,
    this.allDownloaded = false,
  });

  final String title;
  final String artist;
  final String? artistBrowseId;
  final String? year;
  final int? trackCount;
  final String? artworkUrl;
  final VoidCallback onBack;
  final VoidCallback? onArtistTap;
  final VoidCallback? onPlayAll;
  final VoidCallback? onShufflePlay;
  final VoidCallback? onDownloadAll;
  final bool allDownloaded;

  @override
  Widget build(BuildContext context) {
    final double topInset = MediaQuery.paddingOf(context).top;
    final String? trimmedYear = year?.trim();
    final List<String> metaParts = <String>[
      if (trimmedYear != null && trimmedYear.isNotEmpty) trimmedYear,
      if (trackCount != null)
        trackCount == 1 ? '1 canción' : '$trackCount canciones',
    ];
    final String metaLabel = metaParts.join(' · ');

    return Padding(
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
                color: FlumusicColors.obsidian.withValues(alpha: 0.55),
                borderRadius: BorderRadius.circular(FlumusicRadius.full),
                border: Border.all(color: FlumusicColors.glassBorder),
              ),
              child: IconButton(
                onPressed: onBack,
                tooltip: 'Atrás',
                padding: EdgeInsets.zero,
                icon: const Icon(
                  CupertinoIcons.chevron_back,
                  color: FlumusicColors.onSurface,
                  size: 22.0,
                ),
              ),
            ),
          ),
          const SizedBox(height: FlumusicSpacing.md),
          RepaintBoundary(
            child: _AlbumHeroArtwork(artworkUrl: artworkUrl),
          ),
          const SizedBox(height: FlumusicSpacing.lg),
          Text(
            title,
            style: FlumusicTypography.displayLgMobile,
            textAlign: TextAlign.center,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
          if (artist.isNotEmpty) ...<Widget>[
            const SizedBox(height: FlumusicSpacing.xs),
            if (onArtistTap != null)
              Semantics(
                button: true,
                label: 'Ver artista $artist',
                child: Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    key: const ValueKey<String>('album_artist_link'),
                    onTap: onArtistTap,
                    borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.sm,
                        vertical: FlumusicSpacing.xs,
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Flexible(
                            child: Text(
                              artist,
                              style: FlumusicTypography.titleMd.copyWith(
                                color: FlumusicColors.accent,
                              ),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          const SizedBox(width: 2.0),
                          const Icon(
                            CupertinoIcons.chevron_forward,
                            size: 18.0,
                            color: FlumusicColors.accent,
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              )
            else
              Text(
                artist,
                style: FlumusicTypography.titleMd.copyWith(
                  color: FlumusicColors.onSurfaceVariant,
                ),
                textAlign: TextAlign.center,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
          ],
          if (metaLabel.isNotEmpty) ...<Widget>[
            const SizedBox(height: FlumusicSpacing.xs),
            Text(
              metaLabel,
              style: FlumusicTypography.tabular(FlumusicTypography.bodySm)
                  .copyWith(color: FlumusicColors.muted),
            ),
          ],
          const SizedBox(height: FlumusicSpacing.lg),
          Wrap(
            alignment: WrapAlignment.center,
            spacing: FlumusicSpacing.sm + 4.0,
            runSpacing: FlumusicSpacing.sm,
            children: <Widget>[
              FilledButton.icon(
                key: const ValueKey<String>('album_play_all_button'),
                onPressed: onPlayAll,
                style: FilledButton.styleFrom(
                  backgroundColor: FlumusicColors.primary,
                  foregroundColor: FlumusicColors.onPrimary,
                  disabledBackgroundColor:
                      FlumusicColors.surfaceContainer.withValues(alpha: 0.7),
                  disabledForegroundColor: FlumusicColors.muted,
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.lg,
                    vertical: FlumusicSpacing.sm + 4.0,
                  ),
                  shape: const StadiumBorder(),
                ),
                icon: const Icon(CupertinoIcons.play_fill, size: 22.0),
                label: const Text('Reproducir todo'),
              ),
              OutlinedButton.icon(
                key: const ValueKey<String>('album_shuffle_button'),
                onPressed: onShufflePlay,
                style: OutlinedButton.styleFrom(
                  foregroundColor: FlumusicColors.onSurface,
                  disabledForegroundColor: FlumusicColors.muted,
                  side: const BorderSide(color: FlumusicColors.glassBorder),
                  backgroundColor:
                      FlumusicColors.surfaceContainerLow.withValues(alpha: 0.7),
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.lg,
                    vertical: FlumusicSpacing.sm + 4.0,
                  ),
                  shape: const StadiumBorder(),
                ),
                icon: const Icon(CupertinoIcons.shuffle, size: 20.0),
                label: const Text('Aleatorio'),
              ),
              if (onDownloadAll != null)
                IconButton(
                  key: const ValueKey<String>('album_download_all_button'),
                  onPressed: onDownloadAll,
                  tooltip: allDownloaded
                      ? 'Álbum descargado'
                      : 'Descargar álbum sin conexión',
                  style: IconButton.styleFrom(
                    foregroundColor: allDownloaded
                        ? FlumusicColors.accent
                        : FlumusicColors.onSurface,
                    backgroundColor:
                        FlumusicColors.surfaceContainerLow.withValues(alpha: 0.7),
                    side: const BorderSide(color: FlumusicColors.glassBorder),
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
    );
  }
}

class _AlbumHeroArtwork extends StatelessWidget {
  const _AlbumHeroArtwork({required this.artworkUrl});

  final String? artworkUrl;

  @override
  Widget build(BuildContext context) {
    final String? url = artworkUrl?.trim();
    final bool hasUrl = url != null && url.isNotEmpty;
    final BorderRadius radius = BorderRadius.circular(FlumusicRadius.xl);

    return Container(
      width: 220.0,
      height: 220.0,
      decoration: BoxDecoration(
        borderRadius: radius,
        boxShadow: <BoxShadow>[
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.48),
            blurRadius: 28.0,
            offset: const Offset(0.0, 14.0),
          ),
        ],
      ),
      child: ClipRRect(
        borderRadius: radius,
        child: hasUrl
            ? FlumusicNetworkImage(
                url: url,
                logicalCacheWidth: 220.0,
                logicalCacheHeight: 220.0,
                fit: BoxFit.cover,
                errorBuilder: (_, __, ___) => const _AlbumArtworkPlaceholder(),
              )
            : const _AlbumArtworkPlaceholder(),
      ),
    );
  }
}

class _AlbumArtworkPlaceholder extends StatelessWidget {
  const _AlbumArtworkPlaceholder();

  @override
  Widget build(BuildContext context) {
    return Container(
      color: FlumusicColors.surfaceContainer,
      alignment: Alignment.center,
      child: const Icon(
        CupertinoIcons.music_albums_fill,
        size: 72.0,
        color: FlumusicColors.onSurfaceVariant,
      ),
    );
  }
}

class _AlbumTrackRow extends StatelessWidget {
  const _AlbumTrackRow({
    required this.trackNumber,
    required this.track,
    this.downloadStatus = DownloadStatus.available,
    this.onToggleDownload,
    required this.onTap,
  });

  final int trackNumber;
  final Track track;
  final DownloadStatus downloadStatus;
  final VoidCallback? onToggleDownload;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm + 2.0),
          child: Row(
            children: <Widget>[
              SizedBox(
                width: 30.0,
                child: Text(
                  '$trackNumber',
                  textAlign: TextAlign.center,
                  style: FlumusicTypography.tabular(FlumusicTypography.bodySm)
                      .copyWith(color: FlumusicColors.muted),
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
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
              if (onToggleDownload != null)
                IconButton(
                  onPressed: onToggleDownload,
                  visualDensity: VisualDensity.compact,
                  tooltip: switch (downloadStatus) {
                    DownloadStatus.downloaded => 'Eliminar descarga',
                    DownloadStatus.downloading => 'Cancelar descarga',
                    DownloadStatus.available ||
                    DownloadStatus.failed =>
                      'Descargar',
                  },
                  icon: switch (downloadStatus) {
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
                        color: downloadStatus == DownloadStatus.failed
                            ? FlumusicColors.error
                            : FlumusicColors.muted,
                      ),
                  },
                ),
              const SizedBox(width: FlumusicSpacing.xs),
              Text(
                _formatDuration(track.durationMs),
                style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
              ),
            ],
          ),
        ),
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
