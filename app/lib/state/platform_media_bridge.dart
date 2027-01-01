import 'dart:async';

import 'package:flutter/services.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';

/// Typed native media and audio-focus events emitted by Android.
sealed class PlatformMediaEvent {
  const PlatformMediaEvent();
}

class PlatformPlayEvent extends PlatformMediaEvent {
  const PlatformPlayEvent();
}

class PlatformPauseEvent extends PlatformMediaEvent {
  const PlatformPauseEvent();
}

class PlatformNextEvent extends PlatformMediaEvent {
  const PlatformNextEvent();
}

class PlatformPreviousEvent extends PlatformMediaEvent {
  const PlatformPreviousEvent();
}

class PlatformBecomingNoisyEvent extends PlatformMediaEvent {
  const PlatformBecomingNoisyEvent();
}

class PlatformFocusLostEvent extends PlatformMediaEvent {
  const PlatformFocusLostEvent();
}

class PlatformFocusLostTransientEvent extends PlatformMediaEvent {
  const PlatformFocusLostTransientEvent();
}

class PlatformFocusDuckEvent extends PlatformMediaEvent {
  const PlatformFocusDuckEvent();
}

class PlatformFocusGainEvent extends PlatformMediaEvent {
  const PlatformFocusGainEvent();
}

class PlatformSeekToEvent extends PlatformMediaEvent {
  const PlatformSeekToEvent(this.positionMs);

  final BigInt positionMs;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is PlatformSeekToEvent &&
          runtimeType == other.runtimeType &&
          positionMs == other.positionMs;

  @override
  int get hashCode => positionMs.hashCode;
}

class PlatformOutputLatencyChangedEvent extends PlatformMediaEvent {
  const PlatformOutputLatencyChangedEvent(this.latencyMs);

  final int latencyMs;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is PlatformOutputLatencyChangedEvent &&
          runtimeType == other.runtimeType &&
          latencyMs == other.latencyMs;

  @override
  int get hashCode => latencyMs.hashCode;
}

/// Parses a raw platform event payload (PascalCase or snake_case) into a typed
/// [PlatformMediaEvent], returning `null` for unrecognized payloads.
PlatformMediaEvent? parsePlatformMediaEvent(dynamic raw) {
  String? type;
  Map<Object?, Object?>? payload;

  if (raw is String) {
    type = raw;
  } else if (raw is Map<Object?, Object?>) {
    payload = raw;
    final Object? rawType = raw['type'] ?? raw['event'];
    if (rawType is String) {
      type = rawType;
    }
  }

  if (type == null) {
    return null;
  }

  switch (type) {
    case 'Play':
    case 'play':
      return const PlatformPlayEvent();
    case 'Pause':
    case 'pause':
      return const PlatformPauseEvent();
    case 'Next':
    case 'next':
      return const PlatformNextEvent();
    case 'Previous':
    case 'previous':
      return const PlatformPreviousEvent();
    case 'BecomingNoisy':
    case 'becoming_noisy':
      return const PlatformBecomingNoisyEvent();
    case 'FocusLost':
    case 'focus_lost':
      return const PlatformFocusLostEvent();
    case 'FocusLostTransient':
    case 'focus_lost_transient':
      return const PlatformFocusLostTransientEvent();
    case 'FocusDuck':
    case 'focus_duck':
      return const PlatformFocusDuckEvent();
    case 'FocusGain':
    case 'focus_gain':
      return const PlatformFocusGainEvent();
    case 'SeekTo':
    case 'seek_to':
      final BigInt? pos = _parseBigInt(
        payload?['positionMs'] ?? payload?['position_ms'] ?? payload?['position'],
      );
      return pos != null ? PlatformSeekToEvent(pos) : null;
    case 'OutputLatencyChanged':
    case 'output_latency_ms':
    case 'output_latency_changed':
      final int? latency = _parseInt(
        payload?['output_latency_ms'] ??
            payload?['latencyMs'] ??
            payload?['latency_ms'],
      );
      return latency != null
          ? PlatformOutputLatencyChangedEvent(latency)
          : null;
    default:
      return null;
  }
}

BigInt? _parseBigInt(Object? value) {
  if (value is BigInt) return value;
  if (value is int) return BigInt.from(value);
  if (value is num) return BigInt.from(value.toInt());
  if (value is String) return BigInt.tryParse(value);
  return null;
}

int? _parseInt(Object? value) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value);
  return null;
}

/// Immutable descriptor for a user-picked local font file (`.ttf` / `.otf`).
class PickedFontFile {
  const PickedFontFile({
    required this.name,
    required this.path,
  });

  final String name;
  final String path;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is PickedFontFile &&
          runtimeType == other.runtimeType &&
          name == other.name &&
          path == other.path;

  @override
  int get hashCode => Object.hash(name, path);
}

/// Platform bridge for Android foreground service projection, audio focus,
/// power-save status, and app data directory discovery.
abstract class PlatformMediaBridge {
  Future<String?> getAppDataDir();

  Future<bool> isPowerSaveMode();

  Future<void> updatePlaybackProjection(
    PlaybackState state, {
    bool manageAudioFocus = true,
  });

  Future<void> stopPlaybackService();

  Future<bool> requestAudioFocus();

  Future<void> abandonAudioFocus();

  Future<String> getAppIcon();

  Future<bool> setAppIcon(String iconKey);

  Future<PickedFontFile?> pickFontFile();

  Stream<PlatformMediaEvent> get events;
}

/// [PlatformMediaBridge] implementation backed by Flutter platform channels.
class MethodChannelPlatformMediaBridge implements PlatformMediaBridge {
  MethodChannelPlatformMediaBridge({
    MethodChannel? controlChannel,
    EventChannel? eventsChannel,
  })  : _controlChannel =
            controlChannel ?? const MethodChannel('com.flumusic.app/media_control'),
        _eventsChannel =
            eventsChannel ?? const EventChannel('com.flumusic.app/media_events');

  final MethodChannel _controlChannel;
  final EventChannel _eventsChannel;

  @override
  Future<String?> getAppDataDir() async {
    try {
      return await _controlChannel.invokeMethod<String>('getAppDataDir');
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  @override
  Future<bool> isPowerSaveMode() async {
    try {
      final bool? result =
          await _controlChannel.invokeMethod<bool>('isPowerSaveMode');
      return result ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  /// Queries Android `Build.VERSION.SDK_INT` for shader capability gating.
  /// Returns `null` on non-Android platforms or when unsupported.
  Future<int?> getAndroidSdkInt() async {
    try {
      return await _controlChannel.invokeMethod<int>('getAndroidSdkInt');
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Queries Android `PowerManager.isIgnoringBatteryOptimizations(packageName)`.
  /// Returns `null` on non-Android platforms or when unsupported.
  Future<bool?> isIgnoringBatteryOptimizations() async {
    try {
      return await _controlChannel
          .invokeMethod<bool>('isIgnoringBatteryOptimizations');
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Opens Android's battery optimization settings screen for this app.
  Future<bool> openBatteryOptimizationSettings() async {
    try {
      final bool? result = await _controlChannel
          .invokeMethod<bool>('openBatteryOptimizationSettings');
      return result ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  @override
  Future<void> updatePlaybackProjection(
    PlaybackState state, {
    bool manageAudioFocus = true,
  }) async {
    try {
      await _controlChannel.invokeMethod<void>(
        'updatePlaybackProjection',
        <String, Object?>{
          'title': state.currentTrack?.title ?? '',
          'artist': state.currentTrack?.artist ?? '',
          'album': state.currentTrack?.album ?? '',
          'durationMs': state.durationMs.toInt(),
          'positionMs': state.positionMs.toInt(),
          'artworkUrl': state.currentTrack?.artworkUrl ?? '',
          'isPlaying': state.status == PlaybackStatus.playing,
          'status': _statusLabel(state.status),
          'manageAudioFocus': manageAudioFocus,
        },
      );
    } on MissingPluginException {
      // No-op on non-Android hosts and widget tests.
    } on PlatformException {
      // Ignore projection errors so playback continues uninterrupted.
    }
  }

  @override
  Future<void> stopPlaybackService() async {
    try {
      await _controlChannel.invokeMethod<void>('stopPlaybackService');
    } on MissingPluginException {
      // No-op on non-Android hosts and widget tests.
    } on PlatformException {
      // Ignore stop errors.
    }
  }

  @override
  Future<bool> requestAudioFocus() async {
    try {
      final bool? granted =
          await _controlChannel.invokeMethod<bool>('requestAudioFocus');
      return granted ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  @override
  Future<void> abandonAudioFocus() async {
    try {
      await _controlChannel.invokeMethod<void>('abandonAudioFocus');
    } on MissingPluginException {
      // No-op on non-Android hosts and widget tests.
    } on PlatformException {
      // Ignore focus abandon errors.
    }
  }

  @override
  Future<String> getAppIcon() async {
    try {
      final String? result =
          await _controlChannel.invokeMethod<String>('getAppIcon');
      return result ?? 'vinyl';
    } on MissingPluginException {
      return 'vinyl';
    } on PlatformException {
      return 'vinyl';
    }
  }

  @override
  Future<bool> setAppIcon(String iconKey) async {
    try {
      final bool? result = await _controlChannel.invokeMethod<bool>(
        'setAppIcon',
        <String, Object?>{'icon': iconKey},
      );
      return result ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  @override
  Future<PickedFontFile?> pickFontFile() async {
    try {
      final Map<Object?, Object?>? result =
          await _controlChannel.invokeMapMethod<Object?, Object?>(
        'pickFontFile',
      );
      if (result == null) {
        return null;
      }
      final Object? rawPath = result['path'];
      final Object? rawName = result['name'];
      if (rawPath is! String || rawPath.trim().isEmpty) {
        return null;
      }
      final String name = (rawName is String && rawName.trim().isNotEmpty)
          ? rawName.trim()
          : rawPath.split(RegExp(r'[/\\]')).last;
      return PickedFontFile(name: name, path: rawPath.trim());
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  @override
  Stream<PlatformMediaEvent> get events => _eventsChannel
      .receiveBroadcastStream()
      .handleError(
        (Object _) {},
        test: (dynamic error) =>
            error is MissingPluginException || error is PlatformException,
      )
      .map(parsePlatformMediaEvent)
      .where((PlatformMediaEvent? event) => event != null)
      .cast<PlatformMediaEvent>();

  String _statusLabel(PlaybackStatus status) {
    return switch (status) {
      PlaybackStatus.idle => 'Idle',
      PlaybackStatus.loading => 'Loading',
      PlaybackStatus.buffering => 'Buffering',
      PlaybackStatus.playing => 'Playing',
      PlaybackStatus.paused => 'Paused',
      PlaybackStatus.ended => 'Ended',
      PlaybackStatus.error => 'Error',
    };
  }
}
