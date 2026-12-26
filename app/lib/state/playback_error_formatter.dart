import '../src/rust/third_party/flumusic_core/domain/error.dart';

/// Canonical English UI error messages matching the existing strings in `app/lib/`.
const String defaultPlaybackErrorMessage =
    'Unable to play this track right now. Please try again.';
const String defaultSearchErrorMessage =
    'Could not complete your search. Check your connection and retry.';
const String defaultLyricsErrorMessage =
    'Could not load synchronized lyrics. Playback continues uninterrupted.';
const String defaultLibraryErrorMessage =
    'Failed to read your local library. Please retry.';

/// Mirrors the 11 variants of Rust `flumusic_core::domain::error::PlaybackError`.
///
/// The generated FRB binding (`error.dart`) currently exposes `PlaybackError` as
/// an opaque `RustOpaqueInterface`, so Dart cannot destructure variants directly
/// without regenerating Rust FFI bindings.
enum PlaybackErrorKind {
  networkUnavailable,
  streamExpired,
  sourceResolutionFailed,
  rateLimited,
  decodeFailed,
  audioOutputUnavailable,
  audioFocusDenied,
  invalidQueueIndex,
  storageFailure,
  lyricsUnavailable,
  internalInvariantViolation,
}

final RegExp _instanceOfPattern = RegExp(r"\bInstance of\b", caseSensitive: false);
final RegExp _urlPattern = RegExp(r'https?://[^\s\)\],;"' "'" r']+');
final RegExp _bearerPattern = RegExp(r'\bbearer\s+[^\s\)\],;]+', caseSensitive: false);
final RegExp _secretParamPattern = RegExp(
  r'\b(token|api[_-]?key|key|sig|signature|cookie|authorization|password|secret)\s*[=:]\s*[^\s&,\)\];]+',
  caseSensitive: false,
);
final RegExp _retryAfterMsPattern = RegExp(
  r'retry\s+after\s+(\d+)\s*ms',
  caseSensitive: false,
);
final RegExp _decodeCodecPattern = RegExp(
  r'decode\s+failed\s*\(([a-z0-9_]+)\)',
  caseSensitive: false,
);
final RegExp _anyhowWrapperPattern = RegExp(
  r'^AnyhowException\((.*)\)$',
  dotAll: true,
);
final RegExp _exceptionPrefixPattern = RegExp(r'^(Exception|Error):\s*');

/// Formats a known [PlaybackErrorKind] into a user-facing message.
String formatPlaybackErrorKind(
  PlaybackErrorKind kind, {
  int? retryAfterMs,
  String? codec,
}) {
  switch (kind) {
    case PlaybackErrorKind.networkUnavailable:
      return 'No network connection available. Check your internet and try again.';
    case PlaybackErrorKind.streamExpired:
      return 'The audio stream expired. Please retry to reload this track.';
    case PlaybackErrorKind.sourceResolutionFailed:
      return 'Could not load this track from the source. Try another track or retry.';
    case PlaybackErrorKind.rateLimited:
      if (retryAfterMs != null && retryAfterMs > 0) {
        final int seconds = (retryAfterMs / 1000).ceil();
        return 'Too many requests to the music provider. Please wait ${seconds}s and try again.';
      }
      return 'Too many requests to the music provider. Please wait a moment and try again.';
    case PlaybackErrorKind.decodeFailed:
      final String? trimmedCodec = codec?.trim();
      if (trimmedCodec != null && trimmedCodec.isNotEmpty) {
        return 'Could not decode the audio stream ($trimmedCodec). Try skipping to the next track.';
      }
      return 'Could not decode the audio stream. Try skipping to the next track.';
    case PlaybackErrorKind.audioOutputUnavailable:
      return 'Audio output is unavailable. Check your speakers or headphones and retry.';
    case PlaybackErrorKind.audioFocusDenied:
      return 'Another app is currently using audio. Tap play to try again.';
    case PlaybackErrorKind.invalidQueueIndex:
      return 'The selected track position is no longer valid in the queue.';
    case PlaybackErrorKind.storageFailure:
      return 'Could not access local storage. Check available space and try again.';
    case PlaybackErrorKind.lyricsUnavailable:
      return 'Synchronized lyrics are not available for this track.';
    case PlaybackErrorKind.internalInvariantViolation:
      return 'An unexpected playback error occurred. Please retry.';
  }
}

/// Converts a [PlaybackError] (opaque FRB type) or general thrown error into a
/// concise, human-readable message suitable for UI display.
///
/// Never returns `Instance of 'PlaybackErrorImpl'` or other opaque object
/// strings, and redacts URLs/secrets before returning fallback detail text.
String formatPlaybackError(
  Object? error, {
  String fallback = defaultPlaybackErrorMessage,
}) {
  if (error == null) {
    return fallback;
  }

  // Never call .toString() on the opaque FRB PlaybackError wrapper, as it
  // produces "Instance of 'PlaybackErrorImpl'".
  if (error is PlaybackError) {
    return fallback;
  }

  final String raw = _unwrapExceptionText(error.toString());
  if (raw.isEmpty || _instanceOfPattern.hasMatch(raw)) {
    return fallback;
  }

  final String? matched = _matchPlaybackErrorText(raw);
  if (matched != null) {
    return matched;
  }

  final String cleaned = _redactSensitive(raw).trim();
  if (cleaned.isEmpty || _instanceOfPattern.hasMatch(cleaned)) {
    return fallback;
  }
  return cleaned;
}

/// Formats an error originating from search operations.
String formatSearchError(Object? error) =>
    formatPlaybackError(error, fallback: defaultSearchErrorMessage);

/// Formats an error originating from lyrics lookup operations.
String formatLyricsError(Object? error) =>
    formatPlaybackError(error, fallback: defaultLyricsErrorMessage);

/// Formats an error originating from local library/storage operations.
String formatLibraryError(Object? error) =>
    formatPlaybackError(error, fallback: defaultLibraryErrorMessage);

/// Produces a safe single-line diagnostic string for `debugPrint` logging,
/// redacting URLs, tokens, headers, and opaque `Instance of` strings.
String sanitizeErrorForLog(Object? error) {
  if (error == null) {
    return 'none';
  }
  if (error is PlaybackError) {
    return 'opaque PlaybackError';
  }
  final String raw = _unwrapExceptionText(error.toString());
  if (raw.isEmpty) {
    return error.runtimeType.toString();
  }
  if (_instanceOfPattern.hasMatch(raw)) {
    return 'opaque ${error.runtimeType}';
  }
  return _redactSensitive(raw).replaceAll(RegExp(r'\s+'), ' ').trim();
}

String _unwrapExceptionText(String input) {
  String current = input.trim();
  final RegExpMatch? anyhowMatch = _anyhowWrapperPattern.firstMatch(current);
  if (anyhowMatch != null) {
    current = (anyhowMatch.group(1) ?? '').trim();
  }
  current = current.replaceFirst(_exceptionPrefixPattern, '').trim();
  return current;
}

String _redactSensitive(String input) {
  return input
      .replaceAll(_urlPattern, '[redacted-url]')
      .replaceAll(_bearerPattern, 'Bearer [redacted]')
      .replaceAllMapped(
        _secretParamPattern,
        (Match m) => '${m.group(1)}=[redacted]',
      );
}

String? _matchPlaybackErrorText(String text) {
  final String lower = text.toLowerCase();

  if (lower.contains('network unavailable') ||
      lower.contains('networkunavailable')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.networkUnavailable);
  }
  if (lower.contains('stream expired') || lower.contains('streamexpired')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.streamExpired);
  }
  if (lower.contains('source resolution failed') ||
      lower.contains('sourceresolutionfailed')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.sourceResolutionFailed);
  }
  if (lower.contains('rate limited') || lower.contains('ratelimited')) {
    final RegExpMatch? retryMatch = _retryAfterMsPattern.firstMatch(text);
    final int? retryMs =
        retryMatch != null ? int.tryParse(retryMatch.group(1)!) : null;
    return formatPlaybackErrorKind(
      PlaybackErrorKind.rateLimited,
      retryAfterMs: retryMs,
    );
  }
  if (lower.contains('decode failed') || lower.contains('decodefailed')) {
    final RegExpMatch? codecMatch = _decodeCodecPattern.firstMatch(text);
    final String? codec = codecMatch?.group(1)?.toUpperCase();
    return formatPlaybackErrorKind(
      PlaybackErrorKind.decodeFailed,
      codec: codec,
    );
  }
  if (lower.contains('audio output unavailable') ||
      lower.contains('audiooutputunavailable')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.audioOutputUnavailable);
  }
  if (lower.contains('audio focus denied') ||
      lower.contains('audiofocusdenied')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.audioFocusDenied);
  }
  if (lower.contains('invalid queue index') ||
      lower.contains('invalidqueueindex')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.invalidQueueIndex);
  }
  if (lower.contains('storage failure') || lower.contains('storagefailure')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.storageFailure);
  }
  if (lower.contains('lyrics unavailable') ||
      lower.contains('lyricsunavailable')) {
    return formatPlaybackErrorKind(PlaybackErrorKind.lyricsUnavailable);
  }
  if (lower.contains('internal invariant violation') ||
      lower.contains('internalinvariantviolation')) {
    return formatPlaybackErrorKind(
      PlaybackErrorKind.internalInvariantViolation,
    );
  }

  return null;
}
