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

/// Callback used to fetch an [ArtistDetail] profile.
typedef ArtistDetailFetcher = Future<ArtistDetail> Function({
  required String artistName,
  String? browseId,
});

/// Artist detail screen showing header (banner/avatar), Play All action,
/// top tracks, albums/singles, and videos.
class ArtistScreen extends StatefulWidget {
  const ArtistScreen({
    super.key,
    required this.artistName,
    this.browseId,
    this.fetchArtistDetail,
    this.detail,
    this.onPlayAll,
    this.onTrackTap,
    this.onAlbumTap,
    this.onVideoTap,
    this.isPowerSaveMode = false,
    this.ambientPalette,
    this.bottomPadding = FlumusicSpacing.section,
  });

  final String artistName;
  final String? browseId;
  final ArtistDetailFetcher? fetchArtistDetail;
  final ArtistDetail? detail;
  final ValueChanged<List<Track>>? onPlayAll;
  final void Function(List<Track> tracks, int index)? onTrackTap;
  final ValueChanged<ArtistAlbum>? onAlbumTap;
  final ValueChanged<Track>? onVideoTap;
  final bool isPowerSaveMode;
  final AlbumPalette? ambientPalette;
  final double bottomPadding;

  @override
  State<ArtistScreen> createState() => _ArtistScreenState();
}

class _ArtistScreenState extends State<ArtistScreen> {
  ArtistDetail? _detail;
  FlumusicViewState _viewState = FlumusicViewState.loading;
  String? _errorMessage;
  int _loadGeneration = 0;

  @override
  void initState() {
    super.initState();
    if (widget.detail != null) {
      _detail = widget.detail;
      _viewState = FlumusicViewState.active;
    } else if (widget.fetchArtistDetail != null) {
      unawaited(_loadDetail());
    } else {
      _viewState = FlumusicViewState.empty;
    }
  }

  @override
  void didUpdateWidget(covariant ArtistScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.detail != null && widget.detail != oldWidget.detail) {
      _detail = widget.detail;
      _viewState = FlumusicViewState.active;
      _errorMessage = null;
    } else if (oldWidget.artistName != widget.artistName ||
        oldWidget.browseId != widget.browseId) {
      if (widget.detail != null) {
        _detail = widget.detail;
        _viewState = FlumusicViewState.active;
        _errorMessage = null;
      } else if (widget.fetchArtistDetail != null) {
        unawaited(_loadDetail());
      }
    }
  }

  Future<void> _loadDetail() async {
    final ArtistDetailFetcher? fetcher = widget.fetchArtistDetail;
    if (fetcher == null) {
      return;
    }
    final int generation = ++_loadGeneration;
    setState(() {
      _viewState = FlumusicViewState.loading;
      _errorMessage = null;
    });
    try {
      final ArtistDetail result = await fetcher(
        artistName: widget.artistName,
        browseId: widget.browseId,
      );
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
            'No se pudo cargar la información del artista. Intenta nuevamente.';
      });
    }
  }

  void _handleBack() {
    Navigator.of(context).maybePop();
  }

  @override
  Widget build(BuildContext context) {
    final ArtistDetail? detail = _detail;
    final String displayName =
        (detail != null && detail.name.trim().isNotEmpty)
            ? detail.name
            : widget.artistName;

    return Scaffold(
      backgroundColor: FlumusicColors.obsidian,
      body: AmbientBackground(
        palette: widget.ambientPalette,
        isPowerSaveMode: widget.isPowerSaveMode,
        child: SafeArea(
          top: false,
          child: _buildBody(context, displayName, detail),
        ),
      ),
    );
  }

  Widget _buildBody(
    BuildContext context,
    String displayName,
    ArtistDetail? detail,
  ) {
    switch (_viewState) {
      case FlumusicViewState.loading:
        return Column(
          children: <Widget>[
            _ArtistHeader(
              artistName: displayName,
              avatarUrl: null,
              bannerUrl: null,
              onBack: _handleBack,
              onPlayAll: null,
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
            _ArtistHeader(
              artistName: displayName,
              avatarUrl: null,
              bannerUrl: null,
              onBack: _handleBack,
              onPlayAll: null,
            ),
            Expanded(
              child: Center(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.all(FlumusicSpacing.pageMargin),
                  child: FlumusicErrorCard(
                    title: 'Error al cargar artista',
                    message: _errorMessage ??
                        'No se pudo cargar la información del artista.',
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
            _ArtistHeader(
              artistName: displayName,
              avatarUrl: null,
              bannerUrl: null,
              onBack: _handleBack,
              onPlayAll: null,
            ),
            const Expanded(
              child: FlumusicEmptyState(
                icon: CupertinoIcons.person,
                title: 'Sin contenido disponible',
                subtitle: 'No se encontraron canciones ni álbumes para este artista.',
              ),
            ),
          ],
        );
      case FlumusicViewState.active:
        if (detail == null) {
          return const SizedBox.shrink();
        }
        final List<Track> topTracks = detail.topTracks;
        final List<ArtistAlbum> albums = detail.albums;
        final List<Track> videos = detail.videos;
        final List<Track> playableTracks =
            topTracks.isNotEmpty ? topTracks : videos;
        final bool hasAnyContent =
            topTracks.isNotEmpty || albums.isNotEmpty || videos.isNotEmpty;

        return CustomScrollView(
          slivers: <Widget>[
            SliverToBoxAdapter(
              child: _ArtistHeader(
                artistName: displayName,
                avatarUrl: detail.avatarUrl,
                bannerUrl: detail.bannerUrl,
                onBack: _handleBack,
                onPlayAll: playableTracks.isNotEmpty
                    ? () => widget.onPlayAll?.call(playableTracks)
                    : null,
              ),
            ),
            if (!hasAnyContent)
              const SliverFillRemaining(
                hasScrollBody: false,
                child: FlumusicEmptyState(
                  icon: CupertinoIcons.person,
                  title: 'Sin contenido disponible',
                  subtitle:
                      'No se encontraron canciones ni álbumes para este artista.',
                ),
              )
            else ...<Widget>[
              if (topTracks.isNotEmpty) ...<Widget>[
                const SliverToBoxAdapter(
                  child: _SectionTitle(title: 'Top canciones'),
                ),
                SliverPadding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.pageMargin,
                  ),
                  sliver: SliverList.builder(
                    itemCount: topTracks.length,
                    itemBuilder: (BuildContext context, int index) {
                      final Track track = topTracks[index];
                      return _ArtistTrackRow(
                        track: track,
                        onTap: () => widget.onTrackTap?.call(topTracks, index),
                      );
                    },
                  ),
                ),
              ],
              if (albums.isNotEmpty) ...<Widget>[
                const SliverToBoxAdapter(
                  child: _SectionTitle(title: 'Álbumes y sencillos'),
                ),
                SliverToBoxAdapter(
                  child: SizedBox(
                    height: 220.0,
                    child: ListView.separated(
                      scrollDirection: Axis.horizontal,
                      padding: const EdgeInsets.symmetric(
                        horizontal: FlumusicSpacing.pageMargin,
                      ),
                      itemCount: albums.length,
                      separatorBuilder: (_, __) =>
                          const SizedBox(width: FlumusicSpacing.md),
                      itemBuilder: (BuildContext context, int index) {
                        final ArtistAlbum album = albums[index];
                        return _AlbumCard(
                          album: album,
                          onTap: widget.onAlbumTap != null
                              ? () => widget.onAlbumTap!(album)
                              : null,
                        );
                      },
                    ),
                  ),
                ),
              ],
              if (videos.isNotEmpty) ...<Widget>[
                const SliverToBoxAdapter(
                  child: _SectionTitle(title: 'Videos'),
                ),
                SliverPadding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: FlumusicSpacing.pageMargin,
                  ),
                  sliver: SliverList.builder(
                    itemCount: videos.length,
                    itemBuilder: (BuildContext context, int index) {
                      final Track video = videos[index];
                      return _ArtistVideoRow(
                        video: video,
                        onTap: () => widget.onVideoTap?.call(video),
                      );
                    },
                  ),
                ),
              ],
              SliverToBoxAdapter(
                child: SizedBox(height: widget.bottomPadding),
              ),
            ],
          ],
        );
    }
  }
}

class _ArtistHeader extends StatelessWidget {
  const _ArtistHeader({
    required this.artistName,
    required this.avatarUrl,
    required this.bannerUrl,
    required this.onBack,
    required this.onPlayAll,
  });

  final String artistName;
  final String? avatarUrl;
  final String? bannerUrl;
  final VoidCallback onBack;
  final VoidCallback? onPlayAll;

  @override
  Widget build(BuildContext context) {
    final double topInset = MediaQuery.paddingOf(context).top;
    final String? banner = bannerUrl?.trim();
    final bool hasBanner = banner != null && banner.isNotEmpty;

    return Stack(
      children: <Widget>[
        Positioned.fill(
          child: ClipRect(
            child: Stack(
              fit: StackFit.expand,
              children: <Widget>[
                if (hasBanner)
                  FlumusicNetworkImage(
                    url: banner,
                    logicalCacheWidth: MediaQuery.sizeOf(context).width,
                    logicalCacheHeight: 240.0,
                    fit: BoxFit.cover,
                    errorBuilder: (_, __, ___) => const _BannerFallback(),
                  )
                else
                  const _BannerFallback(),
                const DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: <Color>[
                        FlumusicColors.bannerScrimTop,
                        FlumusicColors.bannerScrimMid,
                        FlumusicColors.obsidian,
                      ],
                      stops: <double>[0.0, 0.55, 1.0],
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
        Padding(
          padding: EdgeInsets.fromLTRB(
            FlumusicSpacing.pageMargin,
            topInset + FlumusicSpacing.sm,
            FlumusicSpacing.pageMargin,
            FlumusicSpacing.lg,
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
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
              Row(
                crossAxisAlignment: CrossAxisAlignment.center,
                children: <Widget>[
                  _ArtistAvatar(avatarUrl: avatarUrl),
                  const SizedBox(width: FlumusicSpacing.md),
                  Expanded(
                    child: Text(
                      artistName,
                      style: FlumusicTypography.displayLgMobile,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ],
              ),
              const SizedBox(height: FlumusicSpacing.md),
              FilledButton.icon(
                key: const ValueKey<String>('artist_play_all_button'),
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
            ],
          ),
        ),
      ],
    );
  }
}

class _BannerFallback extends StatelessWidget {
  const _BannerFallback();

  @override
  Widget build(BuildContext context) {
    return const DecoratedBox(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: <Color>[
            FlumusicColors.artistBannerFallback,
            FlumusicColors.surfaceContainerLow,
            FlumusicColors.obsidian,
          ],
        ),
      ),
    );
  }
}

class _ArtistAvatar extends StatelessWidget {
  const _ArtistAvatar({required this.avatarUrl});

  final String? avatarUrl;

  @override
  Widget build(BuildContext context) {
    final String? url = avatarUrl?.trim();
    final bool hasUrl = url != null && url.isNotEmpty;

    return Container(
      width: 72.0,
      height: 72.0,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: FlumusicColors.surfaceContainer,
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      clipBehavior: Clip.antiAlias,
      child: hasUrl
          ? FlumusicNetworkImage(
              url: url,
              logicalCacheWidth: 72.0,
              logicalCacheHeight: 72.0,
              fit: BoxFit.cover,
              errorBuilder: (_, __, ___) => const _AvatarFallback(),
            )
          : const _AvatarFallback(),
    );
  }
}

class _AvatarFallback extends StatelessWidget {
  const _AvatarFallback();

  @override
  Widget build(BuildContext context) {
    return const Center(
      child: Icon(
        CupertinoIcons.person_fill,
        size: 36.0,
        color: FlumusicColors.onSurfaceVariant,
      ),
    );
  }
}

class _SectionTitle extends StatelessWidget {
  const _SectionTitle({required this.title});

  final String title;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        FlumusicSpacing.pageMargin,
        FlumusicSpacing.lg,
        FlumusicSpacing.pageMargin,
        FlumusicSpacing.sm,
      ),
      child: Text(
        title,
        style: FlumusicTypography.headlineMd,
      ),
    );
  }
}

class _ArtistTrackRow extends StatelessWidget {
  const _ArtistTrackRow({
    required this.track,
    required this.onTap,
  });

  final Track track;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final String subtitle =
        (track.album != null && track.album!.trim().isNotEmpty)
            ? track.album!
            : track.artist;

    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
          child: Row(
            children: <Widget>[
              _SquareArtwork(
                url: track.artworkUrl,
                size: 48.0,
                borderRadius: FlumusicRadius.sm,
                fallbackIcon: CupertinoIcons.music_note,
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
                      subtitle,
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
            ],
          ),
        ),
      ),
    );
  }
}

class _AlbumCard extends StatelessWidget {
  const _AlbumCard({
    required this.album,
    this.onTap,
  });

  final ArtistAlbum album;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final String badgeLabel = album.isSingle ? 'Sencillo' : 'Álbum';
    final String? year = album.year?.trim();
    final bool hasYear = year != null && year.isNotEmpty;

    final Widget card = SizedBox(
      width: 140.0,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          _SquareArtwork(
            url: album.artworkUrl,
            size: 140.0,
            borderRadius: FlumusicRadius.base,
            fallbackIcon: CupertinoIcons.music_albums_fill,
          ),
          const SizedBox(height: FlumusicSpacing.sm),
          Text(
            album.title,
            style: FlumusicTypography.titleMd.copyWith(fontSize: 14.0),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          const SizedBox(height: FlumusicSpacing.xs),
          Row(
            children: <Widget>[
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 6.0,
                  vertical: 2.0,
                ),
                decoration: BoxDecoration(
                  color: FlumusicColors.surfaceContainer,
                  borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                  border: Border.all(color: FlumusicColors.glassBorder),
                ),
                child: Text(
                  badgeLabel,
                  style: FlumusicTypography.labelSm.copyWith(
                    color: FlumusicColors.onSurfaceVariant,
                    fontSize: 10.0,
                  ),
                ),
              ),
              if (hasYear) ...<Widget>[
                const SizedBox(width: FlumusicSpacing.xs + 2.0),
                Flexible(
                  child: Text(
                    year,
                    style: FlumusicTypography.tabular(
                      FlumusicTypography.labelSm,
                    ).copyWith(color: FlumusicColors.muted),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ],
          ),
        ],
      ),
    );

    if (onTap == null) {
      return card;
    }

    return Semantics(
      button: true,
      label: album.title,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(FlumusicRadius.base),
          onTap: onTap,
          child: card,
        ),
      ),
    );
  }
}

class _ArtistVideoRow extends StatelessWidget {
  const _ArtistVideoRow({
    required this.video,
    required this.onTap,
  });

  final Track video;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final String? url = video.artworkUrl?.trim();
    final bool hasUrl = url != null && url.isNotEmpty;

    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
          child: Row(
            children: <Widget>[
              ClipRRect(
                borderRadius: BorderRadius.circular(FlumusicRadius.sm),
                child: SizedBox(
                  width: 96.0,
                  height: 54.0,
                  child: hasUrl
                      ? FlumusicNetworkImage(
                          url: url,
                          logicalCacheWidth: 96.0,
                          logicalCacheHeight: 54.0,
                          fit: BoxFit.cover,
                          errorBuilder: (_, __, ___) => const _VideoFallback(),
                        )
                      : const _VideoFallback(),
                ),
              ),
              const SizedBox(width: FlumusicSpacing.md),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      video.title,
                      style: FlumusicTypography.titleMd,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    Text(
                      video.artist,
                      style: FlumusicTypography.bodySm,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
              const SizedBox(width: FlumusicSpacing.sm),
              Text(
                _formatDuration(video.durationMs),
                style: FlumusicTypography.tabular(FlumusicTypography.bodySm),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _VideoFallback extends StatelessWidget {
  const _VideoFallback();

  @override
  Widget build(BuildContext context) {
    return Container(
      color: FlumusicColors.surfaceContainer,
      alignment: Alignment.center,
      child: const Icon(
        CupertinoIcons.play_circle,
        color: FlumusicColors.onSurfaceVariant,
        size: 24.0,
      ),
    );
  }
}

class _SquareArtwork extends StatelessWidget {
  const _SquareArtwork({
    required this.url,
    required this.size,
    required this.borderRadius,
    required this.fallbackIcon,
  });

  final String? url;
  final double size;
  final double borderRadius;
  final IconData fallbackIcon;

  @override
  Widget build(BuildContext context) {
    final String? trimmed = url?.trim();
    final bool hasUrl = trimmed != null && trimmed.isNotEmpty;

    return ClipRRect(
      borderRadius: BorderRadius.circular(borderRadius),
      child: SizedBox(
        width: size,
        height: size,
        child: hasUrl
            ? FlumusicNetworkImage(
                url: trimmed,
                logicalCacheWidth: size,
                logicalCacheHeight: size,
                fit: BoxFit.cover,
                errorBuilder: (_, __, ___) => _placeholder(),
              )
            : _placeholder(),
      ),
    );
  }

  Widget _placeholder() {
    return Container(
      color: FlumusicColors.surfaceContainer,
      alignment: Alignment.center,
      child: Icon(
        fallbackIcon,
        color: FlumusicColors.onSurfaceVariant,
        size: size * 0.42,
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
