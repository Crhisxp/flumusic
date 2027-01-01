import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';

import '../src/rust/third_party/flumusic_core/audio/dsp.dart';
import '../src/rust/third_party/flumusic_core/domain/types.dart';

/// Immutable playback snapshot emitted by the Android Media3/ExoPlayer bridge.
class NativeAudioPlayerEvent {
  const NativeAudioPlayerEvent({
    required this.status,
    required this.positionMs,
    required this.bufferedMs,
    required this.durationMs,
    this.errorMessage,
    this.httpStatusCode,
    this.errorCode,
    this.isRecoverableSourceError = false,
    this.hasLoadedMedia,
  });

  final PlaybackStatus status;
  final int positionMs;
  final int bufferedMs;
  final int durationMs;
  final String? errorMessage;
  final int? httpStatusCode;
  final String? errorCode;
  final bool isRecoverableSourceError;
  final bool? hasLoadedMedia;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is NativeAudioPlayerEvent &&
          runtimeType == other.runtimeType &&
          status == other.status &&
          positionMs == other.positionMs &&
          bufferedMs == other.bufferedMs &&
          durationMs == other.durationMs &&
          errorMessage == other.errorMessage &&
          httpStatusCode == other.httpStatusCode &&
          errorCode == other.errorCode &&
          isRecoverableSourceError == other.isRecoverableSourceError &&
          hasLoadedMedia == other.hasLoadedMedia;

  @override
  int get hashCode => Object.hash(
        status,
        positionMs,
        bufferedMs,
        durationMs,
        errorMessage,
        httpStatusCode,
        errorCode,
        isRecoverableSourceError,
        hasLoadedMedia,
      );

  @override
  String toString() =>
      'NativeAudioPlayerEvent(status: $status, positionMs: $positionMs, '
      'bufferedMs: $bufferedMs, durationMs: $durationMs, '
      'httpStatusCode: $httpStatusCode, errorCode: $errorCode, '
      'isRecoverableSourceError: $isRecoverableSourceError, '
      'hasLoadedMedia: $hasLoadedMedia, errorMessage: $errorMessage)';
}

/// Parses a raw event map from `com.flumusic.app/audio_engine_events` into a
/// typed [NativeAudioPlayerEvent], returning `null` for unrecognized payloads.
NativeAudioPlayerEvent? parseNativeAudioPlayerEvent(dynamic raw) {
  if (raw is! Map<Object?, Object?>) {
    return null;
  }

  final Object? rawStatus = raw['status'];
  if (rawStatus is! String) {
    return null;
  }

  final PlaybackStatus? status = _parsePlaybackStatus(rawStatus);
  if (status == null) {
    return null;
  }

  final int positionMs = _parseNonNegativeInt(raw['positionMs']);
  final int bufferedMs = _parseNonNegativeInt(raw['bufferedMs']);
  final int durationMs = _parseNonNegativeInt(raw['durationMs']);

  final Object? rawError = raw['errorMessage'];
  final String? errorMessage = (rawError is String && rawError.trim().isNotEmpty)
      ? rawError.trim()
      : null;

  final int? httpStatusCode = _parseNullableInt(raw['httpStatusCode']);
  final Object? rawErrorCode = raw['errorCode'];
  final String? errorCode =
      (rawErrorCode is String && rawErrorCode.trim().isNotEmpty)
          ? rawErrorCode.trim()
          : null;
  final bool isRecoverableSourceError =
      raw['isRecoverableSourceError'] == true;
  final Object? rawHasLoadedMedia = raw['hasLoadedMedia'];
  final bool? hasLoadedMedia =
      rawHasLoadedMedia is bool ? rawHasLoadedMedia : null;

  return NativeAudioPlayerEvent(
    status: status,
    positionMs: positionMs,
    bufferedMs: bufferedMs,
    durationMs: durationMs,
    errorMessage: errorMessage,
    httpStatusCode: httpStatusCode,
    errorCode: errorCode,
    isRecoverableSourceError: isRecoverableSourceError,
    hasLoadedMedia: hasLoadedMedia,
  );
}

PlaybackStatus? _parsePlaybackStatus(String raw) {
  switch (raw.trim().toLowerCase()) {
    case 'idle':
      return PlaybackStatus.idle;
    case 'loading':
      return PlaybackStatus.loading;
    case 'buffering':
      return PlaybackStatus.buffering;
    case 'playing':
      return PlaybackStatus.playing;
    case 'paused':
      return PlaybackStatus.paused;
    case 'ended':
      return PlaybackStatus.ended;
    case 'error':
      return PlaybackStatus.error;
    default:
      return null;
  }
}

int _parseNonNegativeInt(Object? value) {
  final int parsed = _parseNullableInt(value) ?? 0;
  return parsed < 0 ? 0 : parsed;
}

int? _parseNullableInt(Object? value) {
  if (value is int) return value;
  if (value is BigInt) return value.toInt();
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value.trim());
  return null;
}

/// Bridge abstraction for platform-native audio playback (Android Media3/ExoPlayer).
abstract class NativeAudioPlayerBridge {
  Future<bool> isSupported();

  Future<NativeAudioPlayerEvent?> getState();

  Future<void> loadAndPlay({
    required String url,
    required Map<String, String> headers,
    required int startPositionMs,
    required Track metadata,
    String? mimeType,
    String ipMode = 'auto',
    String? winningClient,
    bool autoPlay = true,
  });

  Future<void> play();

  Future<void> pause();

  Future<void> stop();

  Future<void> seekTo(int positionMs);

  Future<void> setVolume(double volume);

  Stream<NativeAudioPlayerEvent> get events;
}

/// [NativeAudioPlayerBridge] backed by Flutter platform channels talking to
/// Android's `FlumusicAudioBridge` (`Media3 / ExoPlayer`).
class MethodChannelNativeAudioPlayerBridge implements NativeAudioPlayerBridge {
  MethodChannelNativeAudioPlayerBridge({
    MethodChannel? methodChannel,
    EventChannel? eventsChannel,
    bool? checkPlatformChannelOverride,
  })  : _methodChannel =
            methodChannel ?? const MethodChannel('com.flumusic.app/audio_engine'),
        _eventsChannel = eventsChannel ??
            const EventChannel('com.flumusic.app/audio_engine_events'),
        _checkPlatformChannelOverride = checkPlatformChannelOverride;

  final MethodChannel _methodChannel;
  final EventChannel _eventsChannel;
  final bool? _checkPlatformChannelOverride;

  @override
  Future<bool> isSupported() async {
    final bool shouldProbeChannel =
        _checkPlatformChannelOverride ?? (!kIsWeb && Platform.isAndroid);
    if (!shouldProbeChannel) {
      return false;
    }
    try {
      final bool? supported =
          await _methodChannel.invokeMethod<bool>('isSupported');
      return supported ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  @override
  Future<NativeAudioPlayerEvent?> getState() async {
    try {
      final dynamic raw = await _methodChannel.invokeMethod<dynamic>('getState');
      return parseNativeAudioPlayerEvent(raw);
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  @override
  Future<void> loadAndPlay({
    required String url,
    required Map<String, String> headers,
    required int startPositionMs,
    required Track metadata,
    String? mimeType,
    String ipMode = 'auto',
    String? winningClient,
    bool autoPlay = true,
  }) async {
    await _methodChannel.invokeMethod<void>(
      'loadAndPlay',
      <String, Object?>{
        'url': url,
        'headers': headers,
        'startPositionMs': startPositionMs < 0 ? 0 : startPositionMs,
        'mimeType': mimeType,
        'ipMode': ipMode,
        'winningClient': winningClient,
        'autoPlay': autoPlay,
        'metadata': <String, Object?>{
          'trackId': metadata.id.externalId,
          'title': metadata.title,
          'artist': metadata.artist,
          'album': metadata.album,
          'artworkUrl': metadata.artworkUrl,
          'durationMs': metadata.durationMs.toInt(),
        },
      },
    );
  }

  Future<(int usedBytes, int limitBytes)?> getAudioCacheStats() async {
    try {
      final dynamic raw =
          await _methodChannel.invokeMethod<dynamic>('getAudioCacheStats');
      if (raw is Map<Object?, Object?>) {
        final int used = _parseNonNegativeInt(raw['usedBytes']);
        final int limit = _parseNonNegativeInt(raw['limitBytes']);
        return (used, limit);
      }
      return null;
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  Future<int> clearAudioCache() async {
    try {
      final dynamic raw =
          await _methodChannel.invokeMethod<dynamic>('clearAudioCache');
      return _parseNonNegativeInt(raw);
    } on MissingPluginException {
      return 0;
    } on PlatformException {
      return 0;
    }
  }

  Future<void> setAudioCacheLimitMb(int limitMb) async {
    try {
      await _methodChannel.invokeMethod<void>(
        'setAudioCacheLimitMb',
        <String, Object?>{'limitMb': limitMb},
      );
    } on MissingPluginException {
      return;
    } on PlatformException {
      return;
    }
  }

  @override
  Future<void> play() async {
    await _methodChannel.invokeMethod<void>('play');
  }

  @override
  Future<void> pause() async {
    await _methodChannel.invokeMethod<void>('pause');
  }

  @override
  Future<void> stop() async {
    await _methodChannel.invokeMethod<void>('stop');
  }

  @override
  Future<void> seekTo(int positionMs) async {
    await _methodChannel.invokeMethod<void>(
      'seekTo',
      <String, Object?>{'positionMs': positionMs < 0 ? 0 : positionMs},
    );
  }

  @override
  Future<void> setVolume(double volume) async {
    await _methodChannel.invokeMethod<void>(
      'setVolume',
      <String, Object?>{'volume': volume.clamp(0.0, 1.0)},
    );
  }

  /// Linearly fades volume down to 0 over [durationMs], pauses playback, and
  /// restores the prior volume level for the next resume.
  Future<void> fadeOutAndPause({int durationMs = 12000}) async {
    try {
      await _methodChannel.invokeMethod<void>(
        'fadeOutAndPause',
        <String, Object?>{'durationMs': durationMs},
      );
    } on MissingPluginException {
      return;
    } on PlatformException {
      return;
    }
  }

  /// Cancels any active sleep-timer fade-out and restores the user volume.
  Future<void> cancelFadeOut() async {
    try {
      await _methodChannel.invokeMethod<void>('cancelFadeOut');
    } on MissingPluginException {
      return;
    } on PlatformException {
      return;
    }
  }

  /// Pushes the active parametric EQ profile to the Android ExoPlayer
  /// `FlumusicEqAudioProcessor` so changes are audible immediately.
  Future<void> applyEqProfile(EqProfile profile) async {
    try {
      await _methodChannel.invokeMethod<void>(
        'applyEqProfile',
        <String, Object?>{
          'enabled': profile.enabled,
          'preampDb': profile.preampDb,
          'limiterEnabled': profile.limiterEnabled,
          'bands': profile.bands
              .map(
                (EqBand b) => <String, Object?>{
                  'enabled': b.enabled,
                  'filterType': b.filterType.name,
                  'freqHz': b.freqHz,
                  'gainDb': b.gainDb,
                  'q': b.q,
                },
              )
              .toList(growable: false),
        },
      );
    } on MissingPluginException {
      return;
    } on PlatformException {
      return;
    }
  }

  @override
  Stream<NativeAudioPlayerEvent> get events => _eventsChannel
      .receiveBroadcastStream()
      .handleError(
        (Object _) {},
        test: (dynamic error) =>
            error is MissingPluginException || error is PlatformException,
      )
      .map(parseNativeAudioPlayerEvent)
      .where((NativeAudioPlayerEvent? event) => event != null)
      .cast<NativeAudioPlayerEvent>();
}
