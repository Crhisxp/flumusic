import 'dart:async';
import 'dart:collection';
import 'dart:io';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Uint64List;

import '../screens/home_screen.dart';
import '../screens/search_screen.dart';
import '../screens/settings_screen.dart';
import '../src/rust/api.dart' as rust_api;
import '../src/rust/third_party/flumusic_core/audio/dsp.dart';
import '../src/rust/third_party/flumusic_core/domain/error.dart';
import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../widgets/state_views.dart';
import 'album_palette_service.dart';
import 'flumusic_gateway.dart';
import 'lyrics_font_service.dart';
import 'native_audio_player_bridge.dart';
import 'platform_media_bridge.dart';
import 'playback_error_formatter.dart';
import 'visual_preferences_service.dart';

/// Application state controller coordinating [FlumusicGateway],
/// [PlatformMediaBridge], and optional platform-native [NativeAudioPlayerBridge]
/// without holding domain or playback business logic.
class FlumusicController extends ChangeNotifier {
  FlumusicController({
    required FlumusicGateway gateway,
    PlatformMediaBridge? bridge,
    NativeAudioPlayerBridge? audioPlayer,
    AlbumPaletteService? paletteService,
    LyricsFontService? lyricsFontService,
    VisualPreferencesService? visualPreferencesService,
    Duration searchDebounce = const Duration(milliseconds: 300),
    Duration metadataDebounce = const Duration(milliseconds: 550),
    Duration nativeRetryBaseDelay = const Duration(milliseconds: 300),
  })  : _gateway = gateway,
        _bridge = bridge ?? MethodChannelPlatformMediaBridge(),
        _audioPlayer = audioPlayer ?? MethodChannelNativeAudioPlayerBridge(),
        _paletteService = paletteService ?? AlbumPaletteService(),
        _ownsLyricsFontService = lyricsFontService == null,
        _lyricsFontService = lyricsFontService ?? LyricsFontService(),
        _ownsVisualPreferencesService = visualPreferencesService == null,
        _visualPreferencesService =
            visualPreferencesService ?? VisualPreferencesService(),
        _searchDebounce = searchDebounce,
        _metadataDebounce = metadataDebounce,
        _nativeRetryBaseDelay = nativeRetryBaseDelay {
    _lyricsFontService.addListener(_onLyricsFontServiceChanged);
    _visualPreferencesService.addListener(_onVisualPreferencesChanged);
  }

  static const int kMaxNativeErrorRetries = 2;
  static const int kMaxSearchCacheEntries = 64;

  final LinkedHashMap<String, MusicSearchResult> _searchCache =
      LinkedHashMap<String, MusicSearchResult>();

  final FlumusicGateway _gateway;
  final PlatformMediaBridge _bridge;
  final NativeAudioPlayerBridge _audioPlayer;
  final AlbumPaletteService _paletteService;
  final bool _ownsLyricsFontService;
  final LyricsFontService _lyricsFontService;
  final bool _ownsVisualPreferencesService;
  final VisualPreferencesService _visualPreferencesService;
  final Duration _searchDebounce;
  final Duration _metadataDebounce;
  final Duration _nativeRetryBaseDelay;

  StreamSubscription<PlaybackState>? _playbackSub;
  StreamSubscription<PlatformMediaEvent>? _bridgeEventsSub;
  StreamSubscription<NativeAudioPlayerEvent>? _nativeAudioSub;
  Timer? _searchDebounceTimer;
  Timer? _deferredMetadataTimer;
  Timer? _nextTrackPrefetchTimer;
  TrackId? _lastPrefetchedNextTrackId;
  int _trackMetadataGeneration = 0;
  bool _disposed = false;

  bool _useNativeAudioPlayer = false;
  int _nativePlaybackGeneration = 0;
  String? _nativeWinningClient;
  int _nativeErrorRetryCount = 0;
  bool _nativeHotRecoveryInFlight = false;
  bool _nativeWasPlayingBeforeError = false;
  int _nativeLastKnownPositionMs = 0;
  final List<String> _nativeExcludedClientsForTrack = <String>[];
  bool _nativeNeedsReloadOnPlay = false;
  AudioCodec? _nativeActiveCodec;
  AudioQuality? _nativeActiveQuality;
  String? _nativeErrorMessage;

  PlaybackState _playbackState = PlaybackState(
    status: PlaybackStatus.idle,
    positionMs: BigInt.zero,
    bufferedMs: BigInt.zero,
    durationMs: BigInt.zero,
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    audioFocusDucked: false,
    outputLatencyMs: 0,
  );

  AudioQueue _queue = AudioQueue(
    items: const <Track>[],
    repeatMode: RepeatMode.off,
    shuffleEnabled: false,
    shuffleOrder: Uint64List(0),
  );

  bool _isPowerSaveMode = false;
  bool _isInitialized = false;

  FlumusicViewState _homeState = FlumusicViewState.loading;
  FlumusicViewState _libraryState = FlumusicViewState.loading;
  FlumusicViewState _searchState = FlumusicViewState.empty;
  FlumusicViewState _lyricsState = FlumusicViewState.empty;
  FlumusicViewState _queueState = FlumusicViewState.empty;

  String? _homeErrorMessage;
  String? _libraryErrorMessage;
  String? _searchErrorMessage;
  String? _lyricsErrorMessage;

  List<Track> _favorites = <Track>[];
  Set<TrackId> _favoriteIds = <TrackId>{};
  List<Playlist> _playlists = <Playlist>[];
  List<Track> _recentHistory = <Track>[];
  HomeFeed? _homeFeed;
  bool _isLoadingHomeFeed = false;
  int _homeFeedGeneration = 0;
  YouTubeAuthStatus _youtubeAuthStatus = const YouTubeAuthStatus(
    signedIn: false,
    hasSapisid: false,
    cookieCount: 0,
  );
  bool _isUpdatingYouTubeAuth = false;

  String _searchQuery = '';
  SearchFilter _searchFilter = SearchFilter.all;
  SearchResult? _searchResult;
  MusicSearchResult? _musicSearchResult;
  int _searchGeneration = 0;
  final Map<String, String> _artistAvatarByName = <String, String>{};
  final List<String> _recentQueries = <String>[];

  List<MusicGenreCategory> _musicGenres = const <MusicGenreCategory>[];
  String? _activeGenreLabel;
  String? _activeGenreParams;
  GenreBrowseResult? _activeGenreResult;
  FlumusicViewState _genreBrowseState = FlumusicViewState.empty;
  String? _genreBrowseErrorMessage;
  int _genreBrowseGeneration = 0;
  bool _isLoadingMusicGenres = false;

  PlaybackMediaMode _activeMediaMode = PlaybackMediaMode.song;
  bool _isSwitchingMediaMode = false;
  bool _inMediaModeSwitch = false;
  TrackId? _pendingMediaModeTrackId;
  String? _videoPreviewThumbnailUrl;
  String? _mediaModeNotice;
  final Map<String, TrackCounterpart> _counterpartsByKey =
      <String, TrackCounterpart>{};

  List<LyricsLine> _lyricsLines = <LyricsLine>[];
  LyricsSource _lyricsSource = LyricsSource.none;
  LyricsKind _lyricsKind = LyricsKind.none;
  int _lyricsOffsetMs = 0;
  int _playbackDiscontinuity = 0;
  int _lastNotifiedDiscontinuity = 0;
  final Map<TrackId, (List<LyricsLine>, LyricsSource, LyricsKind)> _lyricsCache =
      <TrackId, (List<LyricsLine>, LyricsSource, LyricsKind)>{};
  TrackId? _lyricsInFlightTrackId;
  int? _lyricsInFlightGeneration;

  static const List<String> kDefaultLyricsProviderOrder = <String>[
    'unison',
    'better_lyrics',
    'lrc_red',
    'lyrics_plus',
    'netease',
    'kugou',
    'lrclib',
    'youtube_transcript',
  ];

  StreamingQualityOption _selectedQuality = StreamingQualityOption.high;
  AppIconOption _selectedAppIcon = AppIconOption.vinyl;
  int _lastClearedLyricsCount = 0;

  AppPreferences _appPreferences = const AppPreferences(
    audioQualityWifi: AudioQuality.high,
    audioQualityCellular: AudioQuality.standard,
    autoplayEnabled: false,
    lyricsProviderOrder: kDefaultLyricsProviderOrder,
    disabledLyricsProviders: <String>[],
    preferWordByWord: true,
    audioCacheLimitMb: 512,
    offlineOnlyMode: false,
    smartDownloadEnabled: false,
    smartDownloadWifiOnly: true,
    smartDownloadLimitMb: 512,
  );
  StorageStats? _storageStats;
  int _audioCacheUsedBytes = 0;
  int _audioCacheLimitBytes = 512 * 1024 * 1024;
  bool? _isIgnoringBatteryOptimizations;
  final Map<TrackId, DownloadedTrackInfo> _downloadsByTrackId =
      <TrackId, DownloadedTrackInfo>{};
  final Set<TrackId> _activeDownloadTrackIds = <TrackId>{};
  final Map<TrackId, Track> _playlistTracksCache = <TrackId, Track>{};
  final Map<String, AlbumSearchItem> _resolvedAlbumByKey =
      <String, AlbumSearchItem>{};
  int _lastSavedQueuePositionMs = -1;
  DateTime _lastQueuePositionPersistAt = DateTime.fromMillisecondsSinceEpoch(0);
  bool _smartDownloadMaintenanceInFlight = false;

  bool _autoplayEnabled = false;
  bool _isPreloadingAutoplay = false;
  bool _inQueueTransition = false;
  TrackId? _anchoredTrackId;

  AlbumPalette _currentPalette = AlbumPalette.fallback;
  final Map<TrackId, AlbumPalette> _paletteByTrackId =
      <TrackId, AlbumPalette>{};
  final Map<TrackId, String> _paletteUrlByTrackId = <TrackId, String>{};
  String? _lastPaletteUrl;

  final Map<TrackId, String> _resolvedArtworkUrls = <TrackId, String>{};
  final Set<TrackId> _artworkLookupInFlight = <TrackId>{};

  final ValueNotifier<int> _positionMsNotifier = ValueNotifier<int>(0);
  final ValueNotifier<int> _playbackStateRevision = ValueNotifier<int>(0);
  final ValueNotifier<int> _lyricsRevision = ValueNotifier<int>(0);
  final ValueNotifier<int> _searchRevision = ValueNotifier<int>(0);

  ValueListenable<int> get playbackListenable => _playbackStateRevision;
  ValueListenable<int> get lyricsListenable => _lyricsRevision;
  ValueListenable<int> get searchListenable => _searchRevision;

  static const int kSleepTimerFadeOutSeconds = 12;
  Timer? _sleepTimer;
  int _sleepTimerRemainingSeconds = 0;
  bool _sleepTimerEndOfTrack = false;
  bool _sleepTimerFadeStarted = false;
  final ValueNotifier<String?> _sleepTimerLabelNotifier =
      ValueNotifier<String?>(null);

  ValueListenable<String?> get sleepTimerLabelListenable =>
      _sleepTimerLabelNotifier;
  ValueListenable<String?> get sleepTimerListenable => _sleepTimerLabelNotifier;
  String? get sleepTimerLabel => _sleepTimerLabelNotifier.value;

  // Parametric EQ state backed by a dedicated ValueNotifier so slider drags
  // never trigger global rebuilds across Home/Search.
  static const EqProfile kDefaultFlatEqProfile = EqProfile(
    id: 'preset-flat',
    name: 'Flat',
    enabled: false,
    preampDb: 0.0,
    bands: <EqBand>[],
    limiterEnabled: true,
  );

  static const int kDefaultEqCurvePoints = 80;

  static List<double> defaultEqCurveFreqs({int points = kDefaultEqCurvePoints}) {
    final int count = points < 2 ? 2 : points;
    const double minLog = 1.3010299956639813; // log10(20)
    const double maxLog = 4.301029995663981; // log10(20000)
    return List<double>.generate(
      count,
      (int i) => pow(10.0, minLog + (maxLog - minLog) * (i / (count - 1)))
          .toDouble(),
      growable: false,
    );
  }

  static final List<double> _eqCurveFreqs = defaultEqCurveFreqs();

  final ValueNotifier<EqState> _eqNotifier = ValueNotifier<EqState>(
    EqState(
      activeProfile: kDefaultFlatEqProfile,
      profiles: const <EqProfile>[kDefaultFlatEqProfile],
      curveDb: List<double>.filled(kDefaultEqCurvePoints, 0.0, growable: false),
    ),
  );
  Timer? _eqDebounceTimer;
  EqProfile? _pendingEqProfile;

  ValueListenable<EqState> get eqListenable => _eqNotifier;
  EqState get eqState => _eqNotifier.value;

  void _syncEqToNativePlayer(EqProfile profile) {
    final NativeAudioPlayerBridge player = _audioPlayer;
    if (player is MethodChannelNativeAudioPlayerBridge) {
      unawaited(player.applyEqProfile(profile));
    }
  }

  List<double> evaluateEqCurve(EqProfile profile, List<double> freqsHz) {
    final FlumusicGateway gw = _gateway;
    if (gw is RustFlumusicGateway) {
      try {
        return gw.evaluateEqCurve(profile: profile, freqsHz: freqsHz);
      } catch (_) {
        // Fall through to flat curve when FFI is unavailable (e.g. tests).
      }
    }
    return List<double>.filled(freqsHz.length, 0.0, growable: false);
  }

  Future<void> loadEqState() async {
    if (_disposed) return;
    final FlumusicGateway gw = _gateway;
    if (gw is! RustFlumusicGateway) return;

    _eqNotifier.value = _eqNotifier.value.copyWith(
      isLoading: true,
      clearError: true,
    );
    try {
      final EqProfile active = await gw.getEqState();
      final List<EqProfile> profiles = await gw.listEqProfiles();
      if (_disposed) return;
      _eqNotifier.value = EqState(
        activeProfile: active,
        profiles: profiles.isEmpty ? const <EqProfile>[kDefaultFlatEqProfile] : profiles,
        curveDb: evaluateEqCurve(active, _eqCurveFreqs),
        isLoading: false,
      );
      _syncEqToNativePlayer(active);
    } catch (e) {
      if (_disposed) return;
      _eqNotifier.value = _eqNotifier.value.copyWith(
        isLoading: false,
        errorMessage: 'No se pudo cargar el ecualizador: $e',
      );
    }
  }

  Future<EqProfile> setEqEnabled(bool enabled) async {
    final EqProfile next = EqProfile(
      id: _eqNotifier.value.activeProfile.id,
      name: _eqNotifier.value.activeProfile.name,
      enabled: enabled,
      preampDb: _eqNotifier.value.activeProfile.preampDb,
      bands: _eqNotifier.value.activeProfile.bands,
      limiterEnabled: _eqNotifier.value.activeProfile.limiterEnabled,
    );
    _eqNotifier.value = _eqNotifier.value.copyWith(
      activeProfile: next,
      curveDb: evaluateEqCurve(next, _eqCurveFreqs),
      clearError: true,
    );
    _syncEqToNativePlayer(next);
    final FlumusicGateway gw = _gateway;
    if (gw is! RustFlumusicGateway) return next;
    try {
      final EqProfile saved = await gw.setEqEnabled(enabled: enabled);
      if (!_disposed) {
        _eqNotifier.value = _eqNotifier.value.copyWith(
          activeProfile: saved,
          curveDb: evaluateEqCurve(saved, _eqCurveFreqs),
          clearError: true,
        );
      }
      return saved;
    } catch (e) {
      if (!_disposed) {
        _eqNotifier.value = _eqNotifier.value.copyWith(
          errorMessage: 'No se pudo cambiar el estado del EQ: $e',
        );
      }
      return next;
    }
  }

  Future<EqProfile> setEqProfile(
    EqProfile profile, {
    bool debounce = false,
  }) async {
    _eqNotifier.value = _eqNotifier.value.copyWith(
      activeProfile: profile,
      curveDb: evaluateEqCurve(profile, _eqCurveFreqs),
      clearError: true,
    );
    _syncEqToNativePlayer(profile);

    if (debounce) {
      _pendingEqProfile = profile;
      _eqDebounceTimer?.cancel();
      _eqDebounceTimer = Timer(const Duration(milliseconds: 60), () {
        final EqProfile? pending = _pendingEqProfile;
        _pendingEqProfile = null;
        if (pending != null && !_disposed) {
          unawaited(_commitEqProfile(pending));
        }
      });
      return profile;
    }

    _eqDebounceTimer?.cancel();
    _pendingEqProfile = null;
    return _commitEqProfile(profile);
  }

  Future<EqProfile> _commitEqProfile(EqProfile profile) async {
    final FlumusicGateway gw = _gateway;
    if (gw is! RustFlumusicGateway) return profile;
    try {
      final EqProfile saved = await gw.setEqProfile(profile: profile);
      if (!_disposed) {
        _eqNotifier.value = _eqNotifier.value.copyWith(
          activeProfile: saved,
          curveDb: evaluateEqCurve(saved, _eqCurveFreqs),
          clearError: true,
        );
      }
      return saved;
    } catch (e) {
      if (!_disposed) {
        _eqNotifier.value = _eqNotifier.value.copyWith(
          errorMessage: 'No se pudo aplicar el perfil EQ: $e',
        );
      }
      return profile;
    }
  }

  Future<EqProfile> saveEqProfile(EqProfile profile) async {
    final FlumusicGateway gw = _gateway;
    final EqProfile saved = gw is RustFlumusicGateway
        ? await gw.saveEqProfile(profile: profile)
        : profile;
    final List<EqProfile> updated = List<EqProfile>.from(
      _eqNotifier.value.profiles,
    );
    final int existingIdx = updated.indexWhere((EqProfile p) => p.id == saved.id);
    if (existingIdx >= 0) {
      updated[existingIdx] = saved;
    } else {
      updated.add(saved);
    }
    if (!_disposed) {
      _eqNotifier.value = _eqNotifier.value.copyWith(
        profiles: updated,
        clearError: true,
      );
    }
    return saved;
  }

  Future<bool> deleteEqProfile(String profileId) async {
    final FlumusicGateway gw = _gateway;
    final bool deleted = gw is RustFlumusicGateway
        ? await gw.deleteEqProfile(profileId: profileId)
        : _eqNotifier.value.profiles.any((EqProfile p) => p.id == profileId);
    if (deleted && !_disposed) {
      final List<EqProfile> nextProfiles = _eqNotifier.value.profiles
          .where((EqProfile p) => p.id != profileId)
          .toList(growable: false);
      _eqNotifier.value = _eqNotifier.value.copyWith(
        profiles: nextProfiles,
        clearError: true,
      );
    }
    return deleted;
  }

  Future<EqProfile> importAutoEqProfile({
    required String name,
    required String rawText,
  }) async {
    final FlumusicGateway gw = _gateway;
    if (gw is! RustFlumusicGateway) {
      throw StateError('AutoEq import requires native Rust backend');
    }
    final EqProfile imported = await gw.importAutoeqProfile(
      name: name,
      rawText: rawText,
    );
    final EqProfile activated = await gw.setEqProfile(profile: imported);
    final List<EqProfile> profiles = await gw.listEqProfiles();
    if (!_disposed) {
      _eqNotifier.value = EqState(
        activeProfile: activated,
        profiles: profiles,
        curveDb: evaluateEqCurve(activated, _eqCurveFreqs),
      );
      _syncEqToNativePlayer(activated);
    }
    return activated;
  }
  bool get isSleepTimerActive =>
      _sleepTimerEndOfTrack || _sleepTimerRemainingSeconds > 0;
  bool get isSleepTimerEndOfTrack => _sleepTimerEndOfTrack;
  int get sleepTimerRemainingSeconds => _sleepTimerRemainingSeconds;

  String _formatSleepTimerDuration(int totalSeconds) {
    final int clamped = totalSeconds < 0 ? 0 : totalSeconds;
    final int mins = clamped ~/ 60;
    final int secs = clamped % 60;
    final String mm = mins.toString().padLeft(2, '0');
    final String ss = secs.toString().padLeft(2, '0');
    return '$mm:$ss';
  }

  void setSleepTimerMinutes(int minutes) {
    if (_disposed || minutes <= 0) {
      cancelSleepTimer();
      return;
    }
    _clearSleepTimerState(cancelNativeFade: true);
    _sleepTimerRemainingSeconds = minutes * 60;
    _sleepTimerLabelNotifier.value =
        _formatSleepTimerDuration(_sleepTimerRemainingSeconds);
    _sleepTimer = Timer.periodic(
      const Duration(seconds: 1),
      (_) => _handleSleepTimerTick(),
    );
    _safeNotify();
  }

  void setSleepTimerEndOfTrack() {
    if (_disposed) return;
    _clearSleepTimerState(cancelNativeFade: true);
    _sleepTimerEndOfTrack = true;
    _sleepTimerLabelNotifier.value = 'Fin de pista';
    _safeNotify();
  }

  void cancelSleepTimer() {
    if (!isSleepTimerActive && !_sleepTimerFadeStarted) return;
    _clearSleepTimerState(cancelNativeFade: true);
    _safeNotify();
  }

  void _clearSleepTimerState({required bool cancelNativeFade}) {
    _sleepTimer?.cancel();
    _sleepTimer = null;
    _sleepTimerRemainingSeconds = 0;
    _sleepTimerEndOfTrack = false;
    final bool hadFade = _sleepTimerFadeStarted;
    _sleepTimerFadeStarted = false;
    _sleepTimerLabelNotifier.value = null;
    if (cancelNativeFade &&
        hadFade &&
        _audioPlayer is MethodChannelNativeAudioPlayerBridge) {
      unawaited(_audioPlayer.cancelFadeOut());
    }
  }

  void _handleSleepTimerTick() {
    if (_disposed) return;
    if (_sleepTimerRemainingSeconds <= 0) {
      _clearSleepTimerState(cancelNativeFade: false);
      unawaited(pause());
      _safeNotify();
      return;
    }
    _sleepTimerRemainingSeconds -= 1;
    _sleepTimerLabelNotifier.value =
        _formatSleepTimerDuration(_sleepTimerRemainingSeconds);

    if (_sleepTimerRemainingSeconds == kSleepTimerFadeOutSeconds &&
        !_sleepTimerFadeStarted &&
        _playbackState.status == PlaybackStatus.playing &&
        _audioPlayer is MethodChannelNativeAudioPlayerBridge) {
      _sleepTimerFadeStarted = true;
      unawaited(
        _audioPlayer.fadeOutAndPause(
          durationMs: kSleepTimerFadeOutSeconds * 1000,
        ),
      );
    }

    if (_sleepTimerRemainingSeconds <= 0) {
      final bool nativeFading = _sleepTimerFadeStarted;
      _clearSleepTimerState(cancelNativeFade: false);
      if (!nativeFading) {
        unawaited(pause());
      }
      _safeNotify();
    }
  }

  PlaybackState get playbackState => _playbackState;

  Track? get currentTrackWithArtwork {
    final Track? current = _playbackState.currentTrack;
    if (current == null) return null;
    return _withResolvedArtwork(current);
  }

  PlaybackState get playbackStateWithArtwork {
    final Track? track = currentTrackWithArtwork;
    if (track == null || identical(track, _playbackState.currentTrack)) {
      return _playbackState;
    }
    return PlaybackState(
      status: _playbackState.status,
      currentTrack: track,
      positionMs: _playbackState.positionMs,
      bufferedMs: _playbackState.bufferedMs,
      durationMs: _playbackState.durationMs,
      queueIndex: _playbackState.queueIndex,
      repeatMode: _playbackState.repeatMode,
      shuffleEnabled: _playbackState.shuffleEnabled,
      audioFocusDucked: _playbackState.audioFocusDucked,
      outputLatencyMs: _playbackState.outputLatencyMs,
      activeCodec: _playbackState.activeCodec,
      activeQuality: _playbackState.activeQuality,
      lastError: _playbackState.lastError,
    );
  }

  String? resolvedArtworkUrlFor(Track track) {
    final String? resolved = _resolvedArtworkUrls[track.id];
    if (resolved != null && resolved.isNotEmpty) {
      return resolved;
    }
    return track.artworkUrl;
  }

  Track _withResolvedArtwork(Track track) {
    final String? resolved = _resolvedArtworkUrls[track.id];
    if (resolved == null || resolved.isEmpty || resolved == track.artworkUrl) {
      return track;
    }
    return Track(
      id: track.id,
      title: track.title,
      artist: track.artist,
      album: track.album,
      durationMs: track.durationMs,
      artworkUrl: resolved,
      explicit: track.explicit,
    );
  }

  ValueListenable<int> get positionMsListenable => _positionMsNotifier;
  AlbumPalette get currentPalette => _currentPalette;
  AudioQueue get queue => _queue;
  bool get isPowerSaveMode => _isPowerSaveMode;
  bool get isInitialized => _isInitialized;
  bool get useNativeAudioPlayer => _useNativeAudioPlayer;
  String? get nativeErrorMessage => _nativeErrorMessage;

  FlumusicViewState get homeState => _homeState;
  FlumusicViewState get libraryState => _libraryState;
  FlumusicViewState get searchState => _searchState;
  FlumusicViewState get lyricsState => _lyricsState;
  FlumusicViewState get queueState => _queueState;

  String? get homeErrorMessage => _homeErrorMessage;
  String? get libraryErrorMessage => _libraryErrorMessage;
  String? get searchErrorMessage => _searchErrorMessage;
  String? get lyricsErrorMessage => _lyricsErrorMessage;

  List<Track> get favorites => _favorites;
  List<Playlist> get playlists => _playlists;
  List<Track> get recentHistory => _recentHistory;
  HomeFeed? get homeFeed => _homeFeed;
  bool get isLoadingHomeFeed => _isLoadingHomeFeed;
  YouTubeAuthStatus get youtubeAuthStatus => _youtubeAuthStatus;
  bool get isUpdatingYouTubeAuth => _isUpdatingYouTubeAuth;

  Track? get quickResumeTrack =>
      _playbackState.currentTrack ??
      (_recentHistory.isNotEmpty ? _recentHistory.first : null);

  bool isFavorite(TrackId id) => _favoriteIds.contains(id);

  String get searchQuery => _searchQuery;
  SearchFilter get searchFilter => _searchFilter;
  SearchResult? get searchResult => _searchResult;
  MusicSearchResult? get musicSearchResult => _musicSearchResult;
  List<String> get recentQueries => List<String>.unmodifiable(_recentQueries);

  List<MusicGenreCategory> get musicGenres => _musicGenres;
  String? get activeGenreLabel => _activeGenreLabel;
  GenreBrowseResult? get activeGenreResult => _activeGenreResult;
  FlumusicViewState get genreBrowseState => _genreBrowseState;
  String? get genreBrowseErrorMessage => _genreBrowseErrorMessage;
  bool get isBrowsingGenre => _activeGenreLabel != null;

  PlaybackMediaMode get activeMediaMode => _activeMediaMode;
  bool get isSwitchingMediaMode => _isSwitchingMediaMode;
  String? get videoPreviewThumbnailUrl => _videoPreviewThumbnailUrl;
  String? get mediaModeNotice => _mediaModeNotice;

  List<String>? _romanizedLyricsLines;
  List<String>? _translatedLyricsLines;
  bool _isRomanizingLyrics = false;
  bool _isTranslatingLyrics = false;
  String? _lyricsTransformNotice;

  List<String>? get romanizedLyricsLines => _romanizedLyricsLines;
  List<String>? get translatedLyricsLines => _translatedLyricsLines;
  bool get isRomanizingLyrics => _isRomanizingLyrics;
  bool get isTranslatingLyrics => _isTranslatingLyrics;
  String? get lyricsTransformNotice => _lyricsTransformNotice;

  String resolveEffectiveLyricsTargetLang() {
    final String configured =
        _visualPreferencesService.lyricsTranslationLang.trim();
    if (configured.isNotEmpty) {
      return configured;
    }
    final String systemCode =
        PlatformDispatcher.instance.locale.languageCode.trim();
    return systemCode.isNotEmpty ? systemCode : 'es';
  }

  String _lyricsCanonicalKey() {
    final Track? track = _playbackState.currentTrack;
    if (track == null) return '';
    return '${track.artist.trim().toLowerCase()}::'
        '${track.title.trim().toLowerCase()}::'
        '${track.durationMs.toInt() ~/ 5000}';
  }

  void _clearLyricsTransforms() {
    _romanizedLyricsLines = null;
    _translatedLyricsLines = null;
    _isRomanizingLyrics = false;
    _isTranslatingLyrics = false;
    _lyricsTransformNotice = null;
  }

  Future<void> toggleRomanizeLyrics() async {
    if (_disposed || _lyricsLines.isEmpty) return;
    if (_romanizedLyricsLines != null && _romanizedLyricsLines!.isNotEmpty) {
      _romanizedLyricsLines = null;
      _lyricsTransformNotice = null;
      _notifyLyricsOnly();
      return;
    }
    final Track? track = _playbackState.currentTrack;
    if (track == null) return;
    final int gen = _trackMetadataGeneration;
    _isRomanizingLyrics = true;
    _lyricsTransformNotice = null;
    _notifyLyricsOnly();
    try {
      final LyricsTransformResult res = await rust_api.romanizeLyrics(
        canonicalKey: _lyricsCanonicalKey(),
        lines: _lyricsLines.map((LyricsLine l) => l.text).toList(),
      );
      if (_disposed ||
          gen != _trackMetadataGeneration ||
          _playbackState.currentTrack?.id != track.id) {
        return;
      }
      switch (res.status) {
        case LyricsTransformStatus.ready:
          _romanizedLyricsLines = res.lines;
          final bool hasUnresolvedCjk = res.lines.any(
            (String line) =>
                RegExp(r'[\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF]')
                    .hasMatch(line),
          );
          _lyricsTransformNotice = hasUnresolvedCjk
              ? 'Romanización local (kana; sin conexión para kanji)'
              : null;
        case LyricsTransformStatus.alreadyRomanized:
          _romanizedLyricsLines = null;
          _lyricsTransformNotice = 'Ya está en alfabeto latino';
        case LyricsTransformStatus.sameLanguage:
        case LyricsTransformStatus.unavailable:
          debugPrint(
            '[Flumusic][LyricsTransform] romanize status=${res.status.name} '
            'lines=${_lyricsLines.length}',
          );
          _romanizedLyricsLines = null;
          _lyricsTransformNotice = 'No se pudo romanizar';
      }
    } catch (error) {
      debugPrint(
        '[Flumusic][LyricsTransform] romanize failed: $error',
      );
      if (_disposed || gen != _trackMetadataGeneration) return;
      _romanizedLyricsLines = null;
      _lyricsTransformNotice = 'No se pudo romanizar';
    } finally {
      if (!_disposed && gen == _trackMetadataGeneration) {
        _isRomanizingLyrics = false;
        _notifyLyricsOnly();
      }
    }
  }

  Future<void> toggleTranslateLyrics({String? targetLangOverride}) async {
    if (_disposed || _lyricsLines.isEmpty) return;
    if (targetLangOverride == null &&
        _translatedLyricsLines != null &&
        _translatedLyricsLines!.isNotEmpty) {
      _translatedLyricsLines = null;
      _lyricsTransformNotice = null;
      _notifyLyricsOnly();
      return;
    }
    final Track? track = _playbackState.currentTrack;
    if (track == null) return;
    final int gen = _trackMetadataGeneration;
    final String targetLang =
        (targetLangOverride != null && targetLangOverride.trim().isNotEmpty)
            ? targetLangOverride.trim()
            : resolveEffectiveLyricsTargetLang();
    _isTranslatingLyrics = true;
    _lyricsTransformNotice = null;
    _notifyLyricsOnly();
    try {
      final LyricsTransformResult res = await rust_api.translateLyrics(
        canonicalKey: _lyricsCanonicalKey(),
        lines: _lyricsLines.map((LyricsLine l) => l.text).toList(),
        targetLang: targetLang,
      );
      if (_disposed ||
          gen != _trackMetadataGeneration ||
          _playbackState.currentTrack?.id != track.id) {
        return;
      }
      switch (res.status) {
        case LyricsTransformStatus.ready:
          _translatedLyricsLines = res.lines;
          _lyricsTransformNotice = null;
        case LyricsTransformStatus.sameLanguage:
          _translatedLyricsLines = null;
          _lyricsTransformNotice = 'Ya está en el idioma seleccionado';
        case LyricsTransformStatus.alreadyRomanized:
        case LyricsTransformStatus.unavailable:
          debugPrint(
            '[Flumusic][LyricsTransform] translate target=$targetLang '
            'status=${res.status.name} lines=${_lyricsLines.length}',
          );
          _translatedLyricsLines = null;
          _lyricsTransformNotice = 'No se pudo traducir';
      }
    } catch (error) {
      debugPrint(
        '[Flumusic][LyricsTransform] translate target=$targetLang failed: $error',
      );
      if (_disposed || gen != _trackMetadataGeneration) return;
      _translatedLyricsLines = null;
      _lyricsTransformNotice = 'No se pudo traducir';
    } finally {
      if (!_disposed && gen == _trackMetadataGeneration) {
        _isTranslatingLyrics = false;
        _notifyLyricsOnly();
      }
    }
  }

  Future<void> setLyricsTranslationLangAndRefresh(String code) async {
    await _visualPreferencesService.setLyricsTranslationLang(code);
    if (_translatedLyricsLines != null && _translatedLyricsLines!.isNotEmpty) {
      await toggleTranslateLyrics(
        targetLangOverride: resolveEffectiveLyricsTargetLang(),
      );
    }
  }

  List<LyricsLine> get lyricsLines => _lyricsLines;
  LyricsSource get lyricsSource => _lyricsSource;
  LyricsKind get lyricsKind => _lyricsKind;
  int get lyricsOffsetMs => _lyricsOffsetMs;
  int get playbackDiscontinuity => _playbackDiscontinuity;
  LyricsFontService get lyricsFontService => _lyricsFontService;
  String? get lyricsFontFamily => _lyricsFontService.activeFontFamily;
  double get lyricsFontScale => _lyricsFontService.fontScale;

  StreamingQualityOption get selectedQuality => _selectedQuality;
  AppIconOption get selectedAppIcon => _selectedAppIcon;
  AppPreferences get appPreferences => _appPreferences;
  StorageStats? get storageStats => _storageStats;
  int get audioCacheUsedBytes => _audioCacheUsedBytes;
  int get audioCacheLimitBytes => _audioCacheLimitBytes;
  bool get isBatteryOptimizationExempt =>
      _isIgnoringBatteryOptimizations ?? !_isPowerSaveMode;
  List<DownloadedTrackInfo> get downloadedTracks => _downloadsByTrackId.values
      .where((DownloadedTrackInfo d) => d.status == DownloadStatus.downloaded)
      .toList(growable: false)
    ..sort(
      (DownloadedTrackInfo a, DownloadedTrackInfo b) =>
          b.downloadedAtEpochMs.compareTo(a.downloadedAtEpochMs),
    );
  int get downloadedTrackCount => _downloadsByTrackId.values
      .where((DownloadedTrackInfo d) => d.status == DownloadStatus.downloaded)
      .length;

  DownloadStatus downloadStatusFor(TrackId trackId) {
    if (_activeDownloadTrackIds.contains(trackId)) {
      return DownloadStatus.downloading;
    }
    return _downloadsByTrackId[trackId]?.status ?? DownloadStatus.available;
  }

  int downloadProgressFor(TrackId trackId) {
    return _downloadsByTrackId[trackId]?.progressPercent ?? 0;
  }

  bool isTrackDownloaded(TrackId trackId) =>
      downloadStatusFor(trackId) == DownloadStatus.downloaded;
  FlumusicVisualStyle get visualStyle => _visualPreferencesService.visualStyle;
  PlayerBackgroundStyle get playerBackgroundStyle =>
      _visualPreferencesService.playerBackgroundStyle;
  bool get dynamicLyricsBackground =>
      _visualPreferencesService.dynamicLyricsBackground;
  double get glassTintLevel => _visualPreferencesService.glassTintLevel;
  bool get scrollLongText => _visualPreferencesService.scrollLongText;
  String get recommendationCountryCode => _visualPreferencesService.countryCode;
  VisualPreferencesService get visualPreferencesService =>
      _visualPreferencesService;
  int get lastClearedLyricsCount => _lastClearedLyricsCount;
  bool get autoplayEnabled => _autoplayEnabled;
  bool get isPreloadingAutoplay => _isPreloadingAutoplay;

  Map<TrackId, Track> _knownTracksById() {
    final Map<TrackId, Track> tracks = <TrackId, Track>{};
    for (final Track t in _favorites) {
      tracks[t.id] = t;
    }
    for (final DownloadedTrackInfo info in _downloadsByTrackId.values) {
      tracks.putIfAbsent(info.track.id, () => info.track);
    }
    for (final MapEntry<TrackId, Track> entry in _playlistTracksCache.entries) {
      tracks.putIfAbsent(entry.key, () => entry.value);
    }
    for (final Track t in _recentHistory) {
      tracks.putIfAbsent(t.id, () => t);
    }
    for (final Track t in _queue.items) {
      tracks.putIfAbsent(t.id, () => t);
    }
    final Track? current = _playbackState.currentTrack;
    if (current != null) {
      tracks.putIfAbsent(current.id, () => current);
    }
    final HomeFeed? feed = _homeFeed;
    if (feed != null) {
      for (final Track t in feed.basedOnTracks) {
        tracks.putIfAbsent(t.id, () => t);
      }
      for (final Track t in feed.trendingTracks) {
        tracks.putIfAbsent(t.id, () => t);
      }
    }
    final SearchResult? result = _searchResult;
    if (result != null) {
      for (final Track t in result.tracks) {
        tracks.putIfAbsent(t.id, () => t);
      }
    }
    final MusicSearchResult? musicResult = _musicSearchResult;
    if (musicResult != null) {
      for (final Track t in musicResult.songs) {
        tracks.putIfAbsent(t.id, () => t);
      }
      for (final Track t in musicResult.videos) {
        tracks.putIfAbsent(t.id, () => t);
      }
    }
    return tracks;
  }

  List<Track> tracksForPlaylist(Playlist playlist) {
    final Map<TrackId, Track> known = _knownTracksById();
    return playlist.trackIds.map((TrackId id) {
      return known[id] ??
          Track(
            id: id,
            title: id.externalId,
            artist: '',
            durationMs: BigInt.zero,
            explicit: false,
          );
    }).toList(growable: false);
  }

  Map<String, List<Track>> get playlistTracksById {
    final Map<String, List<Track>> byId = <String, List<Track>>{};
    for (final Playlist playlist in _playlists) {
      byId[playlist.id] = tracksForPlaylist(playlist);
    }
    return byId;
  }

  Map<String, List<String>> get playlistArtworkUrls {
    final Map<TrackId, Track> known = _knownTracksById();
    final Map<String, List<String>> urlsByPlaylist = <String, List<String>>{};
    for (final Playlist playlist in _playlists) {
      final List<String> urls = <String>[];
      for (final TrackId id in playlist.trackIds) {
        final String? url = known[id]?.artworkUrl;
        if (url != null && url.isNotEmpty) {
          urls.add(url);
          if (urls.length == 4) {
            break;
          }
        }
      }
      urlsByPlaylist[playlist.id] = urls;
    }
    return urlsByPlaylist;
  }

  Map<String, BigInt> get playlistDurationsMs {
    final Map<TrackId, Track> known = _knownTracksById();
    final Map<String, BigInt> durations = <String, BigInt>{};
    for (final Playlist playlist in _playlists) {
      BigInt total = BigInt.zero;
      for (final TrackId id in playlist.trackIds) {
        final Track? track = known[id];
        if (track != null) {
          total += track.durationMs;
        }
      }
      durations[playlist.id] = total;
    }
    return durations;
  }

  /// Initializes the Rust runtime, subscribes to playback and platform events,
  /// loads initial library/queue state, and triggers background cache cleanup.
  Future<void> initialize() async {
    _isPowerSaveMode = await _bridge.isPowerSaveMode();
    if (_bridge is MethodChannelPlatformMediaBridge) {
      _isIgnoringBatteryOptimizations =
          await _bridge.isIgnoringBatteryOptimizations();
    }
    _selectedAppIcon = AppIconOption.fromIconKey(await _bridge.getAppIcon());
    final String? dataDir = await _bridge.getAppDataDir();
    final String dbPath = (dataDir != null && dataDir.isNotEmpty)
        ? '$dataDir/flumusic.db'
        : 'flumusic.db';

    await _gateway.initRuntime(dbPath: dbPath);
    unawaited(loadEqState());

    if (_gateway is RustFlumusicGateway) {
      final RustFlumusicGateway rustGateway = _gateway;
      try {
        _appPreferences = await rustGateway.getAppPreferences();
        _autoplayEnabled = _appPreferences.autoplayEnabled;
        _selectedQuality =
            _streamingQualityFromAudioQuality(_appPreferences.audioQualityWifi);
      } catch (error) {
        debugPrint(
          '[Flumusic] getAppPreferences failed: ${sanitizeErrorForLog(error)}',
        );
      }
      try {
        final List<DownloadedTrackInfo> savedDownloads =
            await rustGateway.listDownloadedTracks();
        _downloadsByTrackId
          ..clear()
          ..addEntries(
            savedDownloads.map(
              (DownloadedTrackInfo info) =>
                  MapEntry<TrackId, DownloadedTrackInfo>(info.track.id, info),
            ),
          );
      } catch (error) {
        debugPrint(
          '[Flumusic] listDownloadedTracks failed: ${sanitizeErrorForLog(error)}',
        );
      }
    }

    try {
      _autoplayEnabled = await _gateway.isAutoplayEnabled();
    } catch (error) {
      debugPrint(
        '[Flumusic] isAutoplayEnabled failed: ${sanitizeErrorForLog(error)}',
      );
      _autoplayEnabled = _appPreferences.autoplayEnabled;
    }

    try {
      _lyricsOffsetMs =
          (await _gateway.getLyricsOffsetMs()).clamp(-1500, 1500);
    } catch (error) {
      debugPrint(
        '[Flumusic] getLyricsOffsetMs failed: ${sanitizeErrorForLog(error)}',
      );
      _lyricsOffsetMs = 0;
    }

    try {
      await _lyricsFontService.initialize(
        storageDir:
            (dataDir != null && dataDir.isNotEmpty) ? Directory(dataDir) : null,
      );
    } catch (error) {
      debugPrint(
        '[Flumusic] lyricsFontService.initialize failed: ${sanitizeErrorForLog(error)}',
      );
    }

    try {
      await _visualPreferencesService.initialize(
        storageDir:
            (dataDir != null && dataDir.isNotEmpty) ? Directory(dataDir) : null,
      );
    } catch (error) {
      debugPrint(
        '[Flumusic] visualPreferencesService.initialize failed: ${sanitizeErrorForLog(error)}',
      );
    }
    _syncRustContentLocale();

    _useNativeAudioPlayer = await _audioPlayer.isSupported();

    await _playbackSub?.cancel();
    _playbackSub = null;
    await _nativeAudioSub?.cancel();
    _nativeAudioSub = null;

    if (_useNativeAudioPlayer) {
      _nativeAudioSub = _audioPlayer.events.listen(
        _handleNativeAudioEvent,
        onError: (Object error) {
          debugPrint(
            '[Flumusic] nativeAudioEvents stream error: ${sanitizeErrorForLog(error)}',
          );
        },
      );
    } else {
      _playbackSub = _gateway.subscribePlaybackState().listen(
        _handlePlaybackStateUpdate,
        onError: (Object error) {
          debugPrint(
            '[Flumusic] playbackState stream error: ${sanitizeErrorForLog(error)}',
          );
        },
      );
    }

    await _bridgeEventsSub?.cancel();
    _bridgeEventsSub = _bridge.events.listen(
      _handlePlatformMediaEvent,
      onError: (Object error) {
        debugPrint(
          '[Flumusic] platformMediaEvents stream error: ${sanitizeErrorForLog(error)}',
        );
      },
    );

    try {
      _youtubeAuthStatus = await _gateway.getYouTubeAuthStatus();
    } catch (error) {
      debugPrint(
        '[Flumusic] getYouTubeAuthStatus failed: ${sanitizeErrorForLog(error)}',
      );
    }

    await Future.wait<void>(<Future<void>>[
      refreshLibrary(),
      if (_useNativeAudioPlayer) _refreshQueue() else _refreshPlaybackSnapshot(),
    ]);
    // Preload real Moods & Genres from YouTube Music so Home chips are live on launch.
    unawaited(loadMusicGenres());

    if (_audioPlayer is MethodChannelNativeAudioPlayerBridge) {
      unawaited(
        _audioPlayer.setAudioCacheLimitMb(_appPreferences.audioCacheLimitMb),
      );
    }

    if (_gateway is RustFlumusicGateway && _queue.items.isEmpty) {
      await _restorePersistedQueueSnapshot(_gateway);
    }

    unawaited(refreshStorageStats());
    unawaited(_clearExpiredLyricsInBackground());
    unawaited(refreshHomeFeed());
    if (_appPreferences.smartDownloadEnabled) {
      unawaited(runSmartDownloadMaintenance());
    }

    _isInitialized = true;
    _safeNotify();
  }

  Future<void> _restorePersistedQueueSnapshot(
    RustFlumusicGateway rustGateway,
  ) async {
    try {
      final QueueSnapshot? snapshot = await rustGateway.restoreQueueSnapshot();
      if (_disposed || snapshot == null || snapshot.queue.items.isEmpty) {
        return;
      }
      _queue = snapshot.queue;
      _queueState = FlumusicViewState.active;
      final int? idx = snapshot.queue.currentIndex?.toInt();
      if (idx != null && idx >= 0 && idx < snapshot.queue.items.length) {
        final Track track = snapshot.queue.items[idx];
        final BigInt posMs = snapshot.positionMs;
        _nativeLastKnownPositionMs = posMs.toInt();
        if (_useNativeAudioPlayer) {
          _nativeNeedsReloadOnPlay = true;
          _playbackState = _buildNativePlaybackState(
            status: PlaybackStatus.paused,
            currentTrack: track,
            positionMs: posMs,
            bufferedMs: BigInt.zero,
            durationMs: track.durationMs,
            queueIndex: BigInt.from(idx),
            repeatMode: snapshot.queue.repeatMode,
            shuffleEnabled: snapshot.queue.shuffleEnabled,
          );
          _positionMsNotifier.value = posMs.toInt();
          _updatePaletteForTrack(_withResolvedArtwork(track));
        }
      }
    } catch (error) {
      debugPrint(
        '[Flumusic] restoreQueueSnapshot failed: ${sanitizeErrorForLog(error)}',
      );
    }
  }

  void _persistQueueSnapshotInBackground() {
    if (_disposed || _gateway is! RustFlumusicGateway) return;
    final RustFlumusicGateway rustGateway = _gateway;
    final BigInt posMs = _playbackState.positionMs;
    _lastSavedQueuePositionMs = posMs.toInt();
    _lastQueuePositionPersistAt = DateTime.now();
    unawaited(
      rustGateway
          .saveQueueSnapshot(positionMs: posMs)
          .catchError((Object _) {}),
    );
  }

  void _maybePersistQueuePosition(PlaybackState state, {bool force = false}) {
    if (_disposed ||
        _gateway is! RustFlumusicGateway ||
        state.currentTrack == null) {
      return;
    }
    final int posMs = state.positionMs.toInt();
    final DateTime now = DateTime.now();
    final bool elapsedEnough =
        now.difference(_lastQueuePositionPersistAt).inSeconds >= 5;
    final bool deltaEnough = (posMs - _lastSavedQueuePositionMs).abs() >= 3000;
    if (!force && !(elapsedEnough && deltaEnough)) {
      return;
    }
    _lastSavedQueuePositionMs = posMs;
    _lastQueuePositionPersistAt = now;
    unawaited(
      _gateway
          .updateQueuePositionMs(positionMs: state.positionMs)
          .catchError((Object _) {}),
    );
  }

  Future<void> _clearExpiredLyricsInBackground() async {
    try {
      await _gateway.clearExpiredLyricsCache(
        nowEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
      );
    } catch (error) {
      debugPrint(
        '[Flumusic] clearExpiredLyricsCache failed: ${sanitizeErrorForLog(error)}',
      );
    }
  }

  Future<void> _refreshPlaybackSnapshot() async {
    try {
      final PlaybackState state = await _gateway.currentPlaybackState();
      _handlePlaybackStateUpdate(state);
    } catch (error) {
      debugPrint(
        '[Flumusic] refreshPlaybackSnapshot failed: ${sanitizeErrorForLog(error)}',
      );
    }
    await _refreshQueue();
  }

  static bool _onlyProgressChanged(PlaybackState prev, PlaybackState next) {
    return prev.status == next.status &&
        prev.currentTrack == next.currentTrack &&
        prev.durationMs == next.durationMs &&
        prev.queueIndex == next.queueIndex &&
        prev.repeatMode == next.repeatMode &&
        prev.shuffleEnabled == next.shuffleEnabled &&
        prev.audioFocusDucked == next.audioFocusDucked &&
        prev.outputLatencyMs == next.outputLatencyMs &&
        prev.activeCodec == next.activeCodec &&
        prev.activeQuality == next.activeQuality &&
        prev.lastError == next.lastError;
  }

  void _handlePlaybackStateUpdate(
    PlaybackState state, {
    bool checkAutoplay = true,
  }) {
    final PlaybackState prevState = _playbackState;
    final TrackId? prevTrackId = prevState.currentTrack?.id;
    final PlaybackError? prevError = prevState.lastError;
    _playbackState = state;
    _positionMsNotifier.value = state.positionMs.toInt();

    if (state.lastError != null && state.lastError != prevError) {
      debugPrint(
        '[Flumusic] playback error: ${sanitizeErrorForLog(state.lastError)}',
      );
    }

    final Track? current = state.currentTrack;
    final String? prevArtworkUrl = prevState.currentTrack?.artworkUrl;
    if (current != null) {
      if (current.id != prevTrackId) {
        _playbackDiscontinuity++;
        _anchoredTrackId = null;
        final bool preserveMediaMode = _inMediaModeSwitch ||
            _inQueueTransition ||
            (_pendingMediaModeTrackId != null &&
                _pendingMediaModeTrackId == current.id);
        if (!preserveMediaMode) {
          _activeMediaMode = PlaybackMediaMode.song;
          _videoPreviewThumbnailUrl = null;
          _mediaModeNotice = null;
          _pendingMediaModeTrackId = null;
        } else if (_pendingMediaModeTrackId == current.id) {
          _pendingMediaModeTrackId = null;
        }
        _trackMetadataGeneration++;
        _deferredMetadataTimer?.cancel();
        final int generation = _trackMetadataGeneration;

        // Apply cached lyrics, artwork, and palette synchronously (0 ms).
        if (_lyricsCache.containsKey(current.id)) {
          _applyCachedLyrics(current.id);
        } else {
          _lyricsLines = <LyricsLine>[];
          _lyricsSource = LyricsSource.none;
          _lyricsKind = LyricsKind.none;
          _lyricsErrorMessage = null;
          _lyricsState = FlumusicViewState.empty;
        }
        _updatePaletteForTrack(_withResolvedArtwork(current));

        // Defer uncached network metadata lookups so rapid skipping stays snappy.
        _scheduleDeferredTrackMetadata(current, generation);

        if (checkAutoplay && !_inQueueTransition) {
          unawaited(_refreshQueueThenCheckAutoplay());
        }
      } else if (current.artworkUrl != prevArtworkUrl) {
        _updatePaletteForTrack(_withResolvedArtwork(current));
      }

      if (_anchoredTrackId != current.id &&
          state.durationMs > BigInt.zero &&
          state.positionMs * BigInt.from(100) >=
              state.durationMs * BigInt.from(60)) {
        _anchoredTrackId = current.id;
        unawaited(
          _gateway.recordTrackListenProgress(
            track: current,
            listenedMs: state.positionMs,
          ),
        );
      }
    } else if (prevTrackId != null) {
      _trackMetadataGeneration++;
      _deferredMetadataTimer?.cancel();
      _anchoredTrackId = null;
      if (!_inMediaModeSwitch && _pendingMediaModeTrackId == null) {
        _activeMediaMode = PlaybackMediaMode.song;
        _videoPreviewThumbnailUrl = null;
        _mediaModeNotice = null;
      }
      _lyricsLines = <LyricsLine>[];
      _lyricsSource = LyricsSource.none;
      _lyricsKind = LyricsKind.none;
      _lyricsState = FlumusicViewState.empty;
      _lyricsErrorMessage = null;
      _currentPalette = AlbumPalette.fallback;
      _lastPaletteUrl = null;
    }

    if (current != null) {
      _maybePersistQueuePosition(
        state,
        force: state.status == PlaybackStatus.paused &&
            prevState.status != PlaybackStatus.paused,
      );
    }

    // Isolate high-frequency (<= 10 Hz) positionMs/bufferedMs ticks from full
    // controller rebuilds so only progress indicators and time labels repaint.
    // Always notify when playbackDiscontinuity advances (e.g. same-track seek)
    // or when buffered readiness crosses zero so the lyrics clock updates.
    final bool bufferedReadinessChanged =
        (prevState.bufferedMs > BigInt.zero) != (state.bufferedMs > BigInt.zero);
    if (_onlyProgressChanged(prevState, state) &&
        current?.id == prevTrackId &&
        _playbackDiscontinuity == _lastNotifiedDiscontinuity &&
        !bufferedReadinessChanged) {
      return;
    }

    if (current != null) {
      unawaited(
        _bridge.updatePlaybackProjection(
          state,
          manageAudioFocus: !_useNativeAudioPlayer,
        ),
      );
    }

    final bool trackChanged = current?.id != prevTrackId;
    final bool miniPlayerVisibilityChanged =
        (prevTrackId == null) != (current == null);
    if (trackChanged || miniPlayerVisibilityChanged) {
      _safeNotify();
    } else {
      _notifyPlaybackOnly();
    }
  }

  void _handlePlatformMediaEvent(PlatformMediaEvent event) {
    switch (event) {
      case PlatformPlayEvent():
        unawaited(play());
      case PlatformPauseEvent():
        unawaited(pause());
      case PlatformBecomingNoisyEvent():
      case PlatformFocusLostEvent():
      case PlatformFocusLostTransientEvent():
        if (!_useNativeAudioPlayer) {
          unawaited(pause());
        }
      case PlatformNextEvent():
        unawaited(nextTrack());
      case PlatformPreviousEvent():
        unawaited(previousTrack());
      case PlatformSeekToEvent(:final positionMs):
        unawaited(seekTo(positionMs));
      case PlatformOutputLatencyChangedEvent(:final latencyMs):
        if (!_useNativeAudioPlayer) {
          unawaited(_gateway.updateOutputLatencyMs(latencyMs: latencyMs));
        }
      case PlatformFocusDuckEvent():
      case PlatformFocusGainEvent():
        break;
    }
  }

  static Map<String, String> _headersToMap(List<(String, String)> headers) {
    final Map<String, String> map = <String, String>{};
    for (final (String key, String value) in headers) {
      final String k = key.trim();
      final String v = value.trim();
      if (k.isNotEmpty && v.isNotEmpty) {
        map[k] = v;
      }
    }
    return map;
  }

  PlaybackState _buildNativePlaybackState({
    required PlaybackStatus status,
    required Track? currentTrack,
    required BigInt positionMs,
    required BigInt bufferedMs,
    required BigInt durationMs,
    BigInt? queueIndex,
    RepeatMode? repeatMode,
    bool? shuffleEnabled,
    AudioCodec? activeCodec,
    AudioQuality? activeQuality,
  }) {
    return PlaybackState(
      status: status,
      currentTrack: currentTrack,
      positionMs: positionMs < BigInt.zero ? BigInt.zero : positionMs,
      bufferedMs: bufferedMs < BigInt.zero ? BigInt.zero : bufferedMs,
      durationMs: durationMs < BigInt.zero ? BigInt.zero : durationMs,
      queueIndex: queueIndex ?? _queue.currentIndex,
      repeatMode: repeatMode ?? _playbackState.repeatMode,
      shuffleEnabled: shuffleEnabled ?? _playbackState.shuffleEnabled,
      audioFocusDucked: false,
      outputLatencyMs: _playbackState.outputLatencyMs,
      activeCodec: activeCodec,
      activeQuality: activeQuality,
      lastError: null,
    );
  }

  Future<bool> _nativeResolveAndLoad({
    required Track track,
    required PlaybackMediaMode mode,
    required int startPositionMs,
    List<String> excludeClients = const <String>[],
    bool isRetry = false,
    bool resetPlayerBeforeLoad = false,
    bool autoPlay = true,
    bool checkAutoplay = true,
  }) async {
    final int gen = ++_nativePlaybackGeneration;
    _nextTrackPrefetchTimer?.cancel();
    if (_gateway is RustFlumusicGateway) {
      unawaited(
        _gateway.cancelPendingStreamResolutions().catchError((Object _) => BigInt.zero),
      );
    }
    final int safeStartMs = startPositionMs < 0 ? 0 : startPositionMs;

    if (!isRetry) {
      _nativeErrorRetryCount = 0;
      _nativeExcludedClientsForTrack.clear();
      _nativeHotRecoveryInFlight = false;
      _nativeNeedsReloadOnPlay = false;
      _nativeWasPlayingBeforeError = autoPlay;
      _nativeLastKnownPositionMs = safeStartMs;
      _nativeWinningClient = null;
      _nativeActiveCodec = null;
      _nativeActiveQuality = null;
      _nativeErrorMessage = null;
      _playbackDiscontinuity++;
    }

    final BigInt initialDurationMs =
        isRetry && _playbackState.durationMs > BigInt.zero
            ? _playbackState.durationMs
            : track.durationMs;

    _handlePlaybackStateUpdate(
      _buildNativePlaybackState(
        status: isRetry ? PlaybackStatus.buffering : PlaybackStatus.loading,
        currentTrack: track,
        positionMs: BigInt.from(safeStartMs),
        bufferedMs: BigInt.zero,
        durationMs: initialDurationMs,
        activeCodec: isRetry ? _nativeActiveCodec : null,
        activeQuality: isRetry ? _nativeActiveQuality : null,
      ),
      checkAutoplay: checkAutoplay,
    );

    if (resetPlayerBeforeLoad) {
      _nativeHotRecoveryInFlight = true;
    }

    try {
      if (resetPlayerBeforeLoad) {
        try {
          await _audioPlayer.stop();
        } catch (error) {
          debugPrint(
            '[Flumusic] native stop before reload failed: ${sanitizeErrorForLog(error)}',
          );
        }
        if (_disposed || gen != _nativePlaybackGeneration) {
          return false;
        }
      }

      final ResolvedStreamSource resolved = await _gateway.resolveStreamSource(
        trackId: track.id,
        mode: mode,
        excludeClients: excludeClients,
      );
      if (_disposed || gen != _nativePlaybackGeneration) {
        return false;
      }

      _nativeWinningClient = resolved.winningClient;
      _nativeActiveCodec = resolved.codec;
      _nativeActiveQuality = resolved.quality;
      _nativeErrorMessage = null;

      await _audioPlayer.loadAndPlay(
        url: resolved.url,
        headers: _headersToMap(resolved.headers),
        startPositionMs: safeStartMs,
        metadata: track,
        mimeType: resolved.mimeType,
        ipMode: resolved.ipMode,
        winningClient: resolved.winningClient,
        autoPlay: autoPlay,
      );
      return true;
    } catch (error) {
      if (_disposed || gen != _nativePlaybackGeneration) {
        return false;
      }
      debugPrint(
        '[Flumusic] native resolve/load failed: ${sanitizeErrorForLog(error)}',
      );
      _nativeErrorMessage = isRetry
          ? formatPlaybackErrorKind(PlaybackErrorKind.streamExpired)
          : formatPlaybackError(
              error,
              fallback: formatPlaybackErrorKind(
                PlaybackErrorKind.sourceResolutionFailed,
              ),
            );
      _handlePlaybackStateUpdate(
        _buildNativePlaybackState(
          status: PlaybackStatus.error,
          currentTrack: track,
          positionMs: BigInt.from(safeStartMs),
          bufferedMs: BigInt.zero,
          durationMs: initialDurationMs,
          activeCodec: _nativeActiveCodec,
          activeQuality: _nativeActiveQuality,
        ),
        checkAutoplay: false,
      );
      return false;
    } finally {
      if (resetPlayerBeforeLoad && gen == _nativePlaybackGeneration) {
        _nativeHotRecoveryInFlight = false;
      }
    }
  }

  static bool _isRecoverableNativeStreamError(NativeAudioPlayerEvent event) {
    if (event.status != PlaybackStatus.error) {
      return false;
    }
    if (event.isRecoverableSourceError) {
      return true;
    }
    final int? httpCode = event.httpStatusCode;
    if (httpCode != null &&
        (httpCode == 400 ||
            httpCode == 403 ||
            httpCode == 404 ||
            httpCode == 408 ||
            httpCode == 410 ||
            httpCode == 429 ||
            (httpCode >= 500 && httpCode <= 599))) {
      return true;
    }
    final String? code = event.errorCode?.toUpperCase();
    if (code != null &&
        (code.startsWith('ERROR_CODE_IO_') ||
            code.startsWith('ERROR_CODE_PARSING_') ||
            code.startsWith('ERROR_CODE_DECODER_') ||
            code.startsWith('ERROR_CODE_AUDIO_TRACK_') ||
            code == 'ERROR_CODE_TIMEOUT' ||
            code == 'ERROR_CODE_UNSPECIFIED' ||
            code == 'ERROR_CODE_REMOTE_ERROR')) {
      return true;
    }
    final String? msg = event.errorMessage?.toUpperCase();
    if (msg != null &&
        (msg.contains('HTTP 400') ||
            msg.contains('HTTP 403') ||
            msg.contains('HTTP 410') ||
            msg.contains('ERROR_CODE_IO_') ||
            msg.contains('ERROR_CODE_PARSING_') ||
            msg.contains('ERROR_CODE_DECODER_') ||
            msg.contains('ERROR_CODE_AUDIO_TRACK_') ||
            msg.contains('AUDIO PLAYBACK ERROR'))) {
      return true;
    }
    return false;
  }

  void _recordExcludedClientForError(NativeAudioPlayerEvent event) {
    final int? httpCode = event.httpStatusCode;
    final String? winning = _nativeWinningClient;
    if ((httpCode == 400 || httpCode == 403 || httpCode == 410) &&
        winning != null &&
        !_nativeExcludedClientsForTrack.contains(winning)) {
      _nativeExcludedClientsForTrack.add(winning);
    }
  }

  int _resolveNativeResumePositionMs(NativeAudioPlayerEvent? event) {
    if (event != null && event.positionMs > 0) {
      return event.positionMs;
    }
    if (_nativeLastKnownPositionMs > 0) {
      return _nativeLastKnownPositionMs;
    }
    return _playbackState.positionMs.toInt();
  }

  Future<bool> _recoverNativePlaybackHot({
    required Track track,
    required NativeAudioPlayerEvent triggerEvent,
    required int resumePosMs,
    required bool shouldResumePlaying,
  }) async {
    if (_disposed || _nativeHotRecoveryInFlight) {
      return false;
    }
    if (_nativeErrorRetryCount >= kMaxNativeErrorRetries) {
      return false;
    }

    _nativeHotRecoveryInFlight = true;
    _nativeNeedsReloadOnPlay = false;
    _recordExcludedClientForError(triggerEvent);

    final int gen = ++_nativePlaybackGeneration;
    final int safeResumePosMs = resumePosMs < 0 ? 0 : resumePosMs;
    final BigInt initialDurationMs = _playbackState.durationMs > BigInt.zero
        ? _playbackState.durationMs
        : track.durationMs;

    _handlePlaybackStateUpdate(
      _buildNativePlaybackState(
        status: PlaybackStatus.buffering,
        currentTrack: track,
        positionMs: BigInt.from(safeResumePosMs),
        bufferedMs: BigInt.zero,
        durationMs: initialDurationMs,
        activeCodec: _nativeActiveCodec,
        activeQuality: _nativeActiveQuality,
      ),
      checkAutoplay: false,
    );

    Object? lastFailure;
    try {
      while (_nativeErrorRetryCount < kMaxNativeErrorRetries) {
        _nativeErrorRetryCount++;
        final int attempt = _nativeErrorRetryCount;

        try {
          await _audioPlayer.stop();
        } catch (error) {
          debugPrint(
            '[Flumusic] native hot recovery stop() failed (attempt $attempt): '
            '${sanitizeErrorForLog(error)}',
          );
        }

        if (_disposed || gen != _nativePlaybackGeneration) {
          return false;
        }

        if (_nativeRetryBaseDelay > Duration.zero) {
          await Future<void>.delayed(_nativeRetryBaseDelay * attempt);
        }

        if (_disposed || gen != _nativePlaybackGeneration) {
          return false;
        }

        try {
          final ResolvedStreamSource resolved =
              await _gateway.resolveStreamSource(
            trackId: track.id,
            mode: _activeMediaMode,
            excludeClients:
                List<String>.unmodifiable(_nativeExcludedClientsForTrack),
          );
          if (_disposed || gen != _nativePlaybackGeneration) {
            return false;
          }

          _nativeWinningClient = resolved.winningClient;
          _nativeActiveCodec = resolved.codec;
          _nativeActiveQuality = resolved.quality;
          _nativeErrorMessage = null;

          await _audioPlayer.loadAndPlay(
            url: resolved.url,
            headers: _headersToMap(resolved.headers),
            startPositionMs: safeResumePosMs,
            metadata: track,
            mimeType: resolved.mimeType,
            ipMode: resolved.ipMode,
            winningClient: resolved.winningClient,
            autoPlay: shouldResumePlaying,
          );
          return true;
        } catch (error) {
          lastFailure = error;
          debugPrint(
            '[Flumusic] native hot recovery attempt $attempt/$kMaxNativeErrorRetries '
            'failed: ${sanitizeErrorForLog(error)}',
          );
          if (_disposed || gen != _nativePlaybackGeneration) {
            return false;
          }
        }
      }

      if (_disposed || gen != _nativePlaybackGeneration) {
        return false;
      }

      _nativeErrorMessage = (triggerEvent.httpStatusCode == 403 ||
              triggerEvent.httpStatusCode == 410)
          ? formatPlaybackErrorKind(PlaybackErrorKind.streamExpired)
          : (lastFailure != null
              ? formatPlaybackError(
                  lastFailure,
                  fallback: triggerEvent.errorMessage ??
                      defaultPlaybackErrorMessage,
                )
              : (triggerEvent.errorMessage ?? defaultPlaybackErrorMessage));

      _handlePlaybackStateUpdate(
        _buildNativePlaybackState(
          status: PlaybackStatus.error,
          currentTrack: track,
          positionMs: BigInt.from(safeResumePosMs),
          bufferedMs: BigInt.zero,
          durationMs: initialDurationMs,
          activeCodec: _nativeActiveCodec,
          activeQuality: _nativeActiveQuality,
        ),
        checkAutoplay: false,
      );
      return false;
    } finally {
      if (gen == _nativePlaybackGeneration) {
        _nativeHotRecoveryInFlight = false;
      }
    }
  }

  void _handleNativeAudioEvent(NativeAudioPlayerEvent event) {
    if (_disposed) return;

    if (_nativeHotRecoveryInFlight && event.status == PlaybackStatus.idle) {
      return;
    }

    final Track? currentTrack = _playbackState.currentTrack;
    final PlaybackStatus prevStatus = _playbackState.status;

    if (event.positionMs > 0) {
      _nativeLastKnownPositionMs = event.positionMs;
    }

    if (event.status == PlaybackStatus.playing ||
        event.status == PlaybackStatus.loading ||
        event.status == PlaybackStatus.buffering) {
      _nativeWasPlayingBeforeError = true;
    } else if (event.status == PlaybackStatus.paused) {
      _nativeWasPlayingBeforeError = false;
    }

    if (event.status == PlaybackStatus.error &&
        _isRecoverableNativeStreamError(event) &&
        !_nativeHotRecoveryInFlight &&
        _nativeErrorRetryCount < kMaxNativeErrorRetries &&
        currentTrack != null) {
      final int resumePosMs = _resolveNativeResumePositionMs(event);
      final bool shouldResumePlaying = _nativeWasPlayingBeforeError ||
          prevStatus == PlaybackStatus.playing ||
          prevStatus == PlaybackStatus.loading ||
          prevStatus == PlaybackStatus.buffering;
      unawaited(
        _recoverNativePlaybackHot(
          track: currentTrack,
          triggerEvent: event,
          resumePosMs: resumePosMs,
          shouldResumePlaying: shouldResumePlaying,
        ),
      );
      return;
    }

    if (event.status == PlaybackStatus.error) {
      _nativeErrorMessage =
          (event.httpStatusCode == 403 || event.httpStatusCode == 410)
              ? formatPlaybackErrorKind(PlaybackErrorKind.streamExpired)
              : (event.errorMessage ?? defaultPlaybackErrorMessage);
    } else if (event.status == PlaybackStatus.playing) {
      _nativeErrorMessage = null;
      _nativeErrorRetryCount = 0;
      _nativeExcludedClientsForTrack.clear();
      _nativeNeedsReloadOnPlay = false;
      _scheduleNextTrackPrefetch();
    }

    final BigInt effectiveDurationMs = event.durationMs > 0
        ? BigInt.from(event.durationMs)
        : (_playbackState.durationMs > BigInt.zero
            ? _playbackState.durationMs
            : (currentTrack?.durationMs ?? BigInt.zero));

    final int effectivePositionMs = event.status == PlaybackStatus.error &&
            event.positionMs == 0 &&
            _nativeLastKnownPositionMs > 0
        ? _nativeLastKnownPositionMs
        : event.positionMs;

    final PlaybackState nextState = _buildNativePlaybackState(
      status: event.status,
      currentTrack: currentTrack,
      positionMs: BigInt.from(effectivePositionMs),
      bufferedMs: BigInt.from(event.bufferedMs),
      durationMs: effectiveDurationMs,
      activeCodec: _nativeActiveCodec,
      activeQuality: _nativeActiveQuality,
    );

    _handlePlaybackStateUpdate(nextState, checkAutoplay: false);

    if (event.status == PlaybackStatus.ended &&
        prevStatus != PlaybackStatus.ended &&
        currentTrack != null) {
      if (_sleepTimerEndOfTrack) {
        _clearSleepTimerState(cancelNativeFade: true);
        _safeNotify();
        unawaited(pause());
      } else if (_playbackState.repeatMode == RepeatMode.one) {
        unawaited(_restartCurrentTrackNative());
      } else {
        unawaited(_autoAdvanceAfterEnded());
      }
    }
  }

  /// Reconciles Flutter playback state with the native Media3/ExoPlayer bridge
  /// when the app returns to the foreground (`AppLifecycleState.resumed`).
  ///
  /// If the native bridge lost its loaded media or hit a recoverable/expired-URL
  /// error while backgrounded, runs hot recovery when playback was active, or
  /// marks the track for clean re-resolution on the next `play()` when paused.
  Future<void> onAppResumed() async {
    if (_disposed) {
      return;
    }
    // Recover any search interrupted while the app was backgrounded so Search
    // never stays stuck on a loading skeleton after returning.
    final String activeSearch = _searchQuery.trim();
    if (_searchState == FlumusicViewState.loading &&
        activeSearch.isNotEmpty &&
        (_searchDebounceTimer == null || !_searchDebounceTimer!.isActive)) {
      unawaited(_executeSearch(activeSearch));
    }
    if (!_useNativeAudioPlayer) {
      return;
    }
    final Track? currentTrack = _playbackState.currentTrack;
    if (currentTrack == null) {
      return;
    }

    final NativeAudioPlayerEvent? nativeState = await _audioPlayer.getState();
    if (_disposed ||
        nativeState == null ||
        _playbackState.currentTrack?.id != currentTrack.id) {
      return;
    }

    final bool lostMedia = nativeState.hasLoadedMedia == false ||
        nativeState.status == PlaybackStatus.idle;
    final bool recoverableError = _isRecoverableNativeStreamError(nativeState);
    final bool wasActive =
        _playbackState.status == PlaybackStatus.playing ||
            _playbackState.status == PlaybackStatus.buffering ||
            _playbackState.status == PlaybackStatus.loading;

    if (lostMedia || recoverableError) {
      final int resumePosMs = _resolveNativeResumePositionMs(nativeState);
      if (wasActive &&
          !_nativeHotRecoveryInFlight &&
          _nativeErrorRetryCount < kMaxNativeErrorRetries) {
        await _recoverNativePlaybackHot(
          track: currentTrack,
          triggerEvent: nativeState,
          resumePosMs: resumePosMs,
          shouldResumePlaying: true,
        );
        return;
      }
      if (lostMedia) {
        _nativeNeedsReloadOnPlay = true;
        if (_playbackState.status == PlaybackStatus.playing ||
            _playbackState.status == PlaybackStatus.buffering ||
            _playbackState.status == PlaybackStatus.loading) {
          _handlePlaybackStateUpdate(
            _buildNativePlaybackState(
              status: PlaybackStatus.paused,
              currentTrack: currentTrack,
              positionMs: BigInt.from(resumePosMs),
              bufferedMs: BigInt.zero,
              durationMs: _playbackState.durationMs > BigInt.zero
                  ? _playbackState.durationMs
                  : currentTrack.durationMs,
              activeCodec: _nativeActiveCodec,
              activeQuality: _nativeActiveQuality,
            ),
            checkAutoplay: false,
          );
        }
        return;
      }
      if (_playbackState.status == PlaybackStatus.paused) {
        _nativeNeedsReloadOnPlay = true;
        return;
      }
      _handleNativeAudioEvent(nativeState);
      return;
    }

    _nativeNeedsReloadOnPlay = false;
    if (nativeState.status != _playbackState.status ||
        (nativeState.positionMs - _playbackState.positionMs.toInt()).abs() >
            1000) {
      _handleNativeAudioEvent(nativeState);
    }
  }

  Future<void> _restartCurrentTrackNative() async {
    await seekTo(BigInt.zero);
    await _audioPlayer.play();
  }

  Future<void> _autoAdvanceAfterEnded() async {
    final int? targetIndex = _computeAdjacentQueueIndex(1);
    if (targetIndex != null) {
      await nextTrack();
    } else {
      unawaited(_maybePreloadAutoplay());
    }
  }

  void _scheduleNextTrackPrefetch() {
    if (_disposed ||
        !_useNativeAudioPlayer ||
        _playbackState.repeatMode == RepeatMode.one ||
        _gateway is! RustFlumusicGateway) {
      return;
    }
    final int? nextIdx = _computeAdjacentQueueIndex(1);
    if (nextIdx == null || nextIdx < 0 || nextIdx >= _queue.items.length) {
      return;
    }
    final Track nextTrack = _queue.items[nextIdx];
    if (_lastPrefetchedNextTrackId == nextTrack.id ||
        _playbackState.currentTrack?.id == nextTrack.id) {
      return;
    }
    final RustFlumusicGateway rustGateway = _gateway;
    final int generation = _nativePlaybackGeneration;
    _nextTrackPrefetchTimer?.cancel();
    _nextTrackPrefetchTimer = Timer(const Duration(milliseconds: 2200), () {
      if (_disposed ||
          generation != _nativePlaybackGeneration ||
          _playbackState.status != PlaybackStatus.playing ||
          _playbackState.repeatMode == RepeatMode.one) {
        return;
      }
      _lastPrefetchedNextTrackId = nextTrack.id;
      unawaited(
        rustGateway
            .prefetchStreamSource(trackId: nextTrack.id)
            .catchError((Object _) => false),
      );
    });
  }

  int? _computeAdjacentQueueIndex(int delta) {
    final int length = _queue.items.length;
    if (length == 0) return null;

    final int currentIdx = (_queue.currentIndex?.toInt() ?? 0).clamp(0, length - 1);
    final bool useShuffle = _playbackState.shuffleEnabled &&
        _queue.shuffleOrder.length == length;

    if (useShuffle) {
      int orderPos = 0;
      for (int i = 0; i < length; i++) {
        if (_queue.shuffleOrder[i].toInt() == currentIdx) {
          orderPos = i;
          break;
        }
      }
      final int nextOrderPos = orderPos + delta;
      if (nextOrderPos >= 0 && nextOrderPos < length) {
        return _queue.shuffleOrder[nextOrderPos].toInt();
      }
      if (_playbackState.repeatMode == RepeatMode.all) {
        final int wrappedPos = delta > 0 ? 0 : length - 1;
        return _queue.shuffleOrder[wrappedPos].toInt();
      }
      return null;
    }

    final int candidate = currentIdx + delta;
    if (candidate >= 0 && candidate < length) {
      return candidate;
    }
    if (_playbackState.repeatMode == RepeatMode.all) {
      return delta > 0 ? 0 : length - 1;
    }
    return null;
  }

  Future<void> _nativeSelectQueueIndex(
    int targetIndex, {
    required PlaybackMediaMode mode,
    required String? videoThumbnailUrl,
  }) async {
    if (targetIndex < 0 || targetIndex >= _queue.items.length) return;
    final AudioQueue updatedQueue = AudioQueue(
      items: _queue.items,
      currentIndex: BigInt.from(targetIndex),
      repeatMode: _queue.repeatMode,
      shuffleEnabled: _queue.shuffleEnabled,
      shuffleOrder: _queue.shuffleOrder,
    );
    _queue = updatedQueue;
    _queueState =
        _queue.items.isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;

    final Track track = _queue.items[targetIndex];
    _activeMediaMode = mode;
    _videoPreviewThumbnailUrl =
        mode == PlaybackMediaMode.video ? videoThumbnailUrl : null;
    _mediaModeNotice = null;

    // Sync queue to Rust concurrently without blocking frame-0 optimistic UI or stream resolution.
    final Future<void> queueSync = _gateway.loadQueue(queue: updatedQueue).then(
      (_) {},
      onError: (Object error) {
        debugPrint(
          '[Flumusic] loadQueue sync failed: ${sanitizeErrorForLog(error)}',
        );
      },
    );

    final bool ok = await _nativeResolveAndLoad(
      track: track,
      mode: mode,
      startPositionMs: 0,
      checkAutoplay: false,
    );
    await queueSync;
    if (ok) {
      await _gateway.recordPlay(
        track: track,
        playedAtEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
      );
      _persistQueueSnapshotInBackground();
      await _refreshHistory();
      _safeNotify();
    }
  }

  /// Refreshes favorites, playlists, recent history, and queue state.
  Future<void> refreshLibrary() async {
    try {
      final List<Track> favs = await _gateway.listFavorites();
      final List<Playlist> lists = await _gateway.listPlaylists();
      final List<Track> history = await _gateway.listRecentHistory(limit: 30);

      _favorites = favs;
      _favoriteIds = favs.map((Track t) => t.id).toSet();
      _playlists = lists;
      _recentHistory = deduplicateRecentTracks(history);

      _libraryErrorMessage = null;
      _homeErrorMessage = null;

      _libraryState = (_favorites.isEmpty && _playlists.isEmpty)
          ? FlumusicViewState.empty
          : FlumusicViewState.active;
      // Home always stays active for new/anonymous users so regional trending,
      // mood chips, and recommended collections are immediately available.
      _homeState = FlumusicViewState.active;
    } catch (error) {
      final String formatted = formatLibraryError(error);
      debugPrint(
        '[Flumusic] refreshLibrary failed: ${sanitizeErrorForLog(error)}',
      );
      _libraryErrorMessage = formatted;
      _homeErrorMessage = formatted;
      _libraryState = FlumusicViewState.error;
      _homeState = FlumusicViewState.error;
    }

    await _refreshQueue();
    _safeNotify();
  }

  static bool _hasHomeFeedContent(HomeFeed? feed) {
    if (feed == null) return false;
    return feed.basedOnTracks.isNotEmpty ||
        feed.trendingTracks.isNotEmpty ||
        feed.recommendedCollections.isNotEmpty ||
        feed.userPlaylists.isNotEmpty;
  }

  String _detectRegionCountryCode() {
    final String preferred = _visualPreferencesService.countryCode;
    if (preferred.length == 2) {
      return preferred;
    }
    try {
      final String? code = PlatformDispatcher.instance.locale.countryCode;
      if (code != null && code.trim().length == 2) {
        return code.trim().toUpperCase();
      }
    } catch (_) {}
    return kDefaultRecommendationCountryCode;
  }

  /// Loads YouTube Music Home recommendations in the background with silent
  /// offline/error handling so `Recently Played` is never blocked.
  Future<void> refreshHomeFeed({
    String? countryCode,
    bool forceRefresh = false,
  }) async {
    if (_disposed) return;
    final int gen = ++_homeFeedGeneration;
    _isLoadingHomeFeed = true;
    bool changed = false;
    try {
      final String region =
          (countryCode != null && countryCode.trim().length == 2)
              ? countryCode.trim().toUpperCase()
              : _detectRegionCountryCode();
      final HomeFeed feed = await _gateway.fetchHomeFeed(
        countryCode: region,
        forceRefresh: forceRefresh,
      );
      if (_disposed || gen != _homeFeedGeneration) {
        return;
      }
      final bool hadContent = _hasHomeFeedContent(_homeFeed);
      final bool hasContent = _hasHomeFeedContent(feed);
      if (_homeFeed != feed && (hadContent || hasContent)) {
        _homeFeed = feed;
        changed = true;
      }
      if (hasContent && _homeState == FlumusicViewState.empty) {
        _homeState = FlumusicViewState.active;
        _homeErrorMessage = null;
        changed = true;
      }
    } catch (error) {
      debugPrint(
        '[Flumusic] refreshHomeFeed failed silently: ${sanitizeErrorForLog(error)}',
      );
    } finally {
      if (!_disposed && gen == _homeFeedGeneration) {
        _isLoadingHomeFeed = false;
        if (changed) {
          _safeNotify();
        }
      }
    }
  }

  /// Validates and stores optional YouTube Music session cookies without
  /// logging raw credentials, then refreshes personalized Home sections.
  Future<YouTubeAuthStatus> saveYouTubeAuthCookies(String rawCookies) async {
    _isUpdatingYouTubeAuth = true;
    _safeNotify();
    try {
      final YouTubeAuthStatus status =
          await _gateway.setYouTubeAuthCookies(rawCookies: rawCookies);
      _youtubeAuthStatus = status;
      _searchCache.clear();
      unawaited(refreshHomeFeed(forceRefresh: true));
      return status;
    } finally {
      _isUpdatingYouTubeAuth = false;
      _safeNotify();
    }
  }

  /// Clears stored YouTube Music session cookies and immediately returns to
  /// anonymous mode without restarting the app.
  Future<YouTubeAuthStatus> clearYouTubeAuthCookies() async {
    _isUpdatingYouTubeAuth = true;
    _safeNotify();
    try {
      final YouTubeAuthStatus status = await _gateway.clearYouTubeAuthCookies();
      _youtubeAuthStatus = status;
      _searchCache.clear();
      unawaited(refreshHomeFeed(forceRefresh: true));
      return status;
    } finally {
      _isUpdatingYouTubeAuth = false;
      _safeNotify();
    }
  }

  Future<void> _refreshQueue() async {
    try {
      _queue = await _gateway.currentQueue();
      _queueState = _queue.items.isEmpty
          ? FlumusicViewState.empty
          : FlumusicViewState.active;
    } catch (error) {
      debugPrint(
        '[Flumusic] refreshQueue failed: ${sanitizeErrorForLog(error)}',
      );
      _queueState = FlumusicViewState.empty;
    }
  }

  Future<void> _refreshHistory() async {
    try {
      _recentHistory = deduplicateRecentTracks(
        await _gateway.listRecentHistory(limit: 30),
      );
      if (_recentHistory.isNotEmpty || _favorites.isNotEmpty || _playlists.isNotEmpty) {
        _homeState = FlumusicViewState.active;
        _homeErrorMessage = null;
      }
    } catch (error) {
      debugPrint(
        '[Flumusic] refreshHistory failed: ${sanitizeErrorForLog(error)}',
      );
    }
  }

  static String? _resolveVideoThumbnailUrl(Track video) {
    final String? raw = video.artworkUrl?.trim();
    if (raw != null && raw.isNotEmpty) {
      return raw;
    }
    final String id = video.id.externalId.trim();
    if (id.isNotEmpty) {
      return 'https://i.ytimg.com/vi/$id/hqdefault.jpg';
    }
    return null;
  }

  Future<void> playTrack(Track track) => _playTrackWithMode(
        track,
        mode: PlaybackMediaMode.song,
        videoThumbnailUrl: null,
      );

  Future<void> playVideoTrack(Track video) => _playTrackWithMode(
        video,
        mode: PlaybackMediaMode.video,
        videoThumbnailUrl: _resolveVideoThumbnailUrl(video),
      );

  Future<void> _playTrackWithMode(
    Track track, {
    required PlaybackMediaMode mode,
    required String? videoThumbnailUrl,
  }) async {
    _inQueueTransition = true;
    _inMediaModeSwitch = true;
    _pendingMediaModeTrackId = track.id;
    _activeMediaMode = mode;
    _videoPreviewThumbnailUrl =
        mode == PlaybackMediaMode.video ? videoThumbnailUrl : null;
    _mediaModeNotice = null;
    try {
      if (_useNativeAudioPlayer) {
        final AudioQueue optimisticQueue = AudioQueue(
          items: <Track>[track],
          currentIndex: BigInt.zero,
          repeatMode: _queue.repeatMode,
          shuffleEnabled: _queue.shuffleEnabled,
          shuffleOrder: Uint64List(0),
        );
        _queue = optimisticQueue;
        _queueState = FlumusicViewState.active;
        _activeMediaMode = mode;
        _videoPreviewThumbnailUrl =
            mode == PlaybackMediaMode.video ? videoThumbnailUrl : null;

        // Start FFI queue sync and stream resolution concurrently; frame-0 optimistic
        // loading state is painted synchronously inside _nativeResolveAndLoad.
        final Future<AudioQueue> queueSyncFuture = _gateway.selectQueueTracks(
          tracks: <Track>[track],
          startIndex: 0,
        );
        final Future<bool> resolveFuture = _nativeResolveAndLoad(
          track: track,
          mode: mode,
          startPositionMs: 0,
          checkAutoplay: false,
        );
        final AudioQueue syncedQueue = await queueSyncFuture;
        if (!_disposed && _playbackState.currentTrack?.id == track.id) {
          _queue = syncedQueue;
          _queueState = _queue.items.isEmpty
              ? FlumusicViewState.empty
              : FlumusicViewState.active;
        }
        final bool ok = await resolveFuture;
        if (ok) {
          await _gateway.recordPlay(
            track: track,
            playedAtEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
          );
          _persistQueueSnapshotInBackground();
          await _refreshHistory();
          _safeNotify();
        }
      } else {
        final PlaybackState state = await _gateway.playTrack(track: track);
        _playbackDiscontinuity++;
        _activeMediaMode = mode;
        _videoPreviewThumbnailUrl =
            mode == PlaybackMediaMode.video ? videoThumbnailUrl : null;
        _handlePlaybackStateUpdate(state, checkAutoplay: false);
        await _gateway.recordPlay(
          track: track,
          playedAtEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
        );
        await Future.wait<void>(<Future<void>>[
          _refreshQueue(),
          _refreshHistory(),
        ]);
        _persistQueueSnapshotInBackground();
        _safeNotify();
      }
    } catch (_) {
      if (_pendingMediaModeTrackId == track.id) {
        _pendingMediaModeTrackId = null;
      }
      rethrow;
    } finally {
      _inMediaModeSwitch = false;
      _inQueueTransition = false;
    }
    unawaited(_maybePreloadAutoplay());
  }

  Future<void> playTracks(List<Track> tracks, {int startIndex = 0}) async {
    if (tracks.isEmpty) return;
    final int clampedIndex = startIndex.clamp(0, tracks.length - 1);
    final Track selectedTrack = tracks[clampedIndex];
    _inQueueTransition = true;
    _pendingMediaModeTrackId = selectedTrack.id;
    _activeMediaMode = PlaybackMediaMode.song;
    _videoPreviewThumbnailUrl = null;
    _mediaModeNotice = null;
    try {
      if (_useNativeAudioPlayer) {
        final AudioQueue optimisticQueue = AudioQueue(
          items: List<Track>.unmodifiable(tracks),
          currentIndex: BigInt.from(clampedIndex),
          repeatMode: _queue.repeatMode,
          shuffleEnabled: _queue.shuffleEnabled,
          shuffleOrder: Uint64List(0),
        );
        _queue = optimisticQueue;
        _queueState = FlumusicViewState.active;

        final Future<AudioQueue> queueSyncFuture = _gateway.selectQueueTracks(
          tracks: tracks,
          startIndex: clampedIndex,
        );
        final Future<bool> resolveFuture = _nativeResolveAndLoad(
          track: selectedTrack,
          mode: PlaybackMediaMode.song,
          startPositionMs: 0,
          checkAutoplay: false,
        );
        final AudioQueue syncedQueue = await queueSyncFuture;
        if (!_disposed && _playbackState.currentTrack?.id == selectedTrack.id) {
          _queue = syncedQueue;
          _queueState = _queue.items.isEmpty
              ? FlumusicViewState.empty
              : FlumusicViewState.active;
        }
        final bool ok = await resolveFuture;
        if (ok) {
          await _gateway.recordPlay(
            track: selectedTrack,
            playedAtEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
          );
          _persistQueueSnapshotInBackground();
          await _refreshHistory();
          _safeNotify();
        }
      } else {
        final PlaybackState state = await _gateway.playTracks(
          tracks: tracks,
          startIndex: clampedIndex,
        );
        _playbackDiscontinuity++;
        _handlePlaybackStateUpdate(state, checkAutoplay: false);
        await _gateway.recordPlay(
          track: tracks[clampedIndex],
          playedAtEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
        );
        await Future.wait<void>(<Future<void>>[
          _refreshQueue(),
          _refreshHistory(),
        ]);
        _persistQueueSnapshotInBackground();
        _safeNotify();
      }
    } finally {
      _inQueueTransition = false;
    }
    unawaited(_maybePreloadAutoplay());
  }

  Future<void> playTracksShuffled(List<Track> tracks) async {
    if (tracks.isEmpty) return;
    final List<Track> shuffled = List<Track>.from(tracks)..shuffle(Random());
    await playTracks(shuffled, startIndex: 0);
    if (!_playbackState.shuffleEnabled) {
      if (_useNativeAudioPlayer) {
        await toggleShuffle();
      } else {
        final PlaybackState state = await _gateway.setShuffle(enabled: true);
        _handlePlaybackStateUpdate(state, checkAutoplay: false);
        await _refreshQueue();
        _safeNotify();
      }
    }
  }

  static String _counterpartCacheKey(TrackId id, PlaybackMediaMode mode) =>
      '${id.provider.name}:${id.externalId}:${mode.name}';

  Future<bool> switchMediaMode(PlaybackMediaMode targetMode) async {
    if (_activeMediaMode == targetMode) {
      return true;
    }
    final Track? current = _playbackState.currentTrack;
    if (current == null) {
      return true;
    }
    if (_isSwitchingMediaMode) {
      return false;
    }

    final PlaybackMediaMode previousMode = _activeMediaMode;
    final String? previousVideoThumb = _videoPreviewThumbnailUrl;
    final String cacheKey = _counterpartCacheKey(current.id, targetMode);

    _isSwitchingMediaMode = true;
    _mediaModeNotice = null;
    _safeNotify();

    TrackCounterpart? counterpart = _counterpartsByKey[cacheKey];
    if (counterpart == null) {
      try {
        counterpart = await _gateway.resolveTrackCounterpart(
          track: current,
          targetMode: targetMode,
        );
      } catch (error) {
        debugPrint(
          '[Flumusic] resolveTrackCounterpart failed: ${sanitizeErrorForLog(error)}',
        );
        counterpart = null;
      }
    }

    if (_disposed || _playbackState.currentTrack?.id != current.id) {
      _isSwitchingMediaMode = false;
      _safeNotify();
      return false;
    }

    if (counterpart == null) {
      _mediaModeNotice = targetMode == PlaybackMediaMode.video
          ? 'No hay versión de video verificada para esta pista'
          : 'No hay versión de canción verificada para esta pista';
      _isSwitchingMediaMode = false;
      _safeNotify();
      return false;
    }

    _counterpartsByKey[cacheKey] = counterpart;
    _counterpartsByKey[_counterpartCacheKey(counterpart.track.id, previousMode)] =
        TrackCounterpart(
      mode: previousMode,
      track: current,
      videoThumbnailUrl:
          previousMode == PlaybackMediaMode.video ? previousVideoThumb : null,
    );

    final BigInt savedPositionMs = _playbackState.positionMs;
    _inMediaModeSwitch = true;
    _inQueueTransition = true;
    _pendingMediaModeTrackId = counterpart.track.id;
    try {
      if (_useNativeAudioPlayer) {
        final int gen = ++_nativePlaybackGeneration;
        final ResolvedStreamSource resolved =
            await _gateway.resolveStreamSource(
          trackId: counterpart.track.id,
          mode: targetMode,
        );
        if (_disposed || gen != _nativePlaybackGeneration) {
          return false;
        }

        final List<Track> updatedItems = List<Track>.from(_queue.items);
        final int? rawIdx = _queue.currentIndex?.toInt();
        final BigInt? newCurrentIndex;
        if (rawIdx != null && rawIdx >= 0 && rawIdx < updatedItems.length) {
          updatedItems[rawIdx] = counterpart.track;
          newCurrentIndex = BigInt.from(rawIdx);
        } else {
          updatedItems
            ..clear()
            ..add(counterpart.track);
          newCurrentIndex = BigInt.zero;
        }
        final AudioQueue updatedQueue = AudioQueue(
          items: updatedItems,
          currentIndex: newCurrentIndex,
          repeatMode: _queue.repeatMode,
          shuffleEnabled: _queue.shuffleEnabled,
          shuffleOrder: _queue.shuffleOrder,
        );
        _queue = updatedQueue;
        _queueState = _queue.items.isEmpty
            ? FlumusicViewState.empty
            : FlumusicViewState.active;
        try {
          await _gateway.loadQueue(queue: updatedQueue);
        } catch (error) {
          debugPrint(
            '[Flumusic] switchMediaMode loadQueue sync failed: ${sanitizeErrorForLog(error)}',
          );
        }

        _nativeWinningClient = resolved.winningClient;
        _nativeErrorRetryCount = 0;
        _nativeExcludedClientsForTrack.clear();
        _nativeHotRecoveryInFlight = false;
        _nativeNeedsReloadOnPlay = false;
        _nativeActiveCodec = resolved.codec;
        _nativeActiveQuality = resolved.quality;
        _nativeErrorMessage = null;

        _playbackDiscontinuity++;
        _activeMediaMode = targetMode;
        _videoPreviewThumbnailUrl = targetMode == PlaybackMediaMode.video
            ? (counterpart.videoThumbnailUrl ??
                _resolveVideoThumbnailUrl(counterpart.track))
            : null;
        _mediaModeNotice = null;

        final BigInt nextDuration = resolved.durationMs > BigInt.zero
            ? resolved.durationMs
            : counterpart.track.durationMs;
        _handlePlaybackStateUpdate(
          _buildNativePlaybackState(
            status: PlaybackStatus.loading,
            currentTrack: counterpart.track,
            positionMs: savedPositionMs,
            bufferedMs: BigInt.zero,
            durationMs: nextDuration,
            queueIndex: newCurrentIndex,
            activeCodec: _nativeActiveCodec,
            activeQuality: _nativeActiveQuality,
          ),
          checkAutoplay: false,
        );

        await _audioPlayer.loadAndPlay(
          url: resolved.url,
          headers: _headersToMap(resolved.headers),
          startPositionMs: savedPositionMs.toInt(),
          metadata: counterpart.track,
          mimeType: resolved.mimeType,
          ipMode: resolved.ipMode,
          winningClient: resolved.winningClient,
        );
        return true;
      }

      final PlaybackState nextState =
          await _gateway.playTrack(track: counterpart.track);
      _playbackDiscontinuity++;
      _activeMediaMode = targetMode;
      _videoPreviewThumbnailUrl = targetMode == PlaybackMediaMode.video
          ? (counterpart.videoThumbnailUrl ??
              _resolveVideoThumbnailUrl(counterpart.track))
          : null;
      _mediaModeNotice = null;
      _handlePlaybackStateUpdate(nextState, checkAutoplay: false);
      if (savedPositionMs > BigInt.zero) {
        await seekTo(savedPositionMs);
      }
      await _refreshQueue();
      return true;
    } catch (error) {
      if (_pendingMediaModeTrackId == counterpart.track.id) {
        _pendingMediaModeTrackId = null;
      }
      debugPrint(
        '[Flumusic] switchMediaMode playback failed: ${sanitizeErrorForLog(error)}',
      );
      _mediaModeNotice = targetMode == PlaybackMediaMode.video
          ? 'No hay versión de video verificada para esta pista'
          : 'No hay versión de canción verificada para esta pista';
      return false;
    } finally {
      _inMediaModeSwitch = false;
      _inQueueTransition = false;
      _isSwitchingMediaMode = false;
      _safeNotify();
    }
  }

  Future<void> togglePlayPause() {
    final PlaybackStatus status = _playbackState.status;
    if (status == PlaybackStatus.playing ||
        status == PlaybackStatus.loading ||
        status == PlaybackStatus.buffering) {
      return pause();
    }
    return play();
  }

  Future<void> play() async {
    if (_sleepTimerFadeStarted) {
      _sleepTimerFadeStarted = false;
      if (_audioPlayer is MethodChannelNativeAudioPlayerBridge) {
        unawaited(_audioPlayer.cancelFadeOut());
      }
    }
    if (_useNativeAudioPlayer) {
      final PlaybackStatus status = _playbackState.status;
      final Track? current = _playbackState.currentTrack;
      _nativeWasPlayingBeforeError = true;
      if (current != null) {
        final int startPosMs = status == PlaybackStatus.ended
            ? 0
            : (_playbackState.positionMs > BigInt.zero
                ? _playbackState.positionMs.toInt()
                : _nativeLastKnownPositionMs);
        bool needsResolve = status == PlaybackStatus.error ||
            status == PlaybackStatus.ended ||
            status == PlaybackStatus.idle ||
            _nativeNeedsReloadOnPlay;
        bool shouldResetPlayer = status == PlaybackStatus.error;
        if (!needsResolve && status == PlaybackStatus.paused) {
          final NativeAudioPlayerEvent? nativeState =
              await _audioPlayer.getState();
          if (_disposed || _playbackState.currentTrack?.id != current.id) {
            return;
          }
          if (nativeState != null &&
              (nativeState.hasLoadedMedia == false ||
                  nativeState.status == PlaybackStatus.idle ||
                  nativeState.status == PlaybackStatus.error)) {
            needsResolve = true;
            if (nativeState.status == PlaybackStatus.error) {
              shouldResetPlayer = true;
            }
          }
        }
        if (needsResolve) {
          _nativeNeedsReloadOnPlay = false;
          await _nativeResolveAndLoad(
            track: current,
            mode: _activeMediaMode,
            startPositionMs: startPosMs,
            resetPlayerBeforeLoad: shouldResetPlayer,
            autoPlay: true,
            checkAutoplay: false,
          );
          return;
        }
      }
      await _audioPlayer.play();
      return;
    }
    final PlaybackState state = await _gateway.play();
    _handlePlaybackStateUpdate(state);
  }

  Future<void> pause() async {
    if (_useNativeAudioPlayer) {
      _nativeWasPlayingBeforeError = false;
      await _audioPlayer.pause();
      return;
    }
    final PlaybackState state = await _gateway.pause();
    _handlePlaybackStateUpdate(state);
  }

  Future<void> nextTrack() async {
    final Track? currentTrack = _playbackState.currentTrack;
    if (currentTrack != null &&
        _playbackState.positionMs < BigInt.from(20000)) {
      unawaited(
        _gateway.recordAutoplaySkip(
          track: currentTrack,
          positionMs: _playbackState.positionMs,
        ),
      );
    }
    _inQueueTransition = true;
    try {
      if (_useNativeAudioPlayer) {
        final int? targetIndex = _computeAdjacentQueueIndex(1);
        if (targetIndex == null) return;
        await _nativeSelectQueueIndex(
          targetIndex,
          mode: PlaybackMediaMode.song,
          videoThumbnailUrl: null,
        );
      } else {
        final PlaybackState state = await _gateway.next();
        _playbackDiscontinuity++;
        _handlePlaybackStateUpdate(state, checkAutoplay: false);
        await _refreshQueue();
        _safeNotify();
      }
    } finally {
      _inQueueTransition = false;
    }
    unawaited(_maybePreloadAutoplay());
  }

  Future<void> previousTrack() async {
    if (_useNativeAudioPlayer) {
      if (_queue.items.isEmpty) return;
      if (_playbackState.positionMs > BigInt.from(3000)) {
        await seekTo(BigInt.zero);
        return;
      }
      final int targetIndex = _computeAdjacentQueueIndex(-1) ?? 0;
      _inQueueTransition = true;
      try {
        await _nativeSelectQueueIndex(
          targetIndex,
          mode: PlaybackMediaMode.song,
          videoThumbnailUrl: null,
        );
      } finally {
        _inQueueTransition = false;
      }
      return;
    }
    final PlaybackState state = await _gateway.previous();
    _playbackDiscontinuity++;
    _handlePlaybackStateUpdate(state);
    await _refreshQueue();
    _safeNotify();
  }

  Future<void> seekTo(BigInt positionMs) async {
    if (_useNativeAudioPlayer) {
      final BigInt clamped = positionMs < BigInt.zero
          ? BigInt.zero
          : (_playbackState.durationMs > BigInt.zero &&
                  positionMs > _playbackState.durationMs
              ? _playbackState.durationMs
              : positionMs);
      _playbackDiscontinuity++;
      _nativeLastKnownPositionMs = clamped.toInt();
      _handlePlaybackStateUpdate(
        _buildNativePlaybackState(
          status: _playbackState.status,
          currentTrack: _playbackState.currentTrack,
          positionMs: clamped,
          bufferedMs: _playbackState.bufferedMs,
          durationMs: _playbackState.durationMs,
          activeCodec: _nativeActiveCodec,
          activeQuality: _nativeActiveQuality,
        ),
        checkAutoplay: false,
      );
      await _audioPlayer.seekTo(clamped.toInt());
      return;
    }
    final PlaybackState state = await _gateway.seek(positionMs: positionMs);
    _playbackDiscontinuity++;
    _handlePlaybackStateUpdate(state);
  }

  Future<void> toggleShuffle() async {
    if (_useNativeAudioPlayer) {
      final bool enabled = !_playbackState.shuffleEnabled;
      final int length = _queue.items.length;
      final Uint64List order;
      if (enabled && length > 0) {
        final int currentIdx =
            (_queue.currentIndex?.toInt() ?? 0).clamp(0, length - 1);
        final List<int> remaining = <int>[
          for (int i = 0; i < length; i++)
            if (i != currentIdx) i,
        ]..shuffle(Random());
        order = Uint64List.fromList(<int>[currentIdx, ...remaining]);
      } else {
        order = Uint64List(0);
      }
      final AudioQueue updatedQueue = AudioQueue(
        items: _queue.items,
        currentIndex: _queue.currentIndex,
        repeatMode: _queue.repeatMode,
        shuffleEnabled: enabled,
        shuffleOrder: order,
      );
      _queue = updatedQueue;
      _handlePlaybackStateUpdate(
        _buildNativePlaybackState(
          status: _playbackState.status,
          currentTrack: _playbackState.currentTrack,
          positionMs: _playbackState.positionMs,
          bufferedMs: _playbackState.bufferedMs,
          durationMs: _playbackState.durationMs,
          shuffleEnabled: enabled,
          activeCodec: _nativeActiveCodec,
          activeQuality: _nativeActiveQuality,
        ),
        checkAutoplay: false,
      );
      try {
        await _gateway.loadQueue(queue: updatedQueue);
      } catch (error) {
        debugPrint(
          '[Flumusic] toggleShuffle loadQueue sync failed: ${sanitizeErrorForLog(error)}',
        );
      }
      _safeNotify();
      return;
    }
    final PlaybackState state =
        await _gateway.setShuffle(enabled: !_playbackState.shuffleEnabled);
    _handlePlaybackStateUpdate(state);
    await _refreshQueue();
    _safeNotify();
  }

  Future<void> cycleRepeatMode() async {
    final RepeatMode nextMode = switch (_playbackState.repeatMode) {
      RepeatMode.off => RepeatMode.all,
      RepeatMode.all => RepeatMode.one,
      RepeatMode.one => RepeatMode.off,
    };
    if (_useNativeAudioPlayer) {
      final AudioQueue updatedQueue = AudioQueue(
        items: _queue.items,
        currentIndex: _queue.currentIndex,
        repeatMode: nextMode,
        shuffleEnabled: _queue.shuffleEnabled,
        shuffleOrder: _queue.shuffleOrder,
      );
      _queue = updatedQueue;
      _handlePlaybackStateUpdate(
        _buildNativePlaybackState(
          status: _playbackState.status,
          currentTrack: _playbackState.currentTrack,
          positionMs: _playbackState.positionMs,
          bufferedMs: _playbackState.bufferedMs,
          durationMs: _playbackState.durationMs,
          repeatMode: nextMode,
          activeCodec: _nativeActiveCodec,
          activeQuality: _nativeActiveQuality,
        ),
        checkAutoplay: false,
      );
      try {
        await _gateway.loadQueue(queue: updatedQueue);
      } catch (error) {
        debugPrint(
          '[Flumusic] cycleRepeatMode loadQueue sync failed: ${sanitizeErrorForLog(error)}',
        );
      }
      _safeNotify();
      return;
    }
    final PlaybackState state = await _gateway.setRepeatMode(mode: nextMode);
    _handlePlaybackStateUpdate(state);
    await _refreshQueue();
    _safeNotify();
  }

  Future<void> addToQueue(Track track) async {
    _queue = await _gateway.addToQueue(track: track);
    _queueState =
        _queue.items.isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
    _persistQueueSnapshotInBackground();
    _safeNotify();
  }

  Future<void> insertNext(Track track) async {
    _queue = await _gateway.insertNext(track: track);
    _queueState =
        _queue.items.isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
    _persistQueueSnapshotInBackground();
    _safeNotify();
  }

  Future<void> removeFromQueue(int absoluteIndex) async {
    if (absoluteIndex < 0 || absoluteIndex >= _queue.items.length) return;
    _queue = await _gateway.removeFromQueue(index: absoluteIndex);
    _queueState =
        _queue.items.isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
    _persistQueueSnapshotInBackground();
    _safeNotify();
    unawaited(_maybePreloadAutoplay());
  }

  Future<void> setAutoplayEnabled(bool enabled) async {
    final bool updated = await _gateway.setAutoplayEnabled(enabled: enabled);
    _autoplayEnabled = updated;
    _appPreferences = _copyAppPreferences(autoplayEnabled: updated);
    _safeNotify();
    if (_autoplayEnabled) {
      unawaited(_maybePreloadAutoplay());
    }
  }

  Future<void> _refreshQueueThenCheckAutoplay() async {
    await _refreshQueue();
    if (_disposed) return;
    await _maybePreloadAutoplay();
  }

  Future<void> _maybePreloadAutoplay() async {
    if (!_autoplayEnabled || _isPreloadingAutoplay || _disposed) return;
    final Track? currentTrack = _playbackState.currentTrack;
    if (currentTrack == null) return;

    final int? rawIndex = _queue.currentIndex?.toInt();
    final bool hasValidCurrent =
        rawIndex != null && rawIndex >= 0 && rawIndex < _queue.items.length;
    final int upcomingOffset = hasValidCurrent ? rawIndex + 1 : 0;
    final int upcomingCount = _queue.items.length - upcomingOffset;
    if (upcomingCount > 2) return;

    _isPreloadingAutoplay = true;
    _notifyPlaybackOnly();
    try {
      final List<Track> suggestions = await _gateway.fetchAutoplaySuggestions(
        seedTrack: currentTrack,
        limit: 5,
      );
      if (_disposed) return;
      for (final Track track in suggestions) {
        if (_disposed) return;
        _queue = await _gateway.addToQueue(track: track);
      }
      _queueState = _queue.items.isEmpty
          ? FlumusicViewState.empty
          : FlumusicViewState.active;
    } catch (error) {
      debugPrint(
        '[Flumusic] _maybePreloadAutoplay failed: ${sanitizeErrorForLog(error)}',
      );
    } finally {
      _isPreloadingAutoplay = false;
      _notifyPlaybackOnly();
    }
  }

  Future<void> reorderUpcomingQueue(
    int oldUpcomingIndex,
    int newUpcomingIndex,
  ) async {
    final int currentIdx = _queue.currentIndex?.toInt() ?? -1;
    final int upcomingOffset = currentIdx >= 0 ? currentIdx + 1 : 0;
    final int fromIndex = upcomingOffset + oldUpcomingIndex;
    final int toIndex = upcomingOffset + newUpcomingIndex;
    if (fromIndex < 0 ||
        fromIndex >= _queue.items.length ||
        toIndex < 0 ||
        toIndex >= _queue.items.length) {
      return;
    }
    _queue = await _gateway.reorderQueue(
      fromIndex: fromIndex,
      toIndex: toIndex,
    );
    _queueState =
        _queue.items.isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
    _safeNotify();
  }

  Future<void> selectQueueTrack(int absoluteIndex) async {
    if (absoluteIndex < 0 || absoluteIndex >= _queue.items.length) return;
    await playTracks(_queue.items, startIndex: absoluteIndex);
  }

  void _resetGenreBrowseState() {
    _genreBrowseGeneration++;
    _activeGenreLabel = null;
    _activeGenreParams = null;
    _activeGenreResult = null;
    _genreBrowseState = FlumusicViewState.empty;
    _genreBrowseErrorMessage = null;
  }

  /// Fetches and caches YouTube Music Moods & Genres hub categories.
  /// Gracefully ignores transient errors so local genre cards stay usable.
  Future<void> loadMusicGenres() async {
    if (_disposed || _musicGenres.isNotEmpty || _isLoadingMusicGenres) {
      return;
    }
    _isLoadingMusicGenres = true;
    try {
      final List<MusicGenreCategory> loaded =
          await _gateway.listMusicGenres();
      if (_disposed) return;
      if (loaded.isNotEmpty) {
        _musicGenres = loaded;
        _notifySearchOnly();
        _safeNotify();
      }
    } catch (error) {
      debugPrint(
        '[Flumusic] loadMusicGenres failed: ${sanitizeErrorForLog(error)}',
      );
    } finally {
      _isLoadingMusicGenres = false;
    }
  }

  String? _matchRemoteGenreParams(String label) {
    final String normalized = label.trim().toLowerCase();
    if (normalized.isEmpty || _musicGenres.isEmpty) {
      return null;
    }
    for (final MusicGenreCategory cat in _musicGenres) {
      if (cat.title.trim().toLowerCase() == normalized) {
        return cat.params;
      }
    }
    return null;
  }

  /// Opens a curated YouTube Music genre browse view for [genreLabel].
  Future<void> browseGenre(String genreLabel, {String? params}) async {
    final String trimmed = genreLabel.trim();
    if (trimmed.isEmpty) {
      clearGenreBrowse();
      return;
    }

    _searchDebounceTimer?.cancel();
    _searchGeneration++;
    _searchQuery = '';
    _searchResult = null;
    _musicSearchResult = null;
    _searchErrorMessage = null;
    _searchState = FlumusicViewState.empty;

    final String? resolvedParams = params ?? _matchRemoteGenreParams(trimmed);
    final int generation = ++_genreBrowseGeneration;
    _activeGenreLabel = trimmed;
    _activeGenreParams = resolvedParams;
    _activeGenreResult = null;
    _genreBrowseErrorMessage = null;
    _genreBrowseState = FlumusicViewState.loading;
    _notifySearchOnly();

    try {
      final GenreBrowseResult result = await _gateway.browseMusicGenre(
        genreLabel: trimmed,
        params: resolvedParams,
      );
      if (_disposed || generation != _genreBrowseGeneration) {
        return;
      }
      _activeGenreResult = result;
      final bool isEmpty = result.playlists.isEmpty &&
          result.songs.isEmpty &&
          result.albums.isEmpty;
      _genreBrowseState =
          isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
      _genreBrowseErrorMessage = null;
    } catch (error) {
      if (_disposed || generation != _genreBrowseGeneration) {
        return;
      }
      debugPrint(
        '[Flumusic] browseGenre failed: ${sanitizeErrorForLog(error)}',
      );
      _genreBrowseErrorMessage = formatSearchError(error);
      _genreBrowseState = FlumusicViewState.error;
    }
    _notifySearchOnly();
  }

  Future<void> retryGenreBrowse() async {
    final String? label = _activeGenreLabel;
    if (label == null || label.trim().isEmpty) {
      return;
    }
    await browseGenre(label, params: _activeGenreParams);
  }

  void clearGenreBrowse() {
    _resetGenreBrowseState();
    _notifySearchOnly();
  }

  String _searchCacheKey(String trimmedQuery, SearchFilter filter) =>
      '${filter.name}|${trimmedQuery.toLowerCase()}';

  MusicSearchResult? _lookupExactSearchCache(
    String trimmedQuery,
    SearchFilter filter,
  ) {
    final String key = _searchCacheKey(trimmedQuery, filter);
    final MusicSearchResult? hit = _searchCache.remove(key);
    if (hit != null) {
      // Refresh LRU recency.
      _searchCache[key] = hit;
    }
    return hit;
  }

  MusicSearchResult? _lookupPrefixSearchCache(
    String trimmedQuery,
    SearchFilter filter,
  ) {
    final String prefixBase = '${filter.name}|';
    final String lower = trimmedQuery.toLowerCase();
    MusicSearchResult? bestMatch;
    int bestLen = 0;
    for (final MapEntry<String, MusicSearchResult> entry
        in _searchCache.entries) {
      if (!entry.key.startsWith(prefixBase)) continue;
      final String cachedQuery = entry.key.substring(prefixBase.length);
      if (cachedQuery.length >= 2 &&
          cachedQuery.length < lower.length &&
          lower.startsWith(cachedQuery) &&
          cachedQuery.length > bestLen) {
        bestLen = cachedQuery.length;
        bestMatch = entry.value;
      }
    }
    return bestMatch;
  }

  void _storeSearchCache(
    String trimmedQuery,
    SearchFilter filter,
    MusicSearchResult result,
  ) {
    final String key = _searchCacheKey(trimmedQuery, filter);
    _searchCache.remove(key);
    if (_searchCache.length >= kMaxSearchCacheEntries) {
      _searchCache.remove(_searchCache.keys.first);
    }
    _searchCache[key] = result;
  }

  void _applyMusicSearchResult(String trimmedQuery, MusicSearchResult enriched) {
    _musicSearchResult = enriched;
    _searchResult = SearchResult(
      tracks: enriched.songs,
      artists: enriched.artists
          .map((ArtistSearchItem a) => a.name)
          .toList(growable: false),
      albums: enriched.albums
          .map((AlbumSearchItem a) => a.title)
          .toList(growable: false),
    );
    _recentQueries.remove(trimmedQuery);
    _recentQueries.insert(0, trimmedQuery);
    if (_recentQueries.length > 10) {
      _recentQueries.removeRange(10, _recentQueries.length);
    }

    final bool isEmpty = enriched.topResult == null &&
        enriched.songs.isEmpty &&
        enriched.artists.isEmpty &&
        enriched.albums.isEmpty &&
        enriched.videos.isEmpty;
    _searchState = isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
    _searchErrorMessage = null;
  }

  void onSearchQueryChanged(String query) {
    final String trimmed = query.trim();
    // Preserve active/in-flight search results if IME/focus re-emits the exact
    // same query on tab switch or app resume.
    if (trimmed.isNotEmpty &&
        trimmed == _searchQuery.trim() &&
        _activeGenreLabel == null &&
        (_searchState == FlumusicViewState.active ||
            _searchState == FlumusicViewState.loading)) {
      _searchQuery = query;
      return;
    }

    _searchDebounceTimer?.cancel();
    _resetGenreBrowseState();
    _searchQuery = query;

    if (trimmed.isEmpty) {
      _searchGeneration++;
      _searchResult = null;
      _musicSearchResult = null;
      _searchErrorMessage = null;
      _searchState = FlumusicViewState.empty;
      _notifySearchOnly();
      return;
    }

    final MusicSearchResult? exactCached =
        _lookupExactSearchCache(trimmed, _searchFilter);
    if (exactCached != null) {
      _searchGeneration++;
      _applyMusicSearchResult(trimmed, exactCached);
      _notifySearchOnly();
      return;
    }

    _searchErrorMessage = null;
    final MusicSearchResult? prefixWarm =
        _lookupPrefixSearchCache(trimmed, _searchFilter);
    if (prefixWarm != null) {
      _musicSearchResult = prefixWarm;
      _searchState = FlumusicViewState.active;
    } else {
      _searchState = FlumusicViewState.loading;
    }
    _notifySearchOnly();

    _searchDebounceTimer = Timer(_searchDebounce, () {
      unawaited(_executeSearch(trimmed));
    });
  }

  /// Immediately executes a musical search for a selected genre or mood card
  /// without debounce delay.
  void searchGenre(String query) {
    _searchDebounceTimer?.cancel();
    _resetGenreBrowseState();
    _searchQuery = query;

    final String trimmed = query.trim();
    if (trimmed.isEmpty) {
      clearSearch();
      return;
    }

    _searchErrorMessage = null;
    _searchState = FlumusicViewState.loading;
    _notifySearchOnly();
    unawaited(_executeSearch(trimmed));
  }

  void setSearchFilter(SearchFilter filter) {
    if (_searchFilter == filter) return;
    _searchFilter = filter;
    final String trimmed = _searchQuery.trim();
    if (trimmed.isNotEmpty) {
      _searchDebounceTimer?.cancel();
      _searchErrorMessage = null;
      _searchState = FlumusicViewState.loading;
      _notifySearchOnly();
      unawaited(_executeSearch(trimmed));
      return;
    }
    _notifySearchOnly();
  }

  void clearSearch() {
    _searchDebounceTimer?.cancel();
    _resetGenreBrowseState();
    _searchGeneration++;
    _searchQuery = '';
    _searchResult = null;
    _musicSearchResult = null;
    _searchErrorMessage = null;
    _searchState = FlumusicViewState.empty;
    _notifySearchOnly();
  }

  Future<void> retrySearch() async {
    final String trimmed = _searchQuery.trim();
    if (trimmed.isEmpty) return;
    _searchErrorMessage = null;
    _searchState = FlumusicViewState.loading;
    _notifySearchOnly();
    await _executeSearch(trimmed, bypassCache: true);
  }

  static MusicSearchFilter _toRustSearchFilter(SearchFilter filter) {
    switch (filter) {
      case SearchFilter.all:
        return MusicSearchFilter.all;
      case SearchFilter.tracks:
        return MusicSearchFilter.songs;
      case SearchFilter.artists:
        return MusicSearchFilter.artists;
      case SearchFilter.albums:
        return MusicSearchFilter.albums;
      case SearchFilter.videos:
        return MusicSearchFilter.videos;
    }
  }

  void _cacheArtistAvatar(String name, String? avatarUrl) {
    final String key = name.trim().toLowerCase();
    final String? trimmedUrl = avatarUrl?.trim();
    if (key.isEmpty || trimmedUrl == null || trimmedUrl.isEmpty) {
      return;
    }
    _artistAvatarByName[key] = trimmedUrl;
  }

  ArtistSearchItem _enrichArtistSearchItem(ArtistSearchItem item) {
    final String? existing = item.avatarUrl?.trim();
    if (existing != null && existing.isNotEmpty) {
      _cacheArtistAvatar(item.name, existing);
      return item;
    }
    final String? cached = _artistAvatarByName[item.name.trim().toLowerCase()];
    if (cached == null || cached.isEmpty) {
      return item;
    }
    return ArtistSearchItem(
      name: item.name,
      browseId: item.browseId,
      avatarUrl: cached,
      subscribers: item.subscribers,
    );
  }

  MusicSearchResult _enrichMusicSearchResult(MusicSearchResult raw) {
    final List<ArtistSearchItem> enrichedArtists =
        raw.artists.map(_enrichArtistSearchItem).toList(growable: false);
    TopSearchResult? enrichedTop = raw.topResult;
    if (enrichedTop != null && enrichedTop.artist != null) {
      final ArtistSearchItem enrichedTopArtist =
          _enrichArtistSearchItem(enrichedTop.artist!);
      final String? topArtwork = enrichedTop.artworkUrl?.trim();
      final String? resolvedTopArtwork =
          (topArtwork != null && topArtwork.isNotEmpty)
              ? topArtwork
              : enrichedTopArtist.avatarUrl;
      if (enrichedTopArtist != enrichedTop.artist ||
          resolvedTopArtwork != enrichedTop.artworkUrl) {
        enrichedTop = TopSearchResult(
          kind: enrichedTop.kind,
          title: enrichedTop.title,
          subtitle: enrichedTop.subtitle,
          artworkUrl: resolvedTopArtwork,
          track: enrichedTop.track,
          artist: enrichedTopArtist,
          album: enrichedTop.album,
        );
      }
    }
    return MusicSearchResult(
      topResult: enrichedTop,
      songs: raw.songs,
      artists: enrichedArtists,
      albums: raw.albums,
      videos: raw.videos,
    );
  }

  Future<void> _executeSearch(
    String trimmedQuery, {
    bool bypassCache = false,
  }) async {
    if (_disposed || _searchQuery.trim() != trimmedQuery) return;
    final SearchFilter activeFilter = _searchFilter;
    if (!bypassCache) {
      final MusicSearchResult? cached =
          _lookupExactSearchCache(trimmedQuery, activeFilter);
      if (cached != null) {
        _searchGeneration++;
        _applyMusicSearchResult(trimmedQuery, cached);
        _notifySearchOnly();
        return;
      }
    }

    final int generation = ++_searchGeneration;
    try {
      final MusicSearchResult rawResult = await _gateway.searchMusic(
        query: trimmedQuery,
        filter: _toRustSearchFilter(activeFilter),
      );
      if (_disposed ||
          generation != _searchGeneration ||
          _searchQuery.trim() != trimmedQuery ||
          _searchFilter != activeFilter) {
        return;
      }

      final MusicSearchResult enriched = _enrichMusicSearchResult(rawResult);
      final bool isEmpty = enriched.topResult == null &&
          enriched.songs.isEmpty &&
          enriched.artists.isEmpty &&
          enriched.albums.isEmpty &&
          enriched.videos.isEmpty;
      if (!isEmpty) {
        _storeSearchCache(trimmedQuery, activeFilter, enriched);
      }
      _applyMusicSearchResult(trimmedQuery, enriched);
    } catch (error) {
      if (_disposed ||
          generation != _searchGeneration ||
          _searchQuery.trim() != trimmedQuery) {
        return;
      }
      debugPrint('[Flumusic] search failed: ${sanitizeErrorForLog(error)}');
      _searchErrorMessage = formatSearchError(error);
      _searchState = FlumusicViewState.error;
    }
    _notifySearchOnly();
  }

  Future<void> toggleFavorite(Track track) async {
    if (isFavorite(track.id)) {
      await _gateway.removeFavorite(trackId: track.id);
    } else {
      await _gateway.addFavorite(track: track);
    }
    _favorites = await _gateway.listFavorites();
    _favoriteIds = _favorites.map((Track t) => t.id).toSet();
    _libraryState = (_favorites.isEmpty && _playlists.isEmpty)
        ? FlumusicViewState.empty
        : FlumusicViewState.active;
    _safeNotify();
  }

  Future<void> createPlaylist(String name) async {
    await _gateway.createPlaylist(name: name);
    _playlists = await _gateway.listPlaylists();
    _libraryState = (_favorites.isEmpty && _playlists.isEmpty)
        ? FlumusicViewState.empty
        : FlumusicViewState.active;
    _safeNotify();
  }

  Future<void> renamePlaylist(String playlistId, String name) async {
    await _gateway.renamePlaylist(playlistId: playlistId, name: name);
    _playlists = await _gateway.listPlaylists();
    _safeNotify();
  }

  Future<void> deletePlaylist(String playlistId) async {
    await _gateway.deletePlaylist(playlistId: playlistId);
    _playlists = await _gateway.listPlaylists();
    _libraryState = (_favorites.isEmpty && _playlists.isEmpty)
        ? FlumusicViewState.empty
        : FlumusicViewState.active;
    _safeNotify();
  }

  Future<void> addTrackToPlaylist(String playlistId, Track track) async {
    _playlistTracksCache[track.id] = track;
    await _gateway.addTrackToPlaylist(playlistId: playlistId, track: track);
    _playlists = await _gateway.listPlaylists();
    _safeNotify();
  }

  Future<PlaylistImportReport> importPlaylistFromUrl(String url) async {
    final PlaylistImportReport report = await _gateway.importPlaylistFromUrl(
      url: url.trim(),
    );
    await refreshLibrary();
    return report;
  }

  Future<ArtistDetail> fetchArtistDetail(
    String artistName, {
    String? browseId,
  }) async {
    final ArtistDetail detail = await _gateway.fetchArtistDetail(
      artistName: artistName,
      browseId: browseId,
    );
    _cacheArtistAvatar(detail.name, detail.avatarUrl);
    _cacheArtistAvatar(artistName, detail.avatarUrl);
    return detail;
  }

  Future<AlbumDetail> fetchAlbumDetail(String browseId) =>
      _gateway.fetchAlbumDetail(browseId: browseId);

  Future<AlbumSearchItem?> resolveAlbumForTrack(
    Track track, {
    String? albumId,
  }) async {
    final String? explicitId = albumId?.trim();
    if (explicitId != null && explicitId.isNotEmpty) {
      return AlbumSearchItem(
        browseId: explicitId,
        title: (track.album != null && track.album!.trim().isNotEmpty)
            ? track.album!.trim()
            : track.title,
        artist: track.artist,
        artworkUrl: resolvedArtworkUrlFor(track),
        isSingle: false,
      );
    }

    final String albumTitle = track.album?.trim() ?? '';
    if (albumTitle.isEmpty) {
      return null;
    }
    if (albumTitle.startsWith('MPREb_') || albumTitle.startsWith('OLAK5uy_')) {
      return AlbumSearchItem(
        browseId: albumTitle,
        title: track.title,
        artist: track.artist,
        artworkUrl: resolvedArtworkUrlFor(track),
        isSingle: false,
      );
    }

    final String artistLower = track.artist.trim().toLowerCase();
    final String albumLower = albumTitle.toLowerCase();
    final String cacheKey = '$albumLower::$artistLower';
    final AlbumSearchItem? cached = _resolvedAlbumByKey[cacheKey];
    if (cached != null) {
      return cached;
    }

    AlbumSearchItem? pickBest(List<AlbumSearchItem> candidates) {
      if (candidates.isEmpty) return null;
      for (final AlbumSearchItem item in candidates) {
        if (item.title.trim().toLowerCase() == albumLower &&
            (artistLower.isEmpty ||
                item.artist.trim().toLowerCase().contains(artistLower) ||
                artistLower.contains(item.artist.trim().toLowerCase()))) {
          return item;
        }
      }
      for (final AlbumSearchItem item in candidates) {
        final String candTitle = item.title.trim().toLowerCase();
        if (candTitle == albumLower ||
            candTitle.contains(albumLower) ||
            albumLower.contains(candTitle)) {
          return item;
        }
      }
      return candidates.first;
    }

    final MusicSearchResult? existingSearch = _musicSearchResult;
    if (existingSearch != null && existingSearch.albums.isNotEmpty) {
      for (final AlbumSearchItem item in existingSearch.albums) {
        if (item.title.trim().toLowerCase() == albumLower) {
          _resolvedAlbumByKey[cacheKey] = item;
          return item;
        }
      }
    }

    final String query =
        artistLower.isEmpty ? albumTitle : '$albumTitle ${track.artist.trim()}';
    final MusicSearchResult result = await _gateway.searchMusic(
      query: query,
      filter: MusicSearchFilter.albums,
    );
    final AlbumSearchItem? match = pickBest(result.albums) ??
        (result.topResult?.album != null ? result.topResult!.album : null);
    if (match != null) {
      _resolvedAlbumByKey[cacheKey] = match;
    }
    return match;
  }

  void _scheduleDeferredTrackMetadata(Track track, int generation) {
    _deferredMetadataTimer?.cancel();
    final bool needsLyrics = !_lyricsCache.containsKey(track.id);
    final bool needsArtwork = !_resolvedArtworkUrls.containsKey(track.id);
    if (!needsLyrics && !needsArtwork) {
      return;
    }
    if (_metadataDebounce <= Duration.zero) {
      _runDeferredTrackMetadata(track, generation);
      return;
    }
    _deferredMetadataTimer = Timer(_metadataDebounce, () {
      if (_disposed ||
          generation != _trackMetadataGeneration ||
          _playbackState.currentTrack?.id != track.id) {
        return;
      }
      _runDeferredTrackMetadata(track, generation);
    });
  }

  void _runDeferredTrackMetadata(Track track, int generation) {
    if (_disposed ||
        generation != _trackMetadataGeneration ||
        _playbackState.currentTrack?.id != track.id) {
      return;
    }
    if (!_lyricsCache.containsKey(track.id)) {
      unawaited(loadLyricsForCurrentTrack());
    }
    if (!_resolvedArtworkUrls.containsKey(track.id)) {
      unawaited(_resolveArtworkForTrack(track));
    }
  }

  void _applyCachedLyrics(TrackId trackId) {
    final (
      List<LyricsLine> cachedLines,
      LyricsSource cachedSource,
      LyricsKind cachedKind,
    ) = _lyricsCache[trackId]!;
    _lyricsLines = cachedLines;
    _lyricsSource = cachedSource;
    _lyricsKind = (cachedKind == LyricsKind.none || cachedLines.isEmpty)
        ? LyricsKind.none
        : cachedKind;
    _lyricsErrorMessage = null;
    _lyricsState = _lyricsKind == LyricsKind.none
        ? FlumusicViewState.empty
        : FlumusicViewState.active;
  }

  Future<void> _resolveArtworkForTrack(Track track) async {
    final TrackId trackId = track.id;
    final int generation = _trackMetadataGeneration;
    if (_disposed ||
        _resolvedArtworkUrls.containsKey(trackId) ||
        _artworkLookupInFlight.contains(trackId)) {
      return;
    }
    _artworkLookupInFlight.add(trackId);
    try {
      final String? rawUrl = await _gateway.resolveTrackArtwork(track: track);
      if (_disposed ||
          generation != _trackMetadataGeneration ||
          _playbackState.currentTrack?.id != trackId) {
        return;
      }
      final String? trimmed = rawUrl?.trim();
      if (trimmed == null || trimmed.isEmpty) {
        return;
      }
      final Uri? parsed = Uri.tryParse(trimmed);
      if (parsed == null ||
          (parsed.scheme != 'http' && parsed.scheme != 'https')) {
        return;
      }
      _resolvedArtworkUrls[trackId] = trimmed;
      if (trimmed == track.artworkUrl?.trim()) {
        return;
      }
      _updatePaletteForTrack(_withResolvedArtwork(track));
      _safeNotify();
    } catch (error) {
      debugPrint(
        '[Flumusic] resolveTrackArtwork failed: ${sanitizeErrorForLog(error)}',
      );
    } finally {
      _artworkLookupInFlight.remove(trackId);
    }
  }

  Future<void> loadLyricsForCurrentTrack({bool forceRefresh = false}) async {
    final Track? track = _playbackState.currentTrack;
    final int generation = _trackMetadataGeneration;
    if (track == null) {
      _lyricsLines = <LyricsLine>[];
      _lyricsSource = LyricsSource.none;
      _lyricsKind = LyricsKind.none;
      _lyricsErrorMessage = null;
      _lyricsState = FlumusicViewState.empty;
      _notifyLyricsOnly();
      return;
    }

    if (!forceRefresh && _lyricsCache.containsKey(track.id)) {
      _applyCachedLyrics(track.id);
      _notifyLyricsOnly();
      return;
    }

    if (!forceRefresh &&
        _lyricsInFlightTrackId == track.id &&
        _lyricsInFlightGeneration == generation) {
      return;
    }

    _lyricsInFlightTrackId = track.id;
    _lyricsInFlightGeneration = generation;
    _lyricsErrorMessage = null;
    _lyricsState = FlumusicViewState.loading;
    _notifyLyricsOnly();

    try {
      final LyricsPayload payload = await _gateway.fetchLyrics(
        trackId: track.id.externalId,
        title: track.title,
        artist: track.artist,
        durationSecs: BigInt.from((track.durationMs.toInt() / 1000).round()),
        album: track.album,
      );
      if (_disposed ||
          generation != _trackMetadataGeneration ||
          _playbackState.currentTrack?.id != track.id) {
        return;
      }

      final bool isEmpty =
          payload.kind == LyricsKind.none || payload.lines.isEmpty;
      final LyricsKind effectiveKind =
          isEmpty ? LyricsKind.none : payload.kind;

      _lyricsCache[track.id] = (payload.lines, payload.source, effectiveKind);
      _lyricsLines = payload.lines;
      _clearLyricsTransforms();
      _lyricsSource = payload.source;
      _lyricsKind = effectiveKind;
      _lyricsState =
          isEmpty ? FlumusicViewState.empty : FlumusicViewState.active;
      if (!isEmpty) {
        if (_visualPreferencesService.autoRomanizeLyrics) {
          unawaited(toggleRomanizeLyrics());
        }
        if (_visualPreferencesService.autoTranslateLyrics) {
          unawaited(toggleTranslateLyrics());
        }
      }
    } catch (error) {
      if (_disposed ||
          generation != _trackMetadataGeneration ||
          _playbackState.currentTrack?.id != track.id) {
        return;
      }
      debugPrint('[Flumusic] fetchLyrics failed: ${sanitizeErrorForLog(error)}');
      _lyricsErrorMessage = formatLyricsError(error);
      _lyricsState = FlumusicViewState.error;
    } finally {
      if (_lyricsInFlightTrackId == track.id &&
          _lyricsInFlightGeneration == generation) {
        _lyricsInFlightTrackId = null;
        _lyricsInFlightGeneration = null;
      }
    }
    _notifyLyricsOnly();
  }

  Future<void> setLyricsOffsetMs(int offsetMs) async {
    final int clamped = offsetMs.clamp(-1500, 1500);
    final int persisted = await _gateway.setLyricsOffsetMs(offsetMs: clamped);
    _lyricsOffsetMs = persisted.clamp(-1500, 1500);
    _playbackDiscontinuity++;
    _notifyLyricsOnly();
  }

  Future<void> adjustLyricsOffsetMs(int deltaMs) =>
      setLyricsOffsetMs(_lyricsOffsetMs + deltaMs);

  Future<void> resetLyricsOffsetMs() => setLyricsOffsetMs(0);

  Future<ImportedLyricsFont?> importLyricsFontFromDevice() async {
    final PickedFontFile? picked = await _bridge.pickFontFile();
    if (picked == null) {
      return null;
    }
    return _lyricsFontService.importFontFromFile(
      name: picked.name,
      path: picked.path,
    );
  }

  void _onLyricsFontServiceChanged() {
    _safeNotify();
  }

  void _onVisualPreferencesChanged() {
    _safeNotify();
  }

  Future<void> setVisualStyle(FlumusicVisualStyle style) =>
      _visualPreferencesService.setVisualStyle(style);

  Future<void> setPlayerBackgroundStyle(PlayerBackgroundStyle style) =>
      _visualPreferencesService.setPlayerBackgroundStyle(style);

  Future<void> setDynamicLyricsBackground(bool enabled) =>
      _visualPreferencesService.setDynamicLyricsBackground(enabled);

  Future<void> setGlassTintLevel(double level) =>
      _visualPreferencesService.setGlassTintLevel(level);

  Future<void> setScrollLongText(bool enabled) =>
      _visualPreferencesService.setScrollLongText(enabled);

  Future<void> setRecommendationCountryCode(String code) async {
    await _visualPreferencesService.setCountryCode(code);
    final String nextCode = _visualPreferencesService.countryCode;
    _searchCache.clear();
    if (_gateway is RustFlumusicGateway) {
      try {
        await _gateway.clearCache(scope: CacheClearScope.homeFeed);
      } catch (error) {
        debugPrint(
          '[Flumusic] clearCache(homeFeed) failed: ${sanitizeErrorForLog(error)}',
        );
      }
    }
    await _syncRustContentLocaleAsync();
    await refreshHomeFeed(
      countryCode: nextCode,
      forceRefresh: true,
    );
  }

  Future<void> _syncRustContentLocaleAsync() async {
    if (_gateway is! RustFlumusicGateway) return;
    final String country = _detectRegionCountryCode();
    String language = 'en';
    try {
      final String rawLang = PlatformDispatcher.instance.locale.languageCode;
      if (rawLang.trim().length == 2) {
        language = rawLang.trim().toLowerCase();
      }
    } catch (_) {}
    try {
      await _gateway.setContentLocale(
        languageCode: language,
        countryCode: country,
      );
    } catch (_) {}
  }

  void _syncRustContentLocale() {
    unawaited(_syncRustContentLocaleAsync());
  }

  void _updatePaletteForTrack(Track? track) {
    if (track == null) {
      _currentPalette = AlbumPalette.fallback;
      _lastPaletteUrl = null;
      return;
    }

    final String? url = track.artworkUrl?.trim();
    if (url == null || url.isEmpty) {
      _currentPalette = AlbumPalette.fallback;
      _lastPaletteUrl = null;
      return;
    }

    if (url == _lastPaletteUrl) {
      _paletteByTrackId.putIfAbsent(track.id, () => _currentPalette);
      _paletteUrlByTrackId[track.id] = url;
      return;
    }

    if (_paletteUrlByTrackId[track.id] == url) {
      final AlbumPalette? cachedByTrack = _paletteByTrackId[track.id];
      if (cachedByTrack != null) {
        _currentPalette = cachedByTrack;
        _lastPaletteUrl = url;
        return;
      }
    }

    final AlbumPalette? cached = _paletteService.getCached(url);
    if (cached != null) {
      _currentPalette = cached;
      _paletteByTrackId[track.id] = cached;
      _paletteUrlByTrackId[track.id] = url;
      _lastPaletteUrl = url;
      return;
    }

    _lastPaletteUrl = url;
    final TrackId targetId = track.id;
    final int generation = _trackMetadataGeneration;
    unawaited(
      _paletteService.extractForUrl(url).then((AlbumPalette palette) {
        if (_disposed ||
            generation != _trackMetadataGeneration ||
            _playbackState.currentTrack?.id != targetId ||
            _lastPaletteUrl != url) {
          return;
        }
        _paletteByTrackId[targetId] = palette;
        _paletteUrlByTrackId[targetId] = url;
        _lastPaletteUrl = url;
        if (_currentPalette != palette) {
          _currentPalette = palette;
          _notifyPlaybackOnly();
        }
      }),
    );
  }

  Future<int> clearExpiredCache() async {
    final BigInt cleared = await _gateway.clearExpiredLyricsCache(
      nowEpochMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
    );
    _lastClearedLyricsCount = cleared.toInt();
    _safeNotify();
    return _lastClearedLyricsCount;
  }

  static StreamingQualityOption _streamingQualityFromAudioQuality(
    AudioQuality quality,
  ) {
    return switch (quality) {
      AudioQuality.standard => StreamingQualityOption.low,
      AudioQuality.high => StreamingQualityOption.high,
      AudioQuality.lossless => StreamingQualityOption.high,
    };
  }

  static AudioQuality _audioQualityFromStreamingOption(
    StreamingQualityOption option,
  ) {
    return switch (option) {
      StreamingQualityOption.low => AudioQuality.standard,
      StreamingQualityOption.balanced => AudioQuality.high,
      StreamingQualityOption.high => AudioQuality.lossless,
    };
  }

  AppPreferences _copyAppPreferences({
    AudioQuality? audioQualityWifi,
    AudioQuality? audioQualityCellular,
    bool? autoplayEnabled,
    List<String>? lyricsProviderOrder,
    List<String>? disabledLyricsProviders,
    bool? preferWordByWord,
    int? audioCacheLimitMb,
    bool? offlineOnlyMode,
    bool? smartDownloadEnabled,
    bool? smartDownloadWifiOnly,
    int? smartDownloadLimitMb,
  }) {
    return AppPreferences(
      audioQualityWifi: audioQualityWifi ?? _appPreferences.audioQualityWifi,
      audioQualityCellular:
          audioQualityCellular ?? _appPreferences.audioQualityCellular,
      autoplayEnabled: autoplayEnabled ?? _appPreferences.autoplayEnabled,
      lyricsProviderOrder:
          lyricsProviderOrder ?? _appPreferences.lyricsProviderOrder,
      disabledLyricsProviders:
          disabledLyricsProviders ?? _appPreferences.disabledLyricsProviders,
      preferWordByWord: preferWordByWord ?? _appPreferences.preferWordByWord,
      audioCacheLimitMb: audioCacheLimitMb ?? _appPreferences.audioCacheLimitMb,
      offlineOnlyMode: offlineOnlyMode ?? _appPreferences.offlineOnlyMode,
      smartDownloadEnabled:
          smartDownloadEnabled ?? _appPreferences.smartDownloadEnabled,
      smartDownloadWifiOnly:
          smartDownloadWifiOnly ?? _appPreferences.smartDownloadWifiOnly,
      smartDownloadLimitMb:
          smartDownloadLimitMb ?? _appPreferences.smartDownloadLimitMb,
    );
  }

  Future<AppPreferences> updateAppPreferences(AppPreferences next) async {
    final bool lyricsSourcesChanged =
        !listEquals(
              _appPreferences.lyricsProviderOrder,
              next.lyricsProviderOrder,
            ) ||
            !listEquals(
              _appPreferences.disabledLyricsProviders,
              next.disabledLyricsProviders,
            ) ||
            _appPreferences.preferWordByWord != next.preferWordByWord;
    final bool cacheLimitChanged =
        _appPreferences.audioCacheLimitMb != next.audioCacheLimitMb;
    final bool smartEnabledTurnedOn =
        !_appPreferences.smartDownloadEnabled && next.smartDownloadEnabled;

    AppPreferences applied = next;
    if (_gateway is RustFlumusicGateway) {
      applied = await _gateway.setAppPreferences(prefs: next);
    }

    _appPreferences = applied;
    _autoplayEnabled = applied.autoplayEnabled;
    _selectedQuality =
        _streamingQualityFromAudioQuality(applied.audioQualityWifi);

    if (lyricsSourcesChanged) {
      _lyricsCache.clear();
    }
    if (cacheLimitChanged &&
        _audioPlayer is MethodChannelNativeAudioPlayerBridge) {
      unawaited(_audioPlayer.setAudioCacheLimitMb(applied.audioCacheLimitMb));
    }
    _safeNotify();

    if (lyricsSourcesChanged && _playbackState.currentTrack != null) {
      unawaited(loadLyricsForCurrentTrack(forceRefresh: true));
    }
    if (smartEnabledTurnedOn) {
      unawaited(runSmartDownloadMaintenance());
    }
    return applied;
  }

  Future<void> refreshStorageStats() async {
    if (_gateway is RustFlumusicGateway) {
      try {
        _storageStats = await _gateway.getStorageStats();
      } catch (error) {
        debugPrint(
          '[Flumusic] getStorageStats failed: ${sanitizeErrorForLog(error)}',
        );
      }
    }
    if (_audioPlayer is MethodChannelNativeAudioPlayerBridge) {
      final (int, int)? audioCache = await _audioPlayer.getAudioCacheStats();
      if (audioCache != null) {
        _audioCacheUsedBytes = audioCache.$1;
        _audioCacheLimitBytes = audioCache.$2;
      }
    }
    _safeNotify();
  }

  Future<int> clearCacheScope(CacheClearScope scope) async {
    int cleared = 0;
    if (_gateway is RustFlumusicGateway) {
      cleared = (await _gateway.clearCache(scope: scope)).toInt();
    } else if (scope == CacheClearScope.lyrics ||
        scope == CacheClearScope.all) {
      cleared = await clearExpiredCache();
    }

    if ((scope == CacheClearScope.all ||
            scope == CacheClearScope.streamUrls) &&
        _audioPlayer is MethodChannelNativeAudioPlayerBridge) {
      await _audioPlayer.clearAudioCache();
    }
    if (scope == CacheClearScope.all || scope == CacheClearScope.lyrics) {
      _lyricsCache.clear();
      _lastClearedLyricsCount = cleared;
    }
    if (scope == CacheClearScope.all || scope == CacheClearScope.artwork) {
      _resolvedArtworkUrls.clear();
    }
    if (scope == CacheClearScope.all || scope == CacheClearScope.homeFeed) {
      _homeFeed = null;
    }
    if (scope == CacheClearScope.downloads) {
      _downloadsByTrackId.clear();
      _activeDownloadTrackIds.clear();
    }
    await refreshStorageStats();
    return cleared;
  }

  Future<String> exportRedactedDiagnostics() async {
    if (_gateway is RustFlumusicGateway) {
      return _gateway.exportRedactedDiagnostics();
    }
    return 'Flumusic Redacted Diagnostics\nBuffered entries: 0\n';
  }

  Future<DownloadedTrackInfo?> downloadTrack(
    Track track, {
    bool isAutoDownload = false,
  }) async {
    if (_gateway is! RustFlumusicGateway) return null;
    if (_activeDownloadTrackIds.contains(track.id)) {
      return _downloadsByTrackId[track.id];
    }

    final int nowMs = DateTime.now().millisecondsSinceEpoch;
    _activeDownloadTrackIds.add(track.id);
    _downloadsByTrackId[track.id] = DownloadedTrackInfo(
      track: track,
      status: DownloadStatus.downloading,
      progressPercent: 1,
      filePath: null,
      sizeBytes: BigInt.zero,
      isAutoDownload: isAutoDownload,
      downloadedAtEpochMs: BigInt.from(nowMs),
      lastPlayedAtEpochMs: BigInt.from(nowMs),
    );
    _safeNotify();

    try {
      final DownloadedTrackInfo completed = await _gateway.downloadTrackOffline(
        track: track,
        isAutoDownload: isAutoDownload,
      );
      if (_disposed) return completed;
      _downloadsByTrackId[track.id] = completed;
      unawaited(refreshStorageStats());
      return completed;
    } catch (error) {
      debugPrint(
        '[Flumusic] downloadTrackOffline failed: ${sanitizeErrorForLog(error)}',
      );
      if (!_disposed) {
        if (_downloadsByTrackId.containsKey(track.id)) {
          _downloadsByTrackId[track.id] = DownloadedTrackInfo(
            track: track,
            status: DownloadStatus.failed,
            progressPercent: 0,
            filePath: null,
            sizeBytes: BigInt.zero,
            isAutoDownload: isAutoDownload,
            downloadedAtEpochMs: BigInt.from(nowMs),
            lastPlayedAtEpochMs: BigInt.from(nowMs),
          );
        }
      }
      return null;
    } finally {
      _activeDownloadTrackIds.remove(track.id);
      _safeNotify();
    }
  }

  Future<bool> cancelDownload(TrackId trackId) async {
    bool cancelled = false;
    if (_gateway is RustFlumusicGateway) {
      cancelled = await _gateway.cancelTrackDownload(trackId: trackId);
    }
    _activeDownloadTrackIds.remove(trackId);
    _downloadsByTrackId.remove(trackId);
    _safeNotify();
    return cancelled;
  }

  Future<bool> deleteDownload(TrackId trackId) async {
    bool deleted = false;
    if (_gateway is RustFlumusicGateway) {
      deleted = await _gateway.deleteDownloadedTrack(trackId: trackId);
    }
    _activeDownloadTrackIds.remove(trackId);
    _downloadsByTrackId.remove(trackId);
    unawaited(refreshStorageStats());
    _safeNotify();
    return deleted;
  }

  Future<void> toggleDownloadTrack(Track track) async {
    switch (downloadStatusFor(track.id)) {
      case DownloadStatus.downloaded:
        await deleteDownload(track.id);
      case DownloadStatus.downloading:
        await cancelDownload(track.id);
      case DownloadStatus.available:
      case DownloadStatus.failed:
        await downloadTrack(track);
    }
  }

  Future<void> downloadTracksBatch(List<Track> tracks) async {
    for (final Track track in tracks) {
      if (_disposed) return;
      final DownloadStatus status = downloadStatusFor(track.id);
      if (status == DownloadStatus.downloaded ||
          status == DownloadStatus.downloading) {
        continue;
      }
      await downloadTrack(track);
    }
  }

  Future<void> runSmartDownloadMaintenance() async {
    if (_disposed ||
        _smartDownloadMaintenanceInFlight ||
        _gateway is! RustFlumusicGateway ||
        !_appPreferences.smartDownloadEnabled ||
        _appPreferences.offlineOnlyMode) {
      return;
    }
    _smartDownloadMaintenanceInFlight = true;
    try {
      final RustFlumusicGateway rustGateway = _gateway;
      await rustGateway.applySmartDownloadEviction();
      final SmartDownloadPlan plan = await rustGateway.planSmartDownloads();
      for (final Track candidate in plan.candidatesToDownload.take(3)) {
        if (_disposed || !_appPreferences.smartDownloadEnabled) {
          break;
        }
        await downloadTrack(candidate, isAutoDownload: true);
      }
      final List<DownloadedTrackInfo> refreshed =
          await rustGateway.listDownloadedTracks();
      if (!_disposed) {
        _downloadsByTrackId
          ..clear()
          ..addEntries(
            refreshed.map(
              (DownloadedTrackInfo info) =>
                  MapEntry<TrackId, DownloadedTrackInfo>(info.track.id, info),
            ),
          );
      }
      await refreshStorageStats();
    } catch (error) {
      debugPrint(
        '[Flumusic] runSmartDownloadMaintenance failed: ${sanitizeErrorForLog(error)}',
      );
    } finally {
      _smartDownloadMaintenanceInFlight = false;
    }
  }

  void setStreamingQuality(StreamingQualityOption option) {
    if (_selectedQuality == option) return;
    _selectedQuality = option;
    final AudioQuality mapped = _audioQualityFromStreamingOption(option);
    if (_gateway is RustFlumusicGateway) {
      unawaited(
        updateAppPreferences(
          _copyAppPreferences(audioQualityWifi: mapped),
        ),
      );
    } else {
      _appPreferences = _copyAppPreferences(audioQualityWifi: mapped);
      _safeNotify();
    }
  }

  Future<bool> setAppIcon(AppIconOption option) async {
    final bool updated = await _bridge.setAppIcon(option.iconKey);
    _selectedAppIcon = option;
    _safeNotify();
    return updated;
  }

  Future<bool> openBatteryOptimizationSettings() async {
    bool opened = false;
    if (_bridge is MethodChannelPlatformMediaBridge) {
      opened = await _bridge.openBatteryOptimizationSettings();
    }
    await refreshPowerSaveMode();
    return opened;
  }

  Future<void> refreshPowerSaveMode() async {
    _isPowerSaveMode = await _bridge.isPowerSaveMode();
    if (_bridge is MethodChannelPlatformMediaBridge) {
      _isIgnoringBatteryOptimizations =
          await _bridge.isIgnoringBatteryOptimizations();
    }
    _safeNotify();
  }

  void _notifyPlaybackOnly() {
    if (!_disposed) {
      _lastNotifiedDiscontinuity = _playbackDiscontinuity;
      _playbackStateRevision.value++;
    }
  }

  void _notifyLyricsOnly() {
    if (!_disposed) {
      _lastNotifiedDiscontinuity = _playbackDiscontinuity;
      _lyricsRevision.value++;
    }
  }

  void _notifySearchOnly() {
    if (!_disposed) {
      _searchRevision.value++;
    }
  }

  void _safeNotify() {
    if (!_disposed) {
      _lastNotifiedDiscontinuity = _playbackDiscontinuity;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _lyricsFontService.removeListener(_onLyricsFontServiceChanged);
    if (_ownsLyricsFontService) {
      _lyricsFontService.dispose();
    }
    _visualPreferencesService.removeListener(_onVisualPreferencesChanged);
    if (_ownsVisualPreferencesService) {
      _visualPreferencesService.dispose();
    }
    _searchDebounceTimer?.cancel();
    _deferredMetadataTimer?.cancel();
    _nextTrackPrefetchTimer?.cancel();
    _sleepTimer?.cancel();
    _eqDebounceTimer?.cancel();
    _positionMsNotifier.dispose();
    _playbackStateRevision.dispose();
    _lyricsRevision.dispose();
    _searchRevision.dispose();
    _sleepTimerLabelNotifier.dispose();
    _eqNotifier.dispose();
    unawaited(_playbackSub?.cancel());
    unawaited(_nativeAudioSub?.cancel());
    unawaited(_bridgeEventsSub?.cancel());
    super.dispose();
  }
}

/// Immutable snapshot of the parametric equalizer state exposed via
/// [FlumusicController.eqListenable].
class EqState {
  const EqState({
    required this.activeProfile,
    required this.profiles,
    required this.curveDb,
    this.isLoading = false,
    this.errorMessage,
  });

  final EqProfile activeProfile;
  final List<EqProfile> profiles;
  final List<double> curveDb;
  final bool isLoading;
  final String? errorMessage;

  EqState copyWith({
    EqProfile? activeProfile,
    List<EqProfile>? profiles,
    List<double>? curveDb,
    bool? isLoading,
    String? errorMessage,
    bool clearError = false,
  }) {
    return EqState(
      activeProfile: activeProfile ?? this.activeProfile,
      profiles: profiles ?? this.profiles,
      curveDb: curveDb ?? this.curveDb,
      isLoading: isLoading ?? this.isLoading,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}
