import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart' show SchedulerBinding, SchedulerPhase;
import 'package:flutter/services.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../state/flumusic_controller.dart';
import '../state/playback_error_formatter.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/glass_surface.dart';
import '../widgets/import_playlist_dialog.dart';
import '../widgets/liquid_glass_tuner.dart';
import '../widgets/lyrics_appearance_sheet.dart';
import '../widgets/mini_player.dart';
import '../widgets/state_views.dart';
import '../widgets/track_actions_sheet.dart';
import 'album_screen.dart';
import 'artist_screen.dart';
import 'home_screen.dart';
import 'library_screen.dart';
import 'now_playing_screen.dart';
import 'search_screen.dart';
import 'settings_screen.dart';
import 'equalizer_screen.dart';
import 'synced_lyrics_screen.dart';
import 'up_next_queue_sheet.dart';

enum AppTab { home, search, library }

typedef TabContentBuilder = Widget Function(
  BuildContext context,
  EdgeInsets contentPadding,
);

class AppShell extends StatefulWidget {
  const AppShell({
    super.key,
    this.initialTab = AppTab.home,
    this.controller,
    this.playbackState,
    this.onPlayPause,
    this.onMiniPlayerTap,
    this.isPowerSaveMode = false,
    this.ambientColor,
    this.ambientPalette,
    this.homeBuilder,
    this.searchBuilder,
    this.libraryBuilder,
  });

  final AppTab initialTab;
  final FlumusicController? controller;
  final PlaybackState? playbackState;
  final VoidCallback? onPlayPause;
  final VoidCallback? onMiniPlayerTap;
  final bool isPowerSaveMode;
  final Color? ambientColor;
  final AlbumPalette? ambientPalette;
  final TabContentBuilder? homeBuilder;
  final TabContentBuilder? searchBuilder;
  final TabContentBuilder? libraryBuilder;

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> {
  final GlobalKey<NavigatorState> _contentNavigatorKey =
      GlobalKey<NavigatorState>();
  late final _ContentRouteObserver _contentRouteObserver;
  late AppTab _currentTab;
  int _nestedRouteDepth = 0;

  @override
  void initState() {
    super.initState();
    _currentTab = widget.initialTab;
    _contentRouteObserver = _ContentRouteObserver(
      onDepthChanged: _onNestedDepthChanged,
    );
    if (_currentTab == AppTab.search && widget.controller != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && widget.controller != null) {
          unawaited(widget.controller!.loadMusicGenres());
        }
      });
    }
  }

  void _onNestedDepthChanged(int depth) {
    if (_nestedRouteDepth == depth || !mounted) {
      return;
    }
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _nestedRouteDepth != depth) {
          setState(() {
            _nestedRouteDepth = depth;
          });
        }
      });
    } else {
      setState(() {
        _nestedRouteDepth = depth;
      });
    }
  }

  static const MethodChannel _mediaControlChannel =
      MethodChannel('com.flumusic.app/media_control');

  Future<void> _shareTrack(BuildContext context, Track track) async {
    final String externalId = track.id.externalId.trim();
    if (externalId.isEmpty) {
      return;
    }
    final String url =
        'https://music.youtube.com/watch?v=${Uri.encodeQueryComponent(externalId)}';
    final String subject = '${track.title} — ${track.artist}';
    bool shared = false;
    try {
      shared = await _mediaControlChannel.invokeMethod<bool>(
            'shareText',
            <String, String>{
              'text': url,
              'subject': subject,
            },
          ) ??
          false;
    } on MissingPluginException {
      shared = false;
    } on PlatformException {
      shared = false;
    }
    if (!shared && context.mounted) {
      await Clipboard.setData(ClipboardData(text: url));
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Enlace copiado al portapapeles')),
        );
      }
    }
  }

  void _handleOpenNowPlaying(
    BuildContext context,
    PlaybackState playbackState,
  ) {
    if (widget.onMiniPlayerTap != null) {
      widget.onMiniPlayerTap!();
      return;
    }
    final FlumusicController? controller = widget.controller;
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    Navigator.of(context, rootNavigator: true).push(
      PageRouteBuilder<void>(
        transitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceEnter,
        reverseTransitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceExit,
        pageBuilder: (sheetRouteContext, animation, secondaryAnimation) {
          if (controller == null) {
            return NowPlayingScreen(
              playbackState: playbackState,
              ambientColor: widget.ambientColor,
              ambientPalette: widget.ambientPalette,
              isPowerSaveMode: widget.isPowerSaveMode,
              onPlayPause: widget.onPlayPause,
            );
          }
          return ListenableBuilder(
            listenable: Listenable.merge(<Listenable>[
              controller,
              controller.playbackListenable,
              controller.lyricsListenable,
            ]),
            builder: (BuildContext sheetContext, _) {
              final PlaybackState liveState =
                  controller.playbackStateWithArtwork;
              final Track? currentTrack = liveState.currentTrack;
              final FlumusicViewState nowPlayingState =
                  liveState.status == PlaybackStatus.error
                      ? FlumusicViewState.error
                      : currentTrack == null
                          ? FlumusicViewState.empty
                          : FlumusicViewState.active;
              return FlumusicVisualStyleScope(
                style: controller.visualStyle,
                glassTintLevel: controller.glassTintLevel,
                scrollLongText: controller.scrollLongText,
                child: NowPlayingScreen(
                  state: nowPlayingState,
                  playbackState: liveState,
                  positionMsListenable: controller.positionMsListenable,
                  playbackDiscontinuity: controller.playbackDiscontinuity,
                  queue: controller.queue,
                  lyrics: controller.lyricsLines,
                  lyricsSource: controller.lyricsSource,
                  lyricsKind: controller.lyricsKind,
                  lyricsOffsetMs: controller.lyricsOffsetMs,
                  lyricsFontFamily: controller.lyricsFontFamily,
                  lyricsFontScale: controller.lyricsFontScale,
                  lyricsState: controller.lyricsState,
                  queueState: controller.queueState,
                  isFavorite: currentTrack != null &&
                      controller.isFavorite(currentTrack.id),
                  autoplayEnabled: controller.autoplayEnabled,
                  isLoadingAutoplay: controller.isPreloadingAutoplay,
                  mediaMode: controller.activeMediaMode,
                  isSwitchingMediaMode: controller.isSwitchingMediaMode,
                  videoThumbnailUrl: controller.videoPreviewThumbnailUrl,
                  mediaModeNotice: controller.mediaModeNotice,
                  onSwitchMediaMode: (PlaybackMediaMode mode) =>
                      unawaited(controller.switchMediaMode(mode)),
                  ambientColor: widget.ambientColor,
                  ambientPalette: controller.currentPalette,
                  isPowerSaveMode: controller.isPowerSaveMode,
                  backgroundStyle: controller.playerBackgroundStyle,
                  dynamicLyricsBackground: controller.dynamicLyricsBackground,
                  errorMessage: controller.nativeErrorMessage ??
                      formatPlaybackError(liveState.lastError),
                  onRetry: () => unawaited(controller.play()),
                  onPlayPause: () => unawaited(controller.togglePlayPause()),
                  onNextTrack: () => unawaited(controller.nextTrack()),
                  onPreviousTrack: () => unawaited(controller.previousTrack()),
                  onSeek: (BigInt positionMs) =>
                      unawaited(controller.seekTo(positionMs)),
                  onToggleShuffle: () => unawaited(controller.toggleShuffle()),
                  onCycleRepeat: () => unawaited(controller.cycleRepeatMode()),
                  onToggleAutoplay: (bool value) =>
                      unawaited(controller.setAutoplayEnabled(value)),
                  onToggleFavorite: currentTrack == null
                      ? null
                      : () => unawaited(controller.toggleFavorite(currentTrack)),
                  onOpenLyrics: () => _openWiredLyrics(sheetContext, controller),
                  onOpenLyricsAppearance: () => _openWiredLyricsAppearance(
                    sheetContext,
                    controller,
                    lyricsSourceLabel: formatLyricsSourceName(
                      controller.lyricsSource,
                      kind: controller.lyricsKind,
                    ),
                  ),
                  onOpenQueue: () => _openWiredQueue(sheetContext, controller),
                  downloadStatus: currentTrack != null
                      ? controller.downloadStatusFor(currentTrack.id)
                      : DownloadStatus.available,
                  onToggleDownload: currentTrack == null
                      ? null
                      : () => unawaited(
                            controller.toggleDownloadTrack(currentTrack),
                          ),
                  onPlayNext: currentTrack == null
                      ? null
                      : () => unawaited(controller.insertNext(currentTrack)),
                  onAddToQueue: currentTrack == null
                      ? null
                      : () => unawaited(controller.addToQueue(currentTrack)),
                  onAddToPlaylist: currentTrack == null
                      ? null
                      : () => _showPlaylistPicker(
                            sheetContext,
                            controller,
                            currentTrack,
                          ),
                  onGoToArtist: currentTrack == null
                      ? null
                      : () {
                          Navigator.of(sheetContext).pop();
                          _openWiredArtist(
                            context,
                            controller,
                            currentTrack.artist,
                          );
                        },
                  onGoToAlbum: (currentTrack == null ||
                          currentTrack.album == null ||
                          currentTrack.album!.trim().isEmpty)
                      ? null
                      : () {
                          Navigator.of(sheetContext).pop();
                          _openWiredAlbumForTrack(
                            context,
                            controller,
                            currentTrack,
                          );
                        },
                  onShare: currentTrack == null
                      ? null
                      : () => unawaited(
                            _shareTrack(sheetContext, currentTrack),
                          ),
                  sleepTimerLabelListenable:
                      controller.sleepTimerLabelListenable,
                  onSetSleepTimerMinutes: controller.setSleepTimerMinutes,
                  onSetSleepTimerEndOfTrack: controller.setSleepTimerEndOfTrack,
                  onCancelSleepTimer: controller.cancelSleepTimer,
                  onOpenEqualizer: () => _openEqualizer(context, controller),
                ),
              );
            },
          );
        },
        transitionsBuilder: (context, animation, secondaryAnimation, child) {
          if (disableAnimations) {
            return child;
          }
          final curved = CurvedAnimation(
            parent: animation,
            curve: FlumusicMotion.surfaceEnterCurve,
            reverseCurve: FlumusicMotion.surfaceExitCurve,
          );
          return FadeTransition(
            opacity: curved,
            child: SlideTransition(
              position: Tween<Offset>(
                begin: const Offset(0.0, 0.08),
                end: Offset.zero,
              ).animate(curved),
              child: child,
            ),
          );
        },
      ),
    );
  }

  void _openWiredArtist(
    BuildContext context,
    FlumusicController controller,
    String artistName, {
    String? browseId,
  }) {
    final NavigatorState? navigator = _contentNavigatorKey.currentState;
    if (navigator == null) {
      return;
    }
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    navigator.push(
      PageRouteBuilder<void>(
        transitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceEnter,
        reverseTransitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceExit,
        pageBuilder: (routeContext, animation, secondaryAnimation) =>
            ListenableBuilder(
          listenable: controller,
          builder: (BuildContext artistContext, _) {
            final double bottomPadding =
                _AppShellContentScope.of(artistContext).reservedBottomPadding;
            return ArtistScreen(
              artistName: artistName,
              browseId: browseId,
              bottomPadding: bottomPadding,
              fetchArtistDetail: ({
                required String artistName,
                String? browseId,
              }) =>
                  controller.fetchArtistDetail(
                artistName,
                browseId: browseId,
              ),
              onPlayAll: (List<Track> tracks) =>
                  unawaited(controller.playTracks(tracks, startIndex: 0)),
              onTrackTap: (List<Track> tracks, int index) =>
                  unawaited(controller.playTracks(tracks, startIndex: index)),
              onAlbumTap: (ArtistAlbum album) => _openWiredAlbum(
                artistContext,
                controller,
                browseId: album.id,
                title: album.title,
                artist: artistName,
                artworkUrl: album.artworkUrl,
              ),
              onVideoTap: (Track video) =>
                  unawaited(controller.playVideoTrack(video)),
              isPowerSaveMode: controller.isPowerSaveMode,
              ambientPalette: controller.currentPalette,
            );
          },
        ),
      ),
    );
  }

  void _openWiredAlbum(
    BuildContext context,
    FlumusicController controller, {
    required String browseId,
    String? title,
    String? artist,
    String? artworkUrl,
    AlbumDetailFetcher? customFetcher,
  }) {
    final NavigatorState? navigator = _contentNavigatorKey.currentState;
    if (navigator == null) {
      return;
    }
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    navigator.push(
      PageRouteBuilder<void>(
        transitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceEnter,
        reverseTransitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceExit,
        pageBuilder: (routeContext, animation, secondaryAnimation) =>
            ListenableBuilder(
          listenable: controller,
          builder: (BuildContext albumContext, _) {
            final double bottomPadding =
                _AppShellContentScope.of(albumContext).reservedBottomPadding;
            return AlbumScreen(
              browseId: browseId,
              initialTitle: title,
              initialArtist: artist,
              initialArtworkUrl: artworkUrl,
              bottomPadding: bottomPadding,
              fetchAlbumDetail: customFetcher ?? controller.fetchAlbumDetail,
              onPlayAll: (List<Track> tracks) =>
                  unawaited(controller.playTracks(tracks, startIndex: 0)),
              onShufflePlay: (List<Track> tracks) =>
                  unawaited(controller.playTracksShuffled(tracks)),
              onDownloadAll: (List<Track> tracks) =>
                  unawaited(controller.downloadTracksBatch(tracks)),
              trackDownloadStatus: controller.downloadStatusFor,
              onToggleTrackDownload: (Track track) =>
                  unawaited(controller.toggleDownloadTrack(track)),
              onTrackTap: (List<Track> tracks, int index) =>
                  unawaited(controller.playTracks(tracks, startIndex: index)),
              onArtistTap: (String artistName, String? artistBrowseId) =>
                  _openWiredArtist(
                albumContext,
                controller,
                artistName,
                browseId: artistBrowseId,
              ),
              isPowerSaveMode: controller.isPowerSaveMode,
              ambientPalette: controller.currentPalette,
            );
          },
        ),
      ),
    );
  }

  void _openWiredAlbumForTrack(
    BuildContext context,
    FlumusicController controller,
    Track track, {
    String? albumId,
  }) {
    final String? explicitId = albumId?.trim();
    if (explicitId != null && explicitId.isNotEmpty) {
      _openWiredAlbum(
        context,
        controller,
        browseId: explicitId,
        title: track.album,
        artist: track.artist,
        artworkUrl: controller.resolvedArtworkUrlFor(track),
      );
      return;
    }
    final String albumTitle = track.album?.trim() ?? '';
    if (albumTitle.isEmpty) {
      return;
    }
    _openWiredAlbum(
      context,
      controller,
      browseId: 'resolve:${track.id.externalId}:$albumTitle',
      title: albumTitle,
      artist: track.artist,
      artworkUrl: controller.resolvedArtworkUrlFor(track),
      customFetcher: (String _) async {
        final AlbumSearchItem? resolved =
            await controller.resolveAlbumForTrack(track);
        if (resolved == null || resolved.browseId.trim().isEmpty) {
          throw StateError('Album not found');
        }
        return controller.fetchAlbumDetail(resolved.browseId);
      },
    );
  }

  void _openWiredLocalPlaylist(
    BuildContext context,
    FlumusicController controller,
    Playlist playlist,
  ) {
    final NavigatorState? navigator = _contentNavigatorKey.currentState;
    if (navigator == null) {
      return;
    }
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    navigator.push(
      PageRouteBuilder<void>(
        transitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceEnter,
        reverseTransitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceExit,
        pageBuilder: (routeContext, animation, secondaryAnimation) =>
            ListenableBuilder(
          listenable: controller,
          builder: (BuildContext detailContext, _) {
            final Playlist livePlaylist = controller.playlists.firstWhere(
              (Playlist p) => p.id == playlist.id,
              orElse: () => playlist,
            );
            final List<Track> tracks =
                controller.tracksForPlaylist(livePlaylist);
            final double bottomPadding =
                _AppShellContentScope.of(detailContext).reservedBottomPadding;
            return LocalPlaylistDetailScreen(
              playlist: livePlaylist,
              tracks: tracks,
              artworkUrls: controller.playlistArtworkUrls[livePlaylist.id] ??
                  const <String>[],
              bottomPadding: bottomPadding,
              isPowerSaveMode: controller.isPowerSaveMode,
              ambientPalette: controller.currentPalette,
              trackDownloadStatus: controller.downloadStatusFor,
              onPlayAll: (List<Track> items) =>
                  unawaited(controller.playTracks(items, startIndex: 0)),
              onShufflePlay: (List<Track> items) =>
                  unawaited(controller.playTracksShuffled(items)),
              onDownloadAll: (List<Track> items) =>
                  unawaited(controller.downloadTracksBatch(items)),
              onTrackTap: (List<Track> items, int index) =>
                  unawaited(controller.playTracks(items, startIndex: index)),
              onToggleTrackDownload: (Track track) =>
                  unawaited(controller.toggleDownloadTrack(track)),
              onTrackMenuTap: (Track track) =>
                  _showWiredTrackActions(detailContext, controller, track),
            );
          },
        ),
      ),
    );
  }

  void _openWiredLyrics(BuildContext context, FlumusicController controller) {
    unawaited(controller.loadLyricsForCurrentTrack());
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    Navigator.of(context, rootNavigator: true).push(
      PageRouteBuilder<void>(
        transitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceEnter,
        reverseTransitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceExit,
        pageBuilder: (context, animation, secondaryAnimation) =>
            ListenableBuilder(
          listenable: Listenable.merge(<Listenable>[
            controller,
            controller.playbackListenable,
            controller.lyricsListenable,
          ]),
          builder: (BuildContext lyricsContext, _) {
            final PlaybackState liveState = controller.playbackStateWithArtwork;
            return FlumusicVisualStyleScope(
              style: controller.visualStyle,
              glassTintLevel: controller.glassTintLevel,
              scrollLongText: controller.scrollLongText,
              child: SyncedLyricsScreen(
                state: controller.lyricsState,
                track: liveState.currentTrack,
                lines: controller.lyricsLines,
                source: controller.lyricsSource,
                lyricsKind: controller.lyricsKind,
                romanizedLines: controller.romanizedLyricsLines,
                translatedLines: controller.translatedLyricsLines,
                isRomanizing: controller.isRomanizingLyrics,
                isTranslating: controller.isTranslatingLyrics,
                transformNotice: controller.lyricsTransformNotice,
                translationLangCode:
                    controller.visualPreferencesService.lyricsTranslationLang,
                romanizationDisplayMode: controller
                    .visualPreferencesService.lyricsRomanizationDisplayMode,
                onToggleRomanize: () =>
                    unawaited(controller.toggleRomanizeLyrics()),
                onToggleTranslate: () =>
                    unawaited(controller.toggleTranslateLyrics()),
                onSelectTranslationLang: (String code) => unawaited(
                  controller.setLyricsTranslationLangAndRefresh(code),
                ),
                onRomanizationDisplayModeChanged:
                    (LyricsRomanizationDisplayMode mode) => unawaited(
                  controller.visualPreferencesService
                      .setLyricsRomanizationDisplayMode(mode),
                ),
                positionMs: liveState.positionMs,
                positionMsListenable: controller.positionMsListenable,
                playbackStatus: liveState.status,
                bufferedMs: liveState.bufferedMs,
                playbackDiscontinuity: controller.playbackDiscontinuity,
                outputLatencyMs: liveState.outputLatencyMs,
                lyricsOffsetMs: controller.lyricsOffsetMs,
                lyricsFontFamily: controller.lyricsFontFamily,
                lyricsFontScale: controller.lyricsFontScale,
                ambientColor: widget.ambientColor,
                ambientPalette: controller.currentPalette,
                isPowerSaveMode: controller.isPowerSaveMode,
                backgroundStyle: controller.playerBackgroundStyle,
                dynamicBackgroundEnabled: controller.dynamicLyricsBackground,
                errorMessage:
                    controller.lyricsErrorMessage ?? defaultLyricsErrorMessage,
                onRetry: () => unawaited(
                  controller.loadLyricsForCurrentTrack(forceRefresh: true),
                ),
                onPlayPause: () => unawaited(controller.togglePlayPause()),
                onLineTap: (LyricsLine line) =>
                    unawaited(controller.seekTo(line.startMs)),
                onOpenAppearance: () => _openWiredLyricsAppearance(
                  lyricsContext,
                  controller,
                  lyricsSourceLabel: formatLyricsSourceName(
                    controller.lyricsSource,
                    kind: controller.lyricsKind,
                  ),
                ),
              ),
            );
          },
        ),
      ),
    );
  }

  void _openWiredLyricsAppearance(
    BuildContext context,
    FlumusicController controller, {
    String? lyricsSourceLabel,
  }) {
    unawaited(
      showLyricsAppearanceSheet(
        context,
        fontService: controller.lyricsFontService,
        lyricsOffsetMs: controller.lyricsOffsetMs,
        externalListenable: Listenable.merge(<Listenable>[
          controller,
          controller.lyricsListenable,
        ]),
        offsetReader: () => controller.lyricsOffsetMs,
        onOffsetChanged: (int offsetMs) =>
            unawaited(controller.setLyricsOffsetMs(offsetMs)),
        onResetOffset: () => unawaited(controller.resetLyricsOffsetMs()),
        onImportFont: () => controller.importLyricsFontFromDevice(),
        isPowerSaveMode: controller.isPowerSaveMode,
        lyricsSourceLabel: lyricsSourceLabel,
        autoRomanize: controller.visualPreferencesService.autoRomanizeLyrics,
        autoTranslate: controller.visualPreferencesService.autoTranslateLyrics,
        translationLangCode:
            controller.visualPreferencesService.lyricsTranslationLang,
        onAutoRomanizeChanged: (bool enabled) => unawaited(
          controller.visualPreferencesService.setAutoRomanizeLyrics(enabled),
        ),
        onAutoTranslateChanged: (bool enabled) => unawaited(
          controller.visualPreferencesService.setAutoTranslateLyrics(enabled),
        ),
        onTranslationLangChanged: (String code) => unawaited(
          controller.setLyricsTranslationLangAndRefresh(code),
        ),
      ),
    );
  }

  void _openWiredQueue(BuildContext context, FlumusicController controller) {
    showModalBottomSheet<void>(
      context: context,
      useRootNavigator: true,
      backgroundColor: Colors.transparent,
      isScrollControlled: true,
      builder: (BuildContext sheetContext) {
        return ListenableBuilder(
          listenable: Listenable.merge(<Listenable>[
            controller,
            controller.playbackListenable,
          ]),
          builder: (BuildContext queueContext, _) {
            return FractionallySizedBox(
              heightFactor: 0.85,
              child: UpNextQueueSheet(
                state: controller.queueState,
                queue: controller.queue,
                isPlaying:
                    controller.playbackState.status == PlaybackStatus.playing,
                isPowerSaveMode: controller.isPowerSaveMode,
                autoplayEnabled: controller.autoplayEnabled,
                isLoadingAutoplay: controller.isPreloadingAutoplay,
                onToggleShuffle: () => unawaited(controller.toggleShuffle()),
                onCycleRepeat: () => unawaited(controller.cycleRepeatMode()),
                onToggleAutoplay: (bool value) =>
                    unawaited(controller.setAutoplayEnabled(value)),
                onReorder: (int oldIndex, int newIndex) => unawaited(
                  controller.reorderUpcomingQueue(oldIndex, newIndex),
                ),
                onSelectTrack: (int index) =>
                    unawaited(controller.selectQueueTrack(index)),
                onRemoveTrack: (int index) =>
                    unawaited(controller.removeFromQueue(index)),
              ),
            );
          },
        );
      },
    );
  }

  void _openWiredSettings(
    BuildContext context,
    FlumusicController controller,
  ) {
    unawaited(controller.refreshStorageStats());
    unawaited(controller.refreshPowerSaveMode());
    Navigator.of(context, rootNavigator: true).push(
      MaterialPageRoute<void>(
        builder: (_) => ListenableBuilder(
          listenable: controller,
          builder: (BuildContext settingsContext, _) {
            final String offsetLabel =
                formatLyricsOffsetMs(controller.lyricsOffsetMs);
            final String fontLabel =
                controller.lyricsFontService.activeFontDisplayName;
            final String lyricsSummary = fontLabel == 'Predeterminada'
                ? offsetLabel
                : '$offsetLabel · $fontLabel';
            return SettingsScreen(
              isPowerSaveMode: controller.isPowerSaveMode,
              isBatteryOptimizationExempt:
                  controller.isBatteryOptimizationExempt,
              initialQuality: controller.selectedQuality,
              initialAppPreferences: controller.appPreferences,
              storageStats: controller.storageStats,
              audioCacheUsedBytes: controller.audioCacheUsedBytes,
              downloadedTrackCount: controller.downloadedTrackCount,
              initialAppIcon: controller.selectedAppIcon,
              initialVisualStyle: controller.visualStyle,
              initialThemeMode: controller.visualPreferencesService.themeMode,
              initialDynamicAccentFromArtwork: controller
                  .visualPreferencesService.dynamicAccentFromArtwork,
              initialAccentColorArgb:
                  controller.visualPreferencesService.accentColorArgb,
              initialPlayerBackgroundStyle: controller.playerBackgroundStyle,
              initialDynamicLyricsBackground:
                  controller.dynamicLyricsBackground,
              initialGlassTintLevel: controller.glassTintLevel,
              initialScrollLongText: controller.scrollLongText,
              initialCountryCode: controller.recommendationCountryCode,
              youtubeAuthStatus: controller.youtubeAuthStatus,
              isUpdatingYouTubeAuth: controller.isUpdatingYouTubeAuth,
              ambientColor: widget.ambientColor,
              allowClearWhenZero: true,
              lyricsAppearanceSubtitle: lyricsSummary,
              onQualityChanged: controller.setStreamingQuality,
              onAppPreferencesChanged: (AppPreferences next) async {
                await controller.updateAppPreferences(next);
              },
              onAppIconChanged: (AppIconOption icon) =>
                  unawaited(controller.setAppIcon(icon)),
              onVisualStyleChanged: (FlumusicVisualStyle style) =>
                  unawaited(controller.setVisualStyle(style)),
              onThemeModeChanged: (AppThemeMode mode) => unawaited(
                controller.visualPreferencesService.setThemeMode(mode),
              ),
              onDynamicAccentChanged: (bool enabled) => unawaited(
                controller.visualPreferencesService
                    .setDynamicAccentFromArtwork(enabled),
              ),
              onAccentColorChanged: (int argb) => unawaited(
                controller.visualPreferencesService.setAccentColorArgb(argb),
              ),
              onPlayerBackgroundStyleChanged: (PlayerBackgroundStyle style) =>
                  unawaited(controller.setPlayerBackgroundStyle(style)),
              onGlassTintLevelChanged: (double level) =>
                  unawaited(controller.setGlassTintLevel(level)),
              onScrollLongTextChanged: (bool enabled) =>
                  unawaited(controller.setScrollLongText(enabled)),
              onCountryCodeChanged: (String code) =>
                  unawaited(controller.setRecommendationCountryCode(code)),
              onDynamicLyricsBackgroundChanged: (bool enabled) =>
                  unawaited(controller.setDynamicLyricsBackground(enabled)),
              onSaveYouTubeAuthCookies: controller.saveYouTubeAuthCookies,
              onClearYouTubeAuthCookies: controller.clearYouTubeAuthCookies,
              onOpenLyricsAppearance: () =>
                  _openWiredLyricsAppearance(settingsContext, controller),
              onOpenEqualizer: () =>
                  _openEqualizer(settingsContext, controller),
              sleepTimerLabel: controller.sleepTimerLabel,
              onOpenSleepTimer: () => showSleepTimerBottomSheet(
                settingsContext,
                sleepTimerLabel: controller.sleepTimerLabel,
                isPowerSaveMode: controller.isPowerSaveMode,
                onSetSleepTimerMinutes: controller.setSleepTimerMinutes,
                onSetSleepTimerEndOfTrack: controller.setSleepTimerEndOfTrack,
                onCancelSleepTimer: controller.cancelSleepTimer,
              ),
              onClearCacheScope: controller.clearCacheScope,
              onExportDiagnostics: controller.exportRedactedDiagnostics,
              onClearCache: () async {
                final int cleared =
                    await controller.clearCacheScope(CacheClearScope.all);
                if (!settingsContext.mounted) return;
                ScaffoldMessenger.of(settingsContext).showSnackBar(
                  SnackBar(
                    content: Text('Caché limpiado ($cleared elementos)'),
                  ),
                );
              },
              onReviewBatteryOptimization: () async {
                await controller.openBatteryOptimizationSettings();
                if (!settingsContext.mounted) return;
                final String statusText = controller.isBatteryOptimizationExempt
                    ? 'Optimización de batería exenta'
                    : 'Revisa los ajustes de batería de Android para reproducción sin cortes';
                ScaffoldMessenger.of(settingsContext).showSnackBar(
                  SnackBar(content: Text(statusText)),
                );
              },
              onOpenLicense: () => _showLicenseDialog(settingsContext),
            );
          },
        ),
      ),
    );
  }

  Future<void> _showLicenseDialog(BuildContext context) {
    return showDialog<void>(
      context: context,
      useRootNavigator: true,
      builder: (BuildContext dialogContext) {
        return AlertDialog(
          backgroundColor: FlumusicColors.surfaceContainer,
          title: const Text('GPL-3.0 Open Source License'),
          content: const SingleChildScrollView(
            child: Text(
              'Flumusic is free software released under the GNU General Public '
              'License v3.0 (GPL-3.0).\n\n'
              'You may redistribute and/or modify this software under the terms '
              'of the GNU General Public License as published by the Free '
              'Software Foundation, version 3 of the License.\n\n'
              'This program is distributed in the hope that it will be useful, '
              'but WITHOUT ANY WARRANTY; without even the implied warranty of '
              'MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.',
              style: FlumusicTypography.bodySm,
            ),
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(),
              child: const Text('Close'),
            ),
          ],
        );
      },
    );
  }

  void _showWiredTrackActions(
    BuildContext context,
    FlumusicController controller,
    Track track, {
    String? albumId,
  }) {
    final bool hasAlbum = (albumId != null && albumId.trim().isNotEmpty) ||
        (track.album != null && track.album!.trim().isNotEmpty);
    showTrackActionsSheet(
      context,
      track: track,
      isPowerSaveMode: controller.isPowerSaveMode,
      downloadStatus: controller.downloadStatusFor(track.id),
      albumId: albumId,
      onToggleDownload: () => unawaited(controller.toggleDownloadTrack(track)),
      onPlayNext: () => unawaited(controller.insertNext(track)),
      onAddToQueue: () => unawaited(controller.addToQueue(track)),
      onAddToPlaylist: () => _showPlaylistPicker(context, controller, track),
      onGoToArtist: () =>
          _openWiredArtist(context, controller, track.artist),
      onGoToAlbum: hasAlbum
          ? () => _openWiredAlbumForTrack(
                context,
                controller,
                track,
                albumId: albumId,
              )
          : null,
      sleepTimerLabel: controller.sleepTimerLabel,
      onSetSleepTimerMinutes: controller.setSleepTimerMinutes,
      onSetSleepTimerEndOfTrack: controller.setSleepTimerEndOfTrack,
      onCancelSleepTimer: controller.cancelSleepTimer,
      onOpenEqualizer: () => _openEqualizer(context, controller),
      onShare: () => unawaited(_shareTrack(context, track)),
    );
  }

  void _openEqualizer(BuildContext context, FlumusicController controller) {
    Navigator.of(context, rootNavigator: true).push<void>(
      MaterialPageRoute<void>(
        builder: (BuildContext _) => EqualizerScreen(
          eqListenable: controller.eqListenable,
          onLoadEqState: controller.loadEqState,
          onSetEqEnabled: controller.setEqEnabled,
          onSetEqProfile: controller.setEqProfile,
          onSaveEqProfile: controller.saveEqProfile,
          onDeleteEqProfile: controller.deleteEqProfile,
          onImportAutoEqProfile: controller.importAutoEqProfile,
          onEvaluateEqCurve: controller.evaluateEqCurve,
        ),
      ),
    );
  }

  Future<String?> _showPlaylistNameDialog(
    BuildContext context, {
    required String title,
    required String confirmLabel,
    String initialValue = '',
  }) async {
    final TextEditingController textController =
        TextEditingController(text: initialValue);
    try {
      return await showDialog<String>(
        context: context,
        useRootNavigator: true,
        builder: (BuildContext dialogContext) {
          return AlertDialog(
            backgroundColor: FlumusicColors.surfaceContainer,
            title: Text(title),
            content: TextField(
              controller: textController,
              autofocus: true,
              decoration: const InputDecoration(
                hintText: 'Playlist name',
              ),
              onSubmitted: (String value) {
                final String trimmed = value.trim();
                if (trimmed.isNotEmpty) {
                  Navigator.of(dialogContext).pop(trimmed);
                }
              },
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(dialogContext).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () {
                  final String trimmed = textController.text.trim();
                  if (trimmed.isNotEmpty) {
                    Navigator.of(dialogContext).pop(trimmed);
                  }
                },
                child: Text(confirmLabel),
              ),
            ],
          );
        },
      );
    } finally {
      textController.dispose();
    }
  }

  Future<void> _showCreatePlaylistDialog(
    BuildContext context,
    FlumusicController controller,
  ) async {
    final String? name = await _showPlaylistNameDialog(
      context,
      title: 'New Playlist',
      confirmLabel: 'Create',
    );
    if (name != null) {
      await controller.createPlaylist(name);
    }
  }

  Future<void> _showImportPlaylistDialog(
    BuildContext context,
    FlumusicController controller,
  ) async {
    await showImportPlaylistUrlDialog(
      context,
      onImport: controller.importPlaylistFromUrl,
    );
  }

  Future<void> _showRenamePlaylistDialog(
    BuildContext context,
    FlumusicController controller,
    Playlist playlist,
  ) async {
    final String? name = await _showPlaylistNameDialog(
      context,
      title: 'Rename Playlist',
      confirmLabel: 'Save',
      initialValue: playlist.name,
    );
    if (name != null) {
      await controller.renamePlaylist(playlist.id, name);
    }
  }

  Future<void> _showDeletePlaylistDialog(
    BuildContext context,
    FlumusicController controller,
    Playlist playlist,
  ) async {
    final bool? confirmed = await showDialog<bool>(
      context: context,
      useRootNavigator: true,
      builder: (BuildContext dialogContext) {
        return AlertDialog(
          backgroundColor: FlumusicColors.surfaceContainer,
          title: const Text('Delete Playlist'),
          content: Text('Delete "${playlist.name}" from your local library?'),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(dialogContext).pop(true),
              child: const Text('Delete'),
            ),
          ],
        );
      },
    );
    if (confirmed == true) {
      await controller.deletePlaylist(playlist.id);
    }
  }

  Future<void> _showPlaylistPicker(
    BuildContext context,
    FlumusicController controller,
    Track track,
  ) {
    return showModalBottomSheet<void>(
      context: context,
      useRootNavigator: true,
      backgroundColor: Colors.transparent,
      builder: (BuildContext sheetContext) {
        return ListenableBuilder(
          listenable: controller,
          builder: (BuildContext innerContext, _) {
            final List<Playlist> playlists = controller.playlists;
            return SafeArea(
              top: false,
              child: Padding(
                padding: const EdgeInsets.all(FlumusicSpacing.sm),
                child: GlassSurface(
                  borderRadius: FlumusicRadius.xl,
                  useBlur: false,
                  isPowerSaveMode: controller.isPowerSaveMode,
                  padding: const EdgeInsets.symmetric(
                    vertical: FlumusicSpacing.md,
                  ),
                  child: Material(
                    type: MaterialType.transparency,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        const Padding(
                          padding: EdgeInsets.symmetric(
                            horizontal: FlumusicSpacing.md,
                          ),
                          child: Text(
                            'Add to Playlist',
                            style: FlumusicTypography.titleMd,
                          ),
                        ),
                        const SizedBox(height: FlumusicSpacing.sm),
                        ListTile(
                          leading: const Icon(
                            CupertinoIcons.add,
                            color: FlumusicColors.accent,
                          ),
                          title: const Text('+ New Playlist'),
                          onTap: () async {
                            Navigator.of(sheetContext).pop();
                            final String? name = await _showPlaylistNameDialog(
                              context,
                              title: 'New Playlist',
                              confirmLabel: 'Create',
                            );
                            if (name == null) return;
                            await controller.createPlaylist(name);
                            final Playlist? created =
                                controller.playlists.cast<Playlist?>().firstWhere(
                                      (Playlist? p) => p?.name == name,
                                      orElse: () => null,
                                    );
                            if (created != null) {
                              await controller.addTrackToPlaylist(
                                created.id,
                                track,
                              );
                            }
                          },
                        ),
                        for (final Playlist playlist in playlists)
                          ListTile(
                            leading: const Icon(
                              CupertinoIcons.music_note_list,
                              color: FlumusicColors.onSurfaceVariant,
                            ),
                            title: Text(playlist.name),
                            subtitle: Text('${playlist.trackIds.length} tracks'),
                            onTap: () {
                              Navigator.of(sheetContext).pop();
                              unawaited(
                                controller.addTrackToPlaylist(
                                  playlist.id,
                                  track,
                                ),
                              );
                            },
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }

  Widget _buildShell(
    BuildContext context, {
    required FlumusicController? controller,
  }) {
    final mediaPadding = MediaQuery.paddingOf(context);
    final topSafeInset = mediaPadding.top;
    final bottomSafeInset = mediaPadding.bottom;

    final PlaybackState? playbackState = controller != null
        ? controller.playbackStateWithArtwork
        : widget.playbackState;
    final bool isPowerSaveMode =
        controller != null ? controller.isPowerSaveMode : widget.isPowerSaveMode;
    final bool hasMiniPlayer = playbackState?.currentTrack != null;
    final AlbumPalette? activePalette =
        controller?.currentPalette ?? widget.ambientPalette;

    const double floatingDockHeight = 60.0;
    const double floatingDockBottomMargin = 12.0;
    const double miniPlayerDockGap = 10.0;

    final reservedBottomPadding = (hasMiniPlayer
            ? FlumusicLayout.bottomOverlayInsetWithMiniPlayer
            : FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer) +
        floatingDockBottomMargin +
        bottomSafeInset;

    final contentPadding = EdgeInsets.fromLTRB(
      FlumusicSpacing.pageMargin,
      topSafeInset + FlumusicSpacing.md,
      FlumusicSpacing.pageMargin,
      reservedBottomPadding,
    );

    final Widget homeTab = widget.homeBuilder?.call(context, contentPadding) ??
        (controller != null
            ? HomeScreen(
                state: controller.homeState,
                contentPadding: contentPadding,
                isPowerSaveMode: isPowerSaveMode,
                quickResumeTrack: controller.quickResumeTrack,
                recentlyPlayed: controller.recentHistory,
                downloadedTracks: controller.downloadedTracks,
                isTrackDownloaded: controller.isTrackDownloaded,
                playlists: controller.playlists,
                playlistArtworkUrls: controller.playlistArtworkUrls,
                homeFeed: controller.homeFeed,
                musicGenres: controller.musicGenres,
                errorMessage: controller.homeErrorMessage ??
                    'Check your connection or local storage and try again.',
                onRetry: () => unawaited(controller.refreshLibrary()),
                onTrackTap: (Track track) =>
                    unawaited(controller.playTrack(track)),
                onTrackMenuTap: (Track track) =>
                    _showWiredTrackActions(context, controller, track),
                onPlayTracks: (List<Track> tracks, int startIndex) =>
                    unawaited(controller.playTracks(tracks, startIndex: startIndex)),
                onPlayAllRecentlyPlayed: (List<Track> tracks) =>
                    unawaited(controller.playTracks(tracks, startIndex: 0)),
                onCollectionTap: (HomePlaylistItem item) => _openWiredAlbum(
                  context,
                  controller,
                  browseId: item.browseId,
                  title: item.title,
                  artist: item.subtitle,
                  artworkUrl: item.artworkUrl,
                ),
                onPlaylistTap: (Playlist playlist) {
                  setState(() {
                    _currentTab = AppTab.library;
                  });
                  _openWiredLocalPlaylist(context, controller, playlist);
                },
                onOpenSearch: () {
                  unawaited(controller.loadMusicGenres());
                  setState(() {
                    _currentTab = AppTab.search;
                  });
                },
                onMoodTap: (String moodLabel) {
                  setState(() {
                    _currentTab = AppTab.search;
                  });
                  unawaited(controller.browseGenre(moodLabel));
                },
                onGenreTap: (String label, {String? params}) {
                  setState(() {
                    _currentTab = AppTab.search;
                  });
                  unawaited(controller.browseGenre(label, params: params));
                },
                onOpenSettings: () => _openWiredSettings(context, controller),
              )
            : HomeScreen(
                contentPadding: contentPadding,
                isPowerSaveMode: isPowerSaveMode,
                onOpenSearch: () {
                  setState(() {
                    _currentTab = AppTab.search;
                  });
                },
              ));

    final Widget searchTab =
        widget.searchBuilder?.call(context, contentPadding) ??
            (controller != null
                ? ListenableBuilder(
                    listenable: controller.searchListenable,
                    builder: (BuildContext searchContext, _) => SearchScreen(
                      key: const ValueKey<String>(
                        'app_shell_search_screen',
                      ),
                      state: controller.searchState,
                      contentPadding: contentPadding,
                      isPowerSaveMode: isPowerSaveMode,
                      initialQuery: controller.searchQuery,
                      initialFilter: controller.searchFilter,
                      searchResult: controller.searchResult,
                      musicSearchResult: controller.musicSearchResult,
                      recentQueries: controller.recentQueries,
                      errorMessage: controller.searchErrorMessage ??
                          'Could not complete your search. Check your connection and retry.',
                      onQueryChanged: controller.onSearchQueryChanged,
                      onClearQuery: controller.clearSearch,
                      onFilterChanged: controller.setSearchFilter,
                      onRetry: () => unawaited(controller.retrySearch()),
                      onRecentQueryTap: controller.onSearchQueryChanged,
                      onGenreTap: controller.searchGenre,
                      remoteGenres: controller.musicGenres,
                      activeGenreLabel: controller.activeGenreLabel,
                      genreBrowseResult: controller.activeGenreResult,
                      genreBrowseState: controller.genreBrowseState,
                      genreBrowseErrorMessage:
                          controller.genreBrowseErrorMessage,
                      onGenreBrowseTap: (String label, {String? params}) =>
                          unawaited(
                        controller.browseGenre(label, params: params),
                      ),
                      onCloseGenreBrowse: controller.clearGenreBrowse,
                      onRetryGenreBrowse: () =>
                          unawaited(controller.retryGenreBrowse()),
                      onGenrePlaylistTap: (GenrePlaylistItem playlist) =>
                          _openWiredAlbum(
                        searchContext,
                        controller,
                        browseId: playlist.browseId,
                        title: playlist.title,
                        artist: playlist.subtitle,
                        artworkUrl: playlist.artworkUrl,
                      ),
                      onTrackTap: (Track track) =>
                          unawaited(controller.playTrack(track)),
                      onTrackMenuTap: (Track track) =>
                          _showWiredTrackActions(
                        searchContext,
                        controller,
                        track,
                      ),
                      onArtistTap: (String artist) =>
                          _openWiredArtist(searchContext, controller, artist),
                      onArtistItemTap: (ArtistSearchItem artist) =>
                          _openWiredArtist(
                        searchContext,
                        controller,
                        artist.name,
                        browseId: artist.browseId,
                      ),
                      onAlbumTap: (AlbumSearchItem album) => _openWiredAlbum(
                        searchContext,
                        controller,
                        browseId: album.browseId,
                        title: album.title,
                        artist: album.artist,
                        artworkUrl: album.artworkUrl,
                      ),
                      onVideoTap: (Track video) =>
                          unawaited(controller.playVideoTrack(video)),
                    ),
                  )
                : SearchScreen(
                    contentPadding: contentPadding,
                    isPowerSaveMode: isPowerSaveMode,
                  ));

    final Widget libraryTab =
        widget.libraryBuilder?.call(context, contentPadding) ??
            (controller != null
                ? LibraryScreen(
                    state: controller.libraryState,
                    contentPadding: contentPadding,
                    isPowerSaveMode: isPowerSaveMode,
                    favorites: controller.favorites,
                    playlists: controller.playlists,
                    history: controller.recentHistory,
                    playlistArtworkUrls: controller.playlistArtworkUrls,
                    playlistDurationsMs: controller.playlistDurationsMs,
                    playlistTracksById: controller.playlistTracksById,
                    trackDownloadStatus: controller.downloadStatusFor,
                    errorMessage: controller.libraryErrorMessage ??
                        'Failed to read your local library. Please retry.',
                    onRetry: () => unawaited(controller.refreshLibrary()),
                    onTrackTap: (Track track) =>
                        unawaited(controller.playTrack(track)),
                    onTrackMenuTap: (Track track) =>
                        _showWiredTrackActions(context, controller, track),
                    onToggleTrackDownload: (Track track) =>
                        unawaited(controller.toggleDownloadTrack(track)),
                    onDownloadTracks: (List<Track> tracks) =>
                        unawaited(controller.downloadTracksBatch(tracks)),
                    onPlaylistTap: (Playlist playlist) =>
                        _openWiredLocalPlaylist(context, controller, playlist),
                    onCreatePlaylist: () =>
                        unawaited(_showCreatePlaylistDialog(context, controller)),
                    onRenamePlaylist: (Playlist playlist) => unawaited(
                      _showRenamePlaylistDialog(context, controller, playlist),
                    ),
                    onDeletePlaylist: (Playlist playlist) => unawaited(
                      _showDeletePlaylistDialog(context, controller, playlist),
                    ),
                    onImportPlaylist: () =>
                        unawaited(_showImportPlaylistDialog(context, controller)),
                  )
                : LibraryScreen(
                    contentPadding: contentPadding,
                    isPowerSaveMode: isPowerSaveMode,
                  ));

    final Widget tabStack = IndexedStack(
      index: _currentTab.index,
      children: [
        homeTab,
        searchTab,
        libraryTab,
      ],
    );

    final double scrollEdgeFadeHeight = bottomSafeInset +
        floatingDockBottomMargin +
        floatingDockHeight +
        (hasMiniPlayer
            ? FlumusicLayout.miniPlayerHeight + miniPlayerDockGap + 28.0
            : 28.0);

    final ThemeData currentTheme = Theme.of(context);
    final AppThemeMode effectiveThemeMode =
        controller?.visualPreferencesService.themeMode ??
            (currentTheme.brightness == Brightness.light
                ? AppThemeMode.light
                : (currentTheme.scaffoldBackgroundColor ==
                        FlumusicAmoledColors.surface
                    ? AppThemeMode.amoled
                    : AppThemeMode.dark));
    final LiquidGlassThemePreset glassPreset = FlumusicGlassPresets.resolve(
      themeMode: effectiveThemeMode,
      brightness: currentTheme.brightness,
    );

    return FlumusicVisualStyleScope(
      style: controller?.visualStyle ?? FlumusicVisualStyleScope.of(context),
      glassTintLevel: controller?.glassTintLevel ?? kDefaultGlassTintLevel,
      scrollLongText: controller?.scrollLongText ?? true,
      themeMode: effectiveThemeMode,
      accentColor: controller == null
          ? const Color(kDefaultAccentColorArgb)
          : (controller.visualPreferencesService.dynamicAccentFromArtwork
              ? controller.currentPalette.primary
              : controller.visualPreferencesService.accentColor),
      child: PopScope(
        canPop: _nestedRouteDepth == 0 && _currentTab == AppTab.home,
        onPopInvokedWithResult: (bool didPop, Object? result) {
          if (didPop) return;
          if (_nestedRouteDepth > 0) {
            _contentNavigatorKey.currentState?.maybePop();
          } else if (_currentTab != AppTab.home) {
            setState(() {
              _currentTab = AppTab.home;
            });
          }
        },
        child: AnnotatedRegion<SystemUiOverlayStyle>(
          value: FlumusicTheme.overlayStyleFor(currentTheme.brightness),
          child: Scaffold(
            backgroundColor: currentTheme.scaffoldBackgroundColor,
            resizeToAvoidBottomInset: false,
          body: _buildScopedAmbientBody(
            controller: controller,
            activePalette: activePalette,
            isPowerSaveMode: isPowerSaveMode,
            child: Stack(
              fit: StackFit.expand,
              children: [
                _AppShellContentScope(
                  childWidget: tabStack,
                  reservedBottomPadding: reservedBottomPadding,
                  child: Navigator(
                    key: _contentNavigatorKey,
                    observers: <NavigatorObserver>[_contentRouteObserver],
                    onGenerateRoute: (_) => PageRouteBuilder<void>(
                      transitionDuration: Duration.zero,
                      reverseTransitionDuration: Duration.zero,
                      pageBuilder: (
                        BuildContext navContext,
                        Animation<double> animation,
                        Animation<double> secondaryAnimation,
                      ) =>
                          _AppShellContentScope.of(navContext).childWidget,
                    ),
                  ),
                ),
                Positioned(
                  left: 0,
                  right: 0,
                  bottom: 0,
                  height: scrollEdgeFadeHeight,
                  child: IgnorePointer(
                    child: DecoratedBox(
                      key: const ValueKey<String>('app_shell_scroll_edge_fade'),
                      decoration: BoxDecoration(
                        gradient: LinearGradient(
                          begin: Alignment.topCenter,
                          end: Alignment.bottomCenter,
                          colors: <Color>[
                            glassPreset.scrollEdgeFadeColor
                                .withValues(alpha: 0.0),
                            glassPreset.scrollEdgeFadeColor.withValues(
                              alpha: glassPreset.scrollEdgeFadeMaxAlpha * 0.45,
                            ),
                            glassPreset.scrollEdgeFadeColor.withValues(
                              alpha: glassPreset.scrollEdgeFadeMaxAlpha,
                            ),
                          ],
                          stops: const <double>[0.0, 0.48, 1.0],
                        ),
                      ),
                    ),
                  ),
                ),
                if (hasMiniPlayer && playbackState != null)
                  Positioned(
                    left: FlumusicSpacing.md,
                    right: FlumusicSpacing.md,
                    bottom: bottomSafeInset +
                        floatingDockBottomMargin +
                        floatingDockHeight +
                        miniPlayerDockGap,
                    child: controller != null
                        ? ListenableBuilder(
                            listenable: controller.playbackListenable,
                            builder: (BuildContext context, _) {
                              final PlaybackState liveState =
                                  controller.playbackStateWithArtwork;
                              if (liveState.currentTrack == null) {
                                return const SizedBox.shrink();
                              }
                              return MiniPlayer(
                                playbackState: liveState,
                                positionMsListenable:
                                    controller.positionMsListenable,
                                ambientPalette: controller.currentPalette,
                                onPlayPause: () =>
                                    unawaited(controller.togglePlayPause()),
                                onNextTrack: () =>
                                    unawaited(controller.nextTrack()),
                                onPreviousTrack: () =>
                                    unawaited(controller.previousTrack()),
                                onTap: () => _handleOpenNowPlaying(
                                  context,
                                  liveState,
                                ),
                                isPowerSaveMode: controller.isPowerSaveMode,
                              );
                            },
                          )
                        : MiniPlayer(
                            playbackState: playbackState,
                            positionMsListenable: null,
                            ambientPalette: activePalette,
                            onPlayPause: widget.onPlayPause ?? () {},
                            onTap: () =>
                                _handleOpenNowPlaying(context, playbackState),
                            isPowerSaveMode: isPowerSaveMode,
                          ),
                  ),
                Positioned(
                  left: 0,
                  right: 0,
                  bottom: 0,
                  child: _BottomNavBar(
                    currentTab: _currentTab,
                    bottomSafeInset: bottomSafeInset,
                    isPowerSaveMode: isPowerSaveMode,
                    onTabSelected: (tab) {
                      if (_nestedRouteDepth > 0) {
                        _contentNavigatorKey.currentState
                            ?.popUntil((Route<dynamic> route) => route.isFirst);
                      }
                      if (_currentTab != tab) {
                        if (tab == AppTab.search && controller != null) {
                          unawaited(controller.loadMusicGenres());
                        }
                        setState(() {
                          _currentTab = tab;
                        });
                      }
                    },
                  ),
                ),
                const LiquidGlassDebugOverlay(),
              ],
            ),
          ),
        ),
        ),
      ),
    );
  }

  Widget _buildScopedAmbientBody({
    required FlumusicController? controller,
    required AlbumPalette? activePalette,
    required bool isPowerSaveMode,
    required Widget child,
  }) {
    if (controller == null) {
      return AmbientBackground(
        accentColor: widget.ambientColor,
        palette: activePalette,
        isPowerSaveMode: isPowerSaveMode,
        child: child,
      );
    }
    return ListenableBuilder(
      listenable: controller.playbackListenable,
      child: child,
      builder: (BuildContext context, Widget? staticChild) {
        return AmbientBackground(
          accentColor: widget.ambientColor,
          palette: controller.currentPalette,
          isPowerSaveMode: controller.isPowerSaveMode,
          child: staticChild!,
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final FlumusicController? controller = widget.controller;
    if (controller == null) {
      return _buildShell(context, controller: null);
    }
    return ListenableBuilder(
      listenable: controller,
      builder: (BuildContext context, _) =>
          _buildShell(context, controller: controller),
    );
  }
}

class _ContentRouteObserver extends NavigatorObserver {
  _ContentRouteObserver({required this.onDepthChanged});

  final ValueChanged<int> onDepthChanged;
  int _depth = 0;

  void _sync(int next) {
    final int clamped = next < 0 ? 0 : next;
    if (clamped == _depth) {
      return;
    }
    _depth = clamped;
    onDepthChanged(_depth);
  }

  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) {
    if (previousRoute != null) {
      _sync(_depth + 1);
    }
  }

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) {
    if (previousRoute != null) {
      _sync(_depth - 1);
    }
  }

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) {
    if (!route.isFirst) {
      _sync(_depth - 1);
    }
  }
}

class _AppShellContentScope extends InheritedWidget {
  const _AppShellContentScope({
    required this.childWidget,
    required this.reservedBottomPadding,
    required super.child,
  });

  final Widget childWidget;
  final double reservedBottomPadding;

  static _AppShellContentScope of(BuildContext context) {
    return context
        .dependOnInheritedWidgetOfExactType<_AppShellContentScope>()!;
  }

  @override
  bool updateShouldNotify(covariant _AppShellContentScope oldWidget) {
    return childWidget != oldWidget.childWidget ||
        reservedBottomPadding != oldWidget.reservedBottomPadding;
  }
}

class _BottomNavBar extends StatelessWidget {
  const _BottomNavBar({
    required this.currentTab,
    required this.bottomSafeInset,
    required this.isPowerSaveMode,
    required this.onTabSelected,
  });

  final AppTab currentTab;
  final double bottomSafeInset;
  final bool isPowerSaveMode;
  final ValueChanged<AppTab> onTabSelected;

  static const double _pillHeight = 60.0;
  static const double _pillRadius = 32.0;
  static const double _searchButtonSize = 60.0;
  static const double _dockGap = 12.0;

  @override
  Widget build(BuildContext context) {
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final Duration indicatorDuration = (isPowerSaveMode || disableAnimations)
        ? Duration.zero
        : FlumusicMotion.stateChange;
    final bool isSearchActive = currentTab == AppTab.search;
    final bool isGlass =
        FlumusicVisualStyleScope.of(context).usesGlass && !isPowerSaveMode;
    final ThemeData theme = Theme.of(context);
    final LiquidGlassThemePreset glassPreset = FlumusicGlassPresets.resolve(
      themeMode: FlumusicVisualStyleScope.themeModeOf(context),
      brightness: theme.brightness,
    );
    final Color activeAccent = theme.colorScheme.tertiary;

    return Padding(
      key: const ValueKey<String>('app_shell_split_dock_row'),
      padding: EdgeInsets.fromLTRB(16.0, 0.0, 16.0, bottomSafeInset + 12.0),
      child: Row(
        children: <Widget>[
          Expanded(
            child: SizedBox(
              height: _pillHeight,
              child: GlassSurface(
                key: const ValueKey<String>('app_shell_floating_nav_pill'),
                borderRadius: _pillRadius,
                useBlur: false,
                variant: GlassSurfaceVariant.regular,
                useLiquidBackdrop: true,
                showOuterShadow: true,
                isPowerSaveMode: isPowerSaveMode,
                borderColor: FlumusicColors.glassBorder,
                padding: const EdgeInsets.all(4.0),
                child: Row(
                  children: <Widget>[
                    _NavItem(
                      icon: CupertinoIcons.house_fill,
                      label: 'Home',
                      selected: currentTab == AppTab.home,
                      isGlass: isGlass,
                      glassPreset: glassPreset,
                      indicatorDuration: indicatorDuration,
                      onTap: () => onTabSelected(AppTab.home),
                    ),
                    const SizedBox(width: 4.0),
                    _NavItem(
                      icon: CupertinoIcons.music_albums_fill,
                      label: 'Library',
                      selected: currentTab == AppTab.library,
                      isGlass: isGlass,
                      glassPreset: glassPreset,
                      indicatorDuration: indicatorDuration,
                      onTap: () => onTabSelected(AppTab.library),
                    ),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(width: _dockGap),
          SizedBox(
            width: _searchButtonSize,
            height: _searchButtonSize,
            child: GlassSurface(
              key: const ValueKey<String>('app_shell_floating_search_button'),
              borderRadius: _searchButtonSize / 2.0,
              useBlur: false,
              variant: GlassSurfaceVariant.regular,
              useLiquidBackdrop: true,
              showOuterShadow: true,
              isPowerSaveMode: isPowerSaveMode,
              tintColor: isSearchActive ? activeAccent : null,
              borderColor: FlumusicColors.glassBorder,
              padding: const EdgeInsets.all(4.0),
              child: Semantics(
                selected: isSearchActive,
                button: true,
                label: 'Search',
                child: Tooltip(
                  message: 'Search',
                  child: Material(
                    type: MaterialType.transparency,
                    child: InkWell(
                      borderRadius: BorderRadius.circular(
                        (_searchButtonSize - 8.0) / 2.0,
                      ),
                      onTap: () => onTabSelected(AppTab.search),
                      child: CustomPaint(
                        foregroundPainter: (isSearchActive && isGlass)
                            ? _ActiveTabGlassDropPainter(
                                borderRadius: (_searchButtonSize - 8.0) / 2.0,
                                isLightTheme: glassPreset.isLightTheme,
                              )
                            : null,
                        child: AnimatedContainer(
                          duration: indicatorDuration,
                          curve: FlumusicMotion.stateChangeCurve,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: isSearchActive
                                ? activeAccent.withValues(alpha: 0.18)
                                : const Color(0x00000000),
                          ),
                          alignment: Alignment.center,
                          child: Icon(
                            CupertinoIcons.search,
                            size: 24.0,
                            color: isSearchActive
                                ? activeAccent
                                : glassPreset.foregroundPrimaryColor,
                            shadows:
                                isGlass ? glassPreset.contentShadows : null,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _NavItem extends StatelessWidget {
  const _NavItem({
    required this.icon,
    required this.label,
    required this.selected,
    required this.isGlass,
    required this.glassPreset,
    required this.indicatorDuration,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final bool selected;
  final bool isGlass;
  final LiquidGlassThemePreset glassPreset;
  final Duration indicatorDuration;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final Color color = selected
        ? glassPreset.foregroundPrimaryColor
        : glassPreset.foregroundSecondaryColor.withValues(
            alpha: glassPreset.isLightTheme ? 0.92 : 0.88,
          );
    final Color activePillFill = glassPreset.isLightTheme
        ? const Color(0xFF0F172A).withValues(alpha: isGlass ? 0.055 : 0.09)
        : FlumusicColors.glassSpecular.withValues(alpha: isGlass ? 0.14 : 0.12);
    final List<Shadow>? contentShadows =
        isGlass ? glassPreset.contentShadows : null;

    final Widget pillContent = AnimatedContainer(
      duration: indicatorDuration,
      curve: FlumusicMotion.stateChangeCurve,
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(28.0),
        color: selected ? activePillFill : Colors.transparent,
      ),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(
            icon,
            color: color,
            size: 22,
            shadows: contentShadows,
          ),
          const SizedBox(height: 2.0),
          Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: FlumusicTypography.labelSm.copyWith(
              color: color,
              fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
              letterSpacing: 0.15,
              shadows: contentShadows,
            ),
          ),
        ],
      ),
    );

    return Expanded(
      child: Semantics(
        selected: selected,
        button: true,
        label: label,
        child: Material(
          type: MaterialType.transparency,
          child: InkWell(
            borderRadius: BorderRadius.circular(28.0),
            onTap: onTap,
            child: (selected && isGlass)
                ? CustomPaint(
                    key: const ValueKey<String>(
                      'app_shell_active_nav_glass_drop',
                    ),
                    foregroundPainter: _ActiveTabGlassDropPainter(
                      borderRadius: 28.0,
                      isLightTheme: glassPreset.isLightTheme,
                    ),
                    child: pillContent,
                  )
                : pillContent,
          ),
        ),
      ),
    );
  }
}

/// Paints a delicate glass-drop finish for the active pill inside the floating
/// dock: subtle top sheen plus a `0.7 px` diagonal hairline rim.
class _ActiveTabGlassDropPainter extends CustomPainter {
  const _ActiveTabGlassDropPainter({
    required this.borderRadius,
    this.isLightTheme = false,
  });

  final double borderRadius;
  final bool isLightTheme;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) {
      return;
    }

    final Rect rect = Offset.zero & size;
    final double clampedRadius =
        borderRadius.clamp(0.0, size.shortestSide * 0.5);
    final RRect outerRRect = RRect.fromRectAndRadius(
      rect,
      Radius.circular(clampedRadius),
    );

    canvas.save();
    canvas.clipRRect(outerRRect);

    // 1. Subtle top specular sheen + convex highlight for the lifted glass lens.
    final Rect sheenRect = Rect.fromLTWH(
      0.0,
      0.0,
      size.width,
      size.height * 0.44,
    );
    final Paint sheenPaint = Paint()
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        colors: <Color>[
          FlumusicColors.glassSpecular
              .withValues(alpha: isLightTheme ? 0.24 : 0.12),
          FlumusicColors.glassSpecular.withValues(alpha: 0.0),
        ],
      ).createShader(sheenRect);
    canvas.drawRect(sheenRect, sheenPaint);

    // 2. Diagonal 0.7 px specular catchlight border (top-left -> bottom-right bounce).
    const double strokeWidth = 0.7;
    final Color rimColor = isLightTheme
        ? const Color(0xFF64748B)
        : FlumusicColors.glassSpecular;
    final Paint borderPaint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = strokeWidth
      ..shader = LinearGradient(
        begin: Alignment.topLeft,
        end: Alignment.bottomRight,
        stops: const <double>[0.0, 0.45, 1.0],
        colors: <Color>[
          rimColor.withValues(alpha: isLightTheme ? 0.11 : 0.28),
          rimColor.withValues(alpha: isLightTheme ? 0.03 : 0.05),
          rimColor.withValues(alpha: isLightTheme ? 0.08 : 0.14),
        ],
      ).createShader(rect);
    canvas.drawRRect(outerRRect.deflate(strokeWidth * 0.5), borderPaint);

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _ActiveTabGlassDropPainter oldDelegate) {
    return oldDelegate.borderRadius != borderRadius ||
        oldDelegate.isLightTheme != isLightTheme;
  }
}
