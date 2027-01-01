import 'dart:async';
import 'dart:ui' as ui show LineMetrics;

// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
import 'package:flutter/foundation.dart' show ValueListenable;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show ScrollDirection;
import 'package:flutter/scheduler.dart' show Ticker;

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/album_palette_service.dart';
import '../state/visual_preferences_service.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/artwork_image.dart';
import '../widgets/dynamic_artwork_background.dart';
import '../widgets/player_controls.dart';
import '../widgets/state_views.dart';

/// Minimum silence/instrumental duration required to render the 3-dot break
/// indicator (`• • •`).
const int kInstrumentalGapThresholdMs = 4000;

/// Auto-scroll pause duration after manual user scrolling.
const Duration kLyricsManualScrollPauseDuration = Duration(milliseconds: 3500);

/// Damped auto-scroll transition duration for anchoring the active lyric line.
const Duration kLyricsAutoScrollDuration = Duration(milliseconds: 360);

final RegExp _enhancedLrcTagPattern =
    RegExp(r'<(\d{1,3}):(\d{2})(?:\.(\d{1,3}))?>');

/// Parsed word timing used for progressive Enhanced LRC highlighting.
class ParsedLyricWord {
  const ParsedLyricWord({
    required this.startMs,
    required this.endMs,
    required this.text,
  });

  final int startMs;
  final int endMs;
  final String text;
}

/// Detected instrumental gap (> [kInstrumentalGapThresholdMs]) before a line.
class InstrumentalGap {
  const InstrumentalGap({
    required this.startMs,
    required this.endMs,
    required this.beforeLineIndex,
  });

  final int startMs;
  final int endMs;
  final int beforeLineIndex;

  int get durationMs => endMs - startMs;
}

int _parseTagTimestampMs(RegExpMatch match) {
  final int minutes = int.parse(match.group(1)!);
  final int seconds = int.parse(match.group(2)!);
  final String? frac = match.group(3);
  int millis = 0;
  if (frac != null && frac.isNotEmpty) {
    if (frac.length == 1) {
      millis = int.parse(frac) * 100;
    } else if (frac.length == 2) {
      millis = int.parse(frac) * 10;
    } else {
      millis = int.parse(frac.substring(0, 3));
    }
  }
  return (minutes * 60 + seconds) * 1000 + millis;
}

/// Strips inline Enhanced LRC tags (`<mm:ss.xx>`) from [rawText].
String stripEnhancedLrcTags(String rawText) {
  return rawText
      .replaceAll(_enhancedLrcTagPattern, '')
      .replaceAll(RegExp(r'\s+'), ' ')
      .trim();
}

const String _closingPunctuationChars = '.,!?;:)]}\'"’”»';
const String _openingPunctuationChars = '([¡¿-«“‘';

bool _isCjkCodePoint(int rune) {
  return (rune >= 0x3000 && rune <= 0x30FF) || // CJK punct, Hiragana, Katakana
      (rune >= 0x3400 && rune <= 0x4DBF) || // CJK Unified Ext A
      (rune >= 0x4E00 && rune <= 0x9FFF) || // CJK Unified Ideographs
      (rune >= 0xAC00 && rune <= 0xD7AF) || // Hangul Syllables
      (rune >= 0xF900 && rune <= 0xFAFF) || // CJK Compatibility Ideographs
      (rune >= 0xFF00 && rune <= 0xFFEF); // Halfwidth/Fullwidth Forms
}

bool _startsWithClosingPunctuation(String text) {
  if (text.isEmpty) return false;
  return _closingPunctuationChars.contains(text[0]);
}

bool _endsWithOpeningPunctuation(String text) {
  if (text.isEmpty) return false;
  return _openingPunctuationChars.contains(text[text.length - 1]);
}

bool _hasWhitespace(String value) => value.contains(RegExp(r'\s'));

int? _findCoreMatch(String source, String core, int startOffset) {
  if (core.isEmpty || startOffset > source.length) {
    return null;
  }
  final int exact = source.indexOf(core, startOffset);
  if (exact >= 0) {
    return exact;
  }
  return source.toLowerCase().indexOf(core.toLowerCase(), startOffset);
}

/// Normalizes inter-word spacing for Enhanced LRC / karaoke word timings.
///
/// - Preserves existing spaces and collapses repeated whitespace to `' '`.
/// - Repairs legacy SQLite-cached word lists whose tokens were trimmed without
///   trailing spaces by injecting `' '` between adjacent words when appropriate.
/// - Respects closing/opening punctuation, CJK characters, and glued syllables
///   indicated by [fullLineText].
/// - Ensures the first word has no leading space, the last word has no trailing
///   space, and any leading space is moved to the trailing end of the previous
///   word to avoid phantom spaces on line wraps.
List<ParsedLyricWord> normalizeKaraokeWordSpacing(
  List<ParsedLyricWord> words, {
  String? fullLineText,
}) {
  if (words.isEmpty) {
    return const <ParsedLyricWord>[];
  }

  final List<({ParsedLyricWord word, String core})> tokens =
      <({ParsedLyricWord word, String core})>[];
  final List<bool> explicitSpaceAfter = <bool>[];
  bool pendingSpace = false;

  for (final ParsedLyricWord raw in words) {
    final String collapsed = raw.text.replaceAll(RegExp(r'\s+'), ' ');
    final bool hasLeading = collapsed.startsWith(' ');
    final bool hasTrailing = collapsed.endsWith(' ');
    final String core = collapsed.trim();

    if (core.isEmpty) {
      if (collapsed.isNotEmpty) {
        pendingSpace = true;
      }
      continue;
    }

    if (tokens.isNotEmpty && (pendingSpace || hasLeading)) {
      explicitSpaceAfter[explicitSpaceAfter.length - 1] = true;
    }
    tokens.add((word: raw, core: core));
    explicitSpaceAfter.add(hasTrailing);
    pendingSpace = false;
  }

  if (tokens.isEmpty) {
    return const <ParsedLyricWord>[];
  }

  final String? lineRef =
      fullLineText != null && fullLineText.trim().isNotEmpty
          ? fullLineText.trim()
          : null;
  int refCursor = 0;

  final List<ParsedLyricWord> normalized = <ParsedLyricWord>[];
  for (int i = 0; i < tokens.length; i++) {
    final ({ParsedLyricWord word, String core}) current = tokens[i];
    final bool isLast = i == tokens.length - 1;

    if (isLast) {
      normalized.add(
        ParsedLyricWord(
          startMs: current.word.startMs,
          endMs: current.word.endMs,
          text: current.core,
        ),
      );
      break;
    }

    final ({ParsedLyricWord word, String core}) next = tokens[i + 1];
    bool appendSpace = explicitSpaceAfter[i];

    bool? refHasSpace;
    if (lineRef != null) {
      final int? curIdx = _findCoreMatch(lineRef, current.core, refCursor);
      if (curIdx != null) {
        final int curEnd = curIdx + current.core.length;
        final int? nextIdx = _findCoreMatch(lineRef, next.core, curEnd);
        if (nextIdx != null) {
          final String gap = lineRef.substring(curEnd, nextIdx);
          if (gap.isEmpty) {
            refHasSpace = false;
          } else if (gap.trim().isEmpty && _hasWhitespace(gap)) {
            refHasSpace = true;
          }
          refCursor = curEnd;
        } else {
          refCursor = curEnd;
        }
      }
    }

    if (!appendSpace) {
      if (refHasSpace != null) {
        appendSpace = refHasSpace;
      } else if (_endsWithOpeningPunctuation(current.core) ||
          _startsWithClosingPunctuation(next.core)) {
        appendSpace = false;
      } else if (_isCjkCodePoint(current.core.runes.last) ||
          _isCjkCodePoint(next.core.runes.first)) {
        appendSpace = false;
      } else {
        appendSpace = true;
      }
    }

    normalized.add(
      ParsedLyricWord(
        startMs: current.word.startMs,
        endMs: current.word.endMs,
        text: appendSpace ? '${current.core} ' : current.core,
      ),
    );
  }

  return normalized;
}

/// Extracts progressive word timings from [line.words] or inline Enhanced LRC
/// timestamps (`<mm:ss.xx>` / `<mm:ss.xxx>`) in [line.text].
///
/// Returns `null` for standard line-synced LRCLIB lyrics so they render cleanly
/// without artificial word-by-word staggering.
List<ParsedLyricWord>? resolveEnhancedWords(LyricsLine line) {
  final String fullLineText = stripEnhancedLrcTags(line.text);
  final List<LyricsWord>? structured = line.words;
  if (structured != null && structured.isNotEmpty) {
    final List<ParsedLyricWord> rawWords = structured
        .map(
          (LyricsWord w) => ParsedLyricWord(
            startMs: w.startMs.toInt(),
            endMs: w.endMs.toInt() > w.startMs.toInt()
                ? w.endMs.toInt()
                : w.startMs.toInt() + 1,
            text: w.text,
          ),
        )
        .toList(growable: false);
    return normalizeKaraokeWordSpacing(rawWords, fullLineText: fullLineText);
  }

  final List<RegExpMatch> matches =
      _enhancedLrcTagPattern.allMatches(line.text).toList(growable: false);
  if (matches.isEmpty) {
    return null;
  }

  final List<(int, String)> rawSegments = <(int, String)>[];
  final int lineStartMs = line.startMs.toInt();

  if (matches.first.start > 0) {
    final String leading =
        line.text.substring(0, matches.first.start).trimLeft();
    if (leading.trim().isNotEmpty) {
      rawSegments.add((lineStartMs, leading));
    }
  }

  for (int i = 0; i < matches.length; i++) {
    final RegExpMatch match = matches[i];
    final int timestampMs = _parseTagTimestampMs(match);
    final int nextStart =
        i + 1 < matches.length ? matches[i + 1].start : line.text.length;
    final String segmentText = line.text.substring(match.end, nextStart);
    if (segmentText.trim().isNotEmpty) {
      rawSegments.add((timestampMs, segmentText));
    } else if (i == matches.length - 1 && rawSegments.isNotEmpty) {
      // Trailing closing timestamp defines endMs for the previous word.
      final List<ParsedLyricWord> closed = <ParsedLyricWord>[];
      final int lineEndMs = line.endMs?.toInt() ?? timestampMs;
      for (int j = 0; j < rawSegments.length; j++) {
        final int start = rawSegments[j].$1;
        final int end = j + 1 < rawSegments.length
            ? rawSegments[j + 1].$1
            : (timestampMs > start ? timestampMs : lineEndMs);
        closed.add(
          ParsedLyricWord(
            startMs: start,
            endMs: end > start ? end : start + 1,
            text: rawSegments[j].$2,
          ),
        );
      }
      return normalizeKaraokeWordSpacing(closed, fullLineText: fullLineText);
    }
  }

  if (rawSegments.isEmpty) {
    return null;
  }

  final int? lineEndMs = line.endMs?.toInt();
  final List<ParsedLyricWord> result = <ParsedLyricWord>[];
  for (int i = 0; i < rawSegments.length; i++) {
    final int start = rawSegments[i].$1;
    final int candidateEnd = i + 1 < rawSegments.length
        ? rawSegments[i + 1].$1
        : (lineEndMs != null && lineEndMs > start ? lineEndMs : start + 600);
    result.add(
      ParsedLyricWord(
        startMs: start,
        endMs: candidateEnd > start ? candidateEnd : start + 1,
        text: rawSegments[i].$2,
      ),
    );
  }
  return normalizeKaraokeWordSpacing(result, fullLineText: fullLineText);
}

/// Returns the index of the currently active synchronized lyric line for
/// [effectivePosMs], or `-1` when [lines] is empty or playback is still before
/// the first line's timestamp (intro).
int computeActiveLyricIndex(List<LyricsLine> lines, int effectivePosMs) {
  if (lines.isEmpty || effectivePosMs < lines.first.startMs.toInt()) {
    return -1;
  }
  int low = 0;
  int high = lines.length - 1;
  int activeIndex = 0;
  while (low <= high) {
    final int mid = low + ((high - low) >> 1);
    if (lines[mid].startMs.toInt() <= effectivePosMs) {
      activeIndex = mid;
      low = mid + 1;
    } else {
      high = mid - 1;
    }
  }
  return activeIndex;
}

/// Returns `true` when [text] represents a parenthetical backing-vocal line
/// such as `(Ooh, yeah)` (matching TTML `ttm:role="x-bg"`).
bool isBackingVocalLine(String text) {
  final String trimmed = text.trim();
  return trimmed.length >= 3 && trimmed.startsWith('(') && trimmed.endsWith(')');
}

/// Computes continuous, monotonically non-decreasing karaoke line progress
/// (`0.0..1.0`) from [words] and [effectivePosMs] using cumulative character
/// offsets and linear interpolation within the active word.
double computeEnhancedLineProgress(
  List<ParsedLyricWord> words,
  int effectivePosMs,
) {
  if (words.isEmpty) {
    return 0.0;
  }
  int totalChars = 0;
  for (final ParsedLyricWord word in words) {
    totalChars += word.text.length;
  }
  if (totalChars <= 0) {
    return 0.0;
  }
  if (effectivePosMs <= words.first.startMs) {
    return 0.0;
  }
  if (effectivePosMs >= words.last.endMs) {
    return 1.0;
  }

  int charCursor = 0;
  for (final ParsedLyricWord word in words) {
    final int wordLen = word.text.length;
    if (effectivePosMs <= word.startMs) {
      return (charCursor / totalChars).clamp(0.0, 1.0);
    }
    if (effectivePosMs < word.endMs) {
      final int duration = word.endMs - word.startMs;
      final double wordFraction = duration > 0
          ? ((effectivePosMs - word.startMs) / duration).clamp(0.0, 1.0)
          : 1.0;
      return ((charCursor + wordLen * wordFraction) / totalChars)
          .clamp(0.0, 1.0);
    }
    charCursor += wordLen;
  }
  return 1.0;
}

/// Detects instrumental breaks of at least [kInstrumentalGapThresholdMs] (4 s)
/// before the intro or between consecutive lyric lines.
List<InstrumentalGap> detectInstrumentalGaps(List<LyricsLine> lines) {
  if (lines.isEmpty) {
    return const <InstrumentalGap>[];
  }

  final List<InstrumentalGap> gaps = <InstrumentalGap>[];
  final int firstStartMs = lines.first.startMs.toInt();
  if (firstStartMs >= kInstrumentalGapThresholdMs) {
    gaps.add(
      InstrumentalGap(
        startMs: 0,
        endMs: firstStartMs,
        beforeLineIndex: 0,
      ),
    );
  }

  for (int i = 0; i < lines.length - 1; i++) {
    final LyricsLine current = lines[i];
    final LyricsLine next = lines[i + 1];
    final int currentStart = current.startMs.toInt();
    final int currentEnd = current.endMs?.toInt() ?? currentStart;
    final int gapStart = currentEnd > currentStart ? currentEnd : currentStart;
    final int gapEnd = next.startMs.toInt();
    if (gapEnd - gapStart >= kInstrumentalGapThresholdMs) {
      gaps.add(
        InstrumentalGap(
          startMs: gapStart,
          endMs: gapEnd,
          beforeLineIndex: i + 1,
        ),
      );
    }
  }

  return gaps;
}

/// Pure monotonic playback clock for synchronized lyrics using the
/// `hold()` + bounded `slew` + `discontinuity` pattern.
///
/// Designed to stay frame-accurate during active playback without ever stepping
/// backward on minor jitter, freeze completely while the transport is not
/// actively advancing audio, and re-anchor instantaneously on explicit
/// discontinuities (seek, track change, lyrics arrival, or offset change).
class LyricPlaybackClock {
  /// Error magnitude (ms) above which the clock snaps directly to the target
  /// reading even without an announced discontinuity.
  static const double kHardSnapThresholdMs = 2500.0;

  /// Maximum single-frame delta (ms) accepted by [advanceFrame] so frame stalls
  /// do not produce giant visual jumps.
  static const double kMaxFrameDeltaMs = 250.0;

  /// Time constant (ms) controlling how quickly bounded slew converges.
  static const double kSlewTimeConstantMs = 600.0;

  /// Positive error threshold (ms) above which slew may accelerate up to
  /// [kMaxCatchUpRatio] instead of [kMaxSpeedUpRatio].
  static const double kCatchUpErrorThresholdMs = 350.0;

  /// Maximum slowdown fraction relative to `dt` (keeps net step >= +0.50 * dt).
  static const double kMaxSlowDownRatio = 0.50;

  /// Maximum normal speedup fraction relative to `dt`.
  static const double kMaxSpeedUpRatio = 0.25;

  /// Maximum catch-up speedup fraction when falling behind by > 350 ms.
  static const double kMaxCatchUpRatio = 0.60;

  bool _initialized = false;
  bool _isHolding = true;
  int _lastDiscontinuity = 0;
  double _displayedMs = 0.0;
  double _anchorMs = 0.0;
  double _anchorAtMs = 0.0;
  double _lastFrameAtMs = 0.0;

  bool get isInitialized => _initialized;
  bool get isHolding => _isHolding;
  int get displayedMs => _displayedMs.round();
  double get displayedMsDouble => _displayedMs;
  int get lastDiscontinuity => _lastDiscontinuity;

  /// Freezes internal advancement while playback is paused, loading, buffering,
  /// idle, ended, errored, or has not started advancing audio yet.
  ///
  /// When [snapDisplay] is `true` (or before initialization), [displayedMs]
  /// snaps immediately to [positionMs].
  void hold(int positionMs, {bool snapDisplay = false}) {
    final double clamped = positionMs < 0 ? 0.0 : positionMs.toDouble();
    _isHolding = true;
    if (!_initialized || snapDisplay) {
      _displayedMs = clamped;
      _anchorMs = clamped;
      _initialized = true;
    } else {
      _anchorMs = clamped;
    }
  }

  /// Feeds a playback position reading at monotonic timestamp [nowMs].
  void onReading({
    required int positionMs,
    required double nowMs,
    required int discontinuity,
    required bool isAdvancing,
  }) {
    final double clamped = positionMs < 0 ? 0.0 : positionMs.toDouble();
    final bool discontinuityChanged =
        !_initialized || discontinuity != _lastDiscontinuity;
    _lastDiscontinuity = discontinuity;

    if (!isAdvancing) {
      hold(positionMs, snapDisplay: discontinuityChanged);
      _anchorAtMs = nowMs;
      _lastFrameAtMs = nowMs;
      return;
    }

    final bool wasHolding = _isHolding;
    _isHolding = false;

    if (discontinuityChanged) {
      _displayedMs = clamped;
      _anchorMs = clamped;
      _anchorAtMs = nowMs;
      _lastFrameAtMs = nowMs;
      _initialized = true;
      return;
    }

    final double elapsedSinceFrame = wasHolding
        ? 0.0
        : (nowMs > _lastFrameAtMs
            ? (nowMs - _lastFrameAtMs).clamp(0.0, kMaxFrameDeltaMs)
            : 0.0);
    final double projectedDisplayed = _displayedMs + elapsedSinceFrame;
    final double errorAbs = (clamped - projectedDisplayed).abs();

    _anchorMs = clamped;
    _anchorAtMs = nowMs;

    if (errorAbs >= kHardSnapThresholdMs) {
      _displayedMs = clamped;
      _lastFrameAtMs = nowMs;
    } else if (wasHolding) {
      _lastFrameAtMs = nowMs;
    }
  }

  /// Advances the displayed lyric timestamp to monotonic frame time [nowMs].
  ///
  /// Returns the exact frozen [displayedMs] while [isHolding] is `true`.
  int advanceFrame(double nowMs) {
    if (_isHolding) {
      return _displayedMs.round();
    }

    final double dt = (nowMs - _lastFrameAtMs).clamp(0.0, kMaxFrameDeltaMs);
    _lastFrameAtMs = nowMs;

    final double target = _anchorMs + (nowMs - _anchorAtMs);
    final double step = dt;
    final double error = target - (_displayedMs + step);

    if (error.abs() >= kHardSnapThresholdMs) {
      _displayedMs = target;
    } else {
      final double maxPositiveClosing = error > kCatchUpErrorThresholdMs
          ? kMaxCatchUpRatio * step
          : kMaxSpeedUpRatio * step;
      final double closing = (error * (dt / (dt + kSlewTimeConstantMs)))
          .clamp(-kMaxSlowDownRatio * step, maxPositiveClosing);
      _displayedMs += step + closing;
    }

    if (_displayedMs < 0.0) {
      _displayedMs = 0.0;
    }
    return _displayedMs.round();
  }
}

/// Formats a human-readable lyrics source name for subtle end-of-scroll
/// attribution and on-demand inspection inside the appearance/offset sheet.
String? formatLyricsSourceName(
  LyricsSource source, {
  String? providerLabel,
  LyricsKind? kind,
}) {
  final String? custom = providerLabel?.trim();
  if (custom != null && custom.isNotEmpty) {
    return custom;
  }
  switch (source) {
    case LyricsSource.lrclib:
      return 'LRCLIB';
    case LyricsSource.embedded:
      return kind == LyricsKind.enhanced
          ? 'Catálogo sincronizado'
          : 'Integradas';
    case LyricsSource.none:
      return null;
  }
}

/// Full-screen Synchronized Lyrics view (`SCR-05`).
///
/// Pure presentation layer driven by canonical Rust FFI domain types.
/// Avoids `ImageFiltered` blur completely and uses a vertical `ShaderMask`
/// plus lightweight `Ticker` interpolation so it stays smooth on low-end GPUs
/// while respecting power-save and reduced-motion modes.
class SyncedLyricsScreen extends StatefulWidget {
  const SyncedLyricsScreen({
    super.key,
    this.state = FlumusicViewState.active,
    this.track,
    this.lines = const <LyricsLine>[],
    this.source = LyricsSource.lrclib,
    this.providerLabel,
    this.lyricsKind,
    this.positionMs,
    this.positionMsListenable,
    this.playbackStatus = PlaybackStatus.paused,
    this.bufferedMs,
    this.playbackDiscontinuity = 0,
    this.outputLatencyMs = 0,
    this.lyricsOffsetMs = 0,
    this.lyricsFontFamily,
    this.lyricsFontScale = 1.0,
    this.ambientColor,
    this.ambientPalette,
    this.isPowerSaveMode = false,
    this.backgroundStyle,
    this.dynamicBackgroundEnabled = true,
    this.backgroundImageProvider,
    this.errorTitle = 'Unable to load lyrics',
    this.errorMessage =
        'Could not load synchronized lyrics. Playback continues uninterrupted.',
    this.errorCode,
    this.onRetry,
    this.onClose,
    this.onPlayPause,
    this.onLineTap,
    this.onOpenAppearance,
    this.romanizedLines,
    this.translatedLines,
    this.isRomanizing = false,
    this.isTranslating = false,
    this.transformNotice,
    this.translationLangCode = '',
    this.romanizationDisplayMode = LyricsRomanizationDisplayMode.stacked,
    this.onToggleRomanize,
    this.onToggleTranslate,
    this.onSelectTranslationLang,
    this.onRomanizationDisplayModeChanged,
  });

  final FlumusicViewState state;
  final Track? track;
  final List<LyricsLine> lines;
  final LyricsSource source;
  final String? providerLabel;
  final LyricsKind? lyricsKind;
  final List<String>? romanizedLines;
  final List<String>? translatedLines;
  final bool isRomanizing;
  final bool isTranslating;
  final String? transformNotice;
  final String translationLangCode;
  final LyricsRomanizationDisplayMode romanizationDisplayMode;
  final VoidCallback? onToggleRomanize;
  final VoidCallback? onToggleTranslate;
  final ValueChanged<String>? onSelectTranslationLang;
  final ValueChanged<LyricsRomanizationDisplayMode>?
      onRomanizationDisplayModeChanged;
  final BigInt? positionMs;
  final ValueListenable<int>? positionMsListenable;
  final PlaybackStatus playbackStatus;
  final BigInt? bufferedMs;
  final int playbackDiscontinuity;
  final int outputLatencyMs;
  final int lyricsOffsetMs;
  final String? lyricsFontFamily;
  final double lyricsFontScale;
  final Color? ambientColor;
  final AlbumPalette? ambientPalette;
  final bool isPowerSaveMode;
  final PlayerBackgroundStyle? backgroundStyle;
  final bool dynamicBackgroundEnabled;
  final ImageProvider? backgroundImageProvider;
  final String errorTitle;
  final String errorMessage;
  final String? errorCode;
  final VoidCallback? onRetry;
  final VoidCallback? onClose;
  final VoidCallback? onPlayPause;
  final ValueChanged<LyricsLine>? onLineTap;
  final VoidCallback? onOpenAppearance;

  @override
  State<SyncedLyricsScreen> createState() => _SyncedLyricsScreenState();
}

sealed class _LyricListItem {
  const _LyricListItem();
}

class _LyricLineEntry extends _LyricListItem {
  const _LyricLineEntry({
    required this.lineIndex,
    required this.line,
    required this.enhancedWords,
    required this.plainText,
  });

  final int lineIndex;
  final LyricsLine line;
  final List<ParsedLyricWord>? enhancedWords;
  final String plainText;
}

class _InstrumentalGapEntry extends _LyricListItem {
  const _InstrumentalGapEntry({required this.gap});

  final InstrumentalGap gap;
}

class _SyncedLyricsScreenState extends State<SyncedLyricsScreen>
    with SingleTickerProviderStateMixin {
  final ScrollController _scrollController = ScrollController();
  final Map<int, GlobalKey> _lineKeys = <int, GlobalKey>{};
  final LyricPlaybackClock _clock = LyricPlaybackClock();
  late final Ticker _ticker;
  late final ValueNotifier<int> _effectivePositionMsNotifier;
  late final ValueNotifier<int> _activeIndexNotifier;

  int _lastActiveIndex = -1;
  double _clockBaseMs = 0.0;
  Duration _lastTickerElapsed = Duration.zero;
  int _trackEpoch = 0;
  int _lyricsEpoch = 0;
  int _compositeDiscontinuity = 0;
  int _seenPlaybackDiscontinuity = 0;
  int _seenTrackEpoch = 0;
  int _seenLyricsEpoch = 0;
  int _seenLyricsOffsetMs = 0;
  int _seenOutputLatencyMs = 0;
  bool _autoScrollPaused = false;
  bool _isProgrammaticScroll = false;
  int _scrollGeneration = 0;
  Timer? _resumeAutoScrollTimer;
  bool _reduceEffects = false;
  bool _dragStartedAtTop = false;
  double _pullDownDistance = 0.0;
  bool _swipeCloseTriggered = false;

  late List<_LyricListItem> _entries;
  late List<InstrumentalGap> _gaps;
  late LyricsKind _effectiveKind;

  @override
  void initState() {
    super.initState();
    _ticker = createTicker(_onTick);
    _seenPlaybackDiscontinuity = widget.playbackDiscontinuity;
    _seenTrackEpoch = _trackEpoch;
    _seenLyricsEpoch = _lyricsEpoch;
    _seenLyricsOffsetMs = widget.lyricsOffsetMs;
    _seenOutputLatencyMs = widget.outputLatencyMs;
    _rebuildEntries();
    _clock.onReading(
      positionMs: _readIncomingPositionMs(),
      nowMs: _currentNowMs(),
      discontinuity: _compositeDiscontinuity,
      isAdvancing: _isClockAdvancing,
    );
    _effectivePositionMsNotifier =
        ValueNotifier<int>(_adjustEffectiveMs(_clock.displayedMs));
    _lastActiveIndex = _isSynchronizedMode
        ? _computeActiveIndex(_effectivePositionMsNotifier.value)
        : -1;
    _activeIndexNotifier = ValueNotifier<int>(_lastActiveIndex);
    widget.positionMsListenable?.addListener(_onExternalPositionChanged);
    if (_isSynchronizedMode &&
        widget.state == FlumusicViewState.active &&
        widget.lines.isNotEmpty) {
      _scrollToActiveLine(immediate: true);
    }
  }

  GlobalKey _keyForLine(int lineIndex) =>
      _lineKeys.putIfAbsent(lineIndex, GlobalKey.new);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    _reduceEffects = widget.isPowerSaveMode || disableAnimations;
    _syncTickerState();
  }

  void _resetTrackAndScrollState() {
    _resumeAutoScrollTimer?.cancel();
    _resumeAutoScrollTimer = null;
    _autoScrollPaused = false;
    _isProgrammaticScroll = false;
    _scrollGeneration++;
    _dragStartedAtTop = false;
    _pullDownDistance = 0.0;
    _swipeCloseTriggered = false;
    _lineKeys.clear();
    _stopTicker();
  }

  static bool _linesDiffer(List<LyricsLine> a, List<LyricsLine> b) {
    if (identical(a, b)) {
      return false;
    }
    if (a.length != b.length) {
      return true;
    }
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) {
        return true;
      }
    }
    return false;
  }

  @override
  void didUpdateWidget(covariant SyncedLyricsScreen oldWidget) {
    super.didUpdateWidget(oldWidget);

    final bool listenableChanged =
        oldWidget.positionMsListenable != widget.positionMsListenable;
    if (listenableChanged) {
      oldWidget.positionMsListenable?.removeListener(
        _onExternalPositionChanged,
      );
      widget.positionMsListenable?.addListener(_onExternalPositionChanged);
    }

    final bool trackChanged = oldWidget.track?.id != widget.track?.id;
    final bool linesChanged = _linesDiffer(oldWidget.lines, widget.lines);
    final bool kindChanged = oldWidget.lyricsKind != widget.lyricsKind;
    final bool stateChanged = oldWidget.state != widget.state;
    final bool becameActive = widget.state == FlumusicViewState.active &&
        oldWidget.state != FlumusicViewState.active;

    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    _reduceEffects = widget.isPowerSaveMode || disableAnimations;

    if (trackChanged) {
      _trackEpoch++;
    }
    if (linesChanged || kindChanged) {
      _lyricsEpoch++;
    }
    if (trackChanged || linesChanged || kindChanged) {
      _resetTrackAndScrollState();
      _rebuildEntries();
    }

    final bool positionPropChanged = oldWidget.positionMs != widget.positionMs;
    final bool latencyChanged =
        oldWidget.outputLatencyMs != widget.outputLatencyMs;
    final bool offsetChanged =
        oldWidget.lyricsOffsetMs != widget.lyricsOffsetMs;
    final bool statusChanged =
        oldWidget.playbackStatus != widget.playbackStatus;
    final bool bufferedChanged = oldWidget.bufferedMs != widget.bufferedMs;
    final bool discontinuityPropChanged =
        oldWidget.playbackDiscontinuity != widget.playbackDiscontinuity;

    final bool needsSync = trackChanged ||
        linesChanged ||
        kindChanged ||
        stateChanged ||
        listenableChanged ||
        positionPropChanged ||
        statusChanged ||
        bufferedChanged ||
        discontinuityPropChanged ||
        latencyChanged ||
        offsetChanged;

    if (needsSync) {
      final int prevActiveIndex = _lastActiveIndex;
      final int incomingRaw = _readIncomingPositionMs();
      final int compositeDisc = _syncCompositeDiscontinuity();
      if (_reduceEffects) {
        _stopTicker();
        _clock.hold(incomingRaw, snapDisplay: true);
      } else {
        _clock.onReading(
          positionMs: incomingRaw,
          nowMs: _currentNowMs(),
          discontinuity: compositeDisc,
          isAdvancing: _isClockAdvancing,
        );
        if (widget.playbackStatus == PlaybackStatus.paused &&
            positionPropChanged) {
          _clock.hold(incomingRaw, snapDisplay: true);
        }
      }
      final int effective = _adjustEffectiveMs(_clock.displayedMs);
      if (_effectivePositionMsNotifier.value != effective) {
        _effectivePositionMsNotifier.value = effective;
      }
      final int nextIndex =
          _isSynchronizedMode ? _computeActiveIndex(effective) : -1;
      _lastActiveIndex = nextIndex;
      if (_activeIndexNotifier.value != nextIndex) {
        _activeIndexNotifier.value = nextIndex;
      }
      _syncTickerState();

      if (_isSynchronizedMode &&
          widget.state == FlumusicViewState.active &&
          widget.lines.isNotEmpty &&
          !_autoScrollPaused &&
          (trackChanged ||
              linesChanged ||
              kindChanged ||
              becameActive ||
              nextIndex != prevActiveIndex)) {
        _scrollToActiveLine(
          immediate: trackChanged || linesChanged || kindChanged || becameActive,
        );
      }
    } else {
      _syncTickerState();
    }
  }

  @override
  void dispose() {
    widget.positionMsListenable?.removeListener(_onExternalPositionChanged);
    _resumeAutoScrollTimer?.cancel();
    _stopTicker();
    _ticker.dispose();
    _activeIndexNotifier.dispose();
    _effectivePositionMsNotifier.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  LyricsKind _inferLyricsKind(List<LyricsLine> lines) {
    if (lines.isEmpty) {
      return LyricsKind.none;
    }
    for (final LyricsLine line in lines) {
      if (resolveEnhancedWords(line) != null) {
        return LyricsKind.enhanced;
      }
    }
    return LyricsKind.synced;
  }

  void _rebuildEntries() {
    _effectiveKind = widget.lyricsKind ?? _inferLyricsKind(widget.lines);
    if (_effectiveKind == LyricsKind.plain ||
        _effectiveKind == LyricsKind.none) {
      _gaps = const <InstrumentalGap>[];
      final List<_LyricListItem> items = <_LyricListItem>[];
      for (int i = 0; i < widget.lines.length; i++) {
        final LyricsLine line = widget.lines[i];
        items.add(
          _LyricLineEntry(
            lineIndex: i,
            line: line,
            enhancedWords: null,
            plainText: stripEnhancedLrcTags(line.text),
          ),
        );
      }
      _entries = items;
      return;
    }

    _gaps = detectInstrumentalGaps(widget.lines);
    final Map<int, InstrumentalGap> gapByLineIndex = <int, InstrumentalGap>{
      for (final InstrumentalGap gap in _gaps) gap.beforeLineIndex: gap,
    };
    final List<_LyricListItem> items = <_LyricListItem>[];
    final bool allowEnhanced = _effectiveKind == LyricsKind.enhanced;
    for (int i = 0; i < widget.lines.length; i++) {
      final InstrumentalGap? gap = gapByLineIndex[i];
      if (gap != null) {
        items.add(_InstrumentalGapEntry(gap: gap));
      }
      final LyricsLine line = widget.lines[i];
      final List<ParsedLyricWord>? enhanced =
          allowEnhanced ? resolveEnhancedWords(line) : null;
      final String plainText =
          enhanced != null ? stripEnhancedLrcTags(line.text) : line.text;
      items.add(
        _LyricLineEntry(
          lineIndex: i,
          line: line,
          enhancedWords: enhanced,
          plainText: plainText,
        ),
      );
    }
    _entries = items;
  }

  int _readIncomingPositionMs() {
    final ValueListenable<int>? listenable = widget.positionMsListenable;
    if (listenable != null) {
      return listenable.value;
    }
    return widget.positionMs?.toInt() ?? 0;
  }

  double _currentNowMs() {
    if (_ticker.isActive) {
      return _clockBaseMs + _lastTickerElapsed.inMicroseconds / 1000.0;
    }
    return _clockBaseMs;
  }

  int _syncCompositeDiscontinuity() {
    final bool changed =
        _seenPlaybackDiscontinuity != widget.playbackDiscontinuity ||
            _seenTrackEpoch != _trackEpoch ||
            _seenLyricsEpoch != _lyricsEpoch ||
            _seenLyricsOffsetMs != widget.lyricsOffsetMs ||
            _seenOutputLatencyMs != widget.outputLatencyMs;
    if (changed) {
      _seenPlaybackDiscontinuity = widget.playbackDiscontinuity;
      _seenTrackEpoch = _trackEpoch;
      _seenLyricsEpoch = _lyricsEpoch;
      _seenLyricsOffsetMs = widget.lyricsOffsetMs;
      _seenOutputLatencyMs = widget.outputLatencyMs;
      _compositeDiscontinuity++;
    }
    return _compositeDiscontinuity;
  }

  int _adjustEffectiveMs(int rawPositionMs) {
    final int adjusted =
        rawPositionMs - widget.outputLatencyMs + widget.lyricsOffsetMs;
    return adjusted > 0 ? adjusted : 0;
  }

  bool get _isAudioAdvancing =>
      widget.playbackStatus == PlaybackStatus.playing &&
      (widget.bufferedMs == null ||
          widget.bufferedMs! > BigInt.zero ||
          _readIncomingPositionMs() > 0);

  bool get _isSynchronizedMode =>
      _effectiveKind == LyricsKind.enhanced ||
      _effectiveKind == LyricsKind.synced;

  bool get _isClockAdvancing =>
      widget.state == FlumusicViewState.active &&
      widget.lines.isNotEmpty &&
      _isSynchronizedMode &&
      _isAudioAdvancing &&
      !_reduceEffects;

  bool get _shouldInterpolate => mounted && _isClockAdvancing;

  void _syncTickerState() {
    if (_shouldInterpolate) {
      if (!_ticker.isActive) {
        _lastTickerElapsed = Duration.zero;
        _clock.onReading(
          positionMs: _clock.isHolding
              ? _clock.displayedMs
              : _readIncomingPositionMs(),
          nowMs: _currentNowMs(),
          discontinuity: _syncCompositeDiscontinuity(),
          isAdvancing: true,
        );
        _ticker.start();
      }
    } else {
      _stopTicker();
      if (!_clock.isHolding) {
        _clock.hold(_clock.displayedMs);
      }
    }
  }

  void _stopTicker() {
    if (_ticker.isActive) {
      _clockBaseMs += _lastTickerElapsed.inMicroseconds / 1000.0;
      _lastTickerElapsed = Duration.zero;
      _ticker.stop();
    }
  }

  void _onExternalPositionChanged() {
    if (!mounted) {
      return;
    }
    final int nextRaw = _readIncomingPositionMs();
    final int compositeDisc = _syncCompositeDiscontinuity();
    if (_reduceEffects) {
      _stopTicker();
      _clock.hold(nextRaw, snapDisplay: true);
    } else {
      _clock.onReading(
        positionMs: nextRaw,
        nowMs: _currentNowMs(),
        discontinuity: compositeDisc,
        isAdvancing: _isClockAdvancing,
      );
      if (widget.playbackStatus == PlaybackStatus.paused &&
          !_isClockAdvancing) {
        // Explicit position updates while paused (e.g. scrubber drag) snap
        // immediately while keeping the clock strictly in hold (ticker stopped).
        _clock.hold(nextRaw, snapDisplay: true);
      }
    }
    _applyEffectivePosition(_adjustEffectiveMs(_clock.displayedMs));
    _syncTickerState();
  }

  void _onTick(Duration elapsed) {
    if (!_shouldInterpolate) {
      _stopTicker();
      if (!_clock.isHolding) {
        _clock.hold(_clock.displayedMs);
      }
      return;
    }
    _lastTickerElapsed = elapsed;
    final int rawMs = _clock.advanceFrame(_currentNowMs());
    _applyEffectivePosition(_adjustEffectiveMs(rawMs));
  }

  void _applyEffectivePosition(int effectiveMs) {
    if (_effectivePositionMsNotifier.value != effectiveMs) {
      _effectivePositionMsNotifier.value = effectiveMs;
    }
    if (!_isSynchronizedMode) {
      return;
    }

    final int nextIndex = _computeActiveIndex(effectiveMs);
    if (nextIndex != _lastActiveIndex) {
      _lastActiveIndex = nextIndex;
      _activeIndexNotifier.value = nextIndex;
      if (!_autoScrollPaused) {
        _scrollToActiveLine();
      }
    }
  }

  int _computeActiveIndex(int effectivePosMs) {
    return computeActiveLyricIndex(widget.lines, effectivePosMs);
  }

  void _pauseAutoScrollTemporarily() {
    _scrollGeneration++;
    _isProgrammaticScroll = false;
    _resumeAutoScrollTimer?.cancel();
    if (!_autoScrollPaused) {
      setState(() {
        _autoScrollPaused = true;
      });
    }
    _resumeAutoScrollTimer = Timer(
      kLyricsManualScrollPauseDuration,
      () {
        if (!mounted) {
          return;
        }
        setState(() {
          _autoScrollPaused = false;
        });
        _scrollToActiveLine();
      },
    );
  }

  void _resumeAutoScrollNow() {
    _resumeAutoScrollTimer?.cancel();
    _scrollGeneration++;
    _isProgrammaticScroll = false;
    if (_autoScrollPaused) {
      setState(() {
        _autoScrollPaused = false;
      });
    }
    _scrollToActiveLine();
  }

  void _scrollToActiveLine({bool immediate = false}) {
    final int generation = ++_scrollGeneration;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _autoScrollPaused || _scrollGeneration != generation) {
        return;
      }
      unawaited(_performScrollToActiveLine(generation, immediate: immediate));
    });
  }

  Future<void> _performScrollToActiveLine(
    int generation, {
    bool immediate = false,
  }) async {
    final bool snap = immediate || _reduceEffects;
    final BuildContext? targetContext =
        _lastActiveIndex >= 0 ? _lineKeys[_lastActiveIndex]?.currentContext : null;
    if (targetContext != null) {
      _isProgrammaticScroll = true;
      try {
        await Scrollable.ensureVisible(
          targetContext,
          alignment: 0.35,
          duration: snap ? Duration.zero : kLyricsAutoScrollDuration,
          curve: Curves.easeOutCubic,
        );
      } finally {
        if (_scrollGeneration == generation) {
          _isProgrammaticScroll = false;
        }
      }
      return;
    }

    if (!_scrollController.hasClients || _entries.isEmpty) {
      return;
    }
    if (_lastActiveIndex < 0) {
      _isProgrammaticScroll = true;
      try {
        if (snap) {
          _scrollController.jumpTo(0.0);
        } else {
          await _scrollController.animateTo(
            0.0,
            duration: kLyricsAutoScrollDuration,
            curve: Curves.easeOutCubic,
          );
        }
      } catch (_) {
        // Ignore canceled scroll animations interrupted by manual drag or dispose.
      } finally {
        if (_scrollGeneration == generation) {
          _isProgrammaticScroll = false;
        }
      }
      return;
    }
    final int entryIndex = _entries.indexWhere(
      (_LyricListItem item) =>
          item is _LyricLineEntry && item.lineIndex == _lastActiveIndex,
    );
    if (entryIndex < 0) {
      return;
    }

    final ScrollPosition position = _scrollController.position;
    final double maxExtent = position.maxScrollExtent;
    final double viewport = position.viewportDimension;
    final double totalContentEstimate = maxExtent + viewport;
    final double itemFraction = entryIndex / _entries.length;
    final double estimatedOffset =
        (itemFraction * totalContentEstimate - viewport * 0.35)
            .clamp(0.0, maxExtent);

    _isProgrammaticScroll = true;
    try {
      if (snap) {
        _scrollController.jumpTo(estimatedOffset);
      } else {
        await _scrollController.animateTo(
          estimatedOffset,
          duration: kLyricsAutoScrollDuration,
          curve: Curves.easeOutCubic,
        );
      }
    } catch (_) {
      // Ignore canceled scroll animations interrupted by manual drag or dispose.
      if (_scrollGeneration == generation) {
        _isProgrammaticScroll = false;
      }
      return;
    }

    if (!mounted || _autoScrollPaused || _scrollGeneration != generation) {
      return;
    }

    WidgetsBinding.instance.addPostFrameCallback((_) {
      unawaited(_fineTuneActiveLineScroll(generation, immediate: snap));
    });
  }

  Future<void> _fineTuneActiveLineScroll(
    int generation, {
    bool immediate = false,
  }) async {
    if (!mounted || _autoScrollPaused || _scrollGeneration != generation) {
      return;
    }
    final BuildContext? mountedContext =
        _lastActiveIndex >= 0 ? _lineKeys[_lastActiveIndex]?.currentContext : null;
    if (mountedContext == null) {
      if (_scrollGeneration == generation) {
        _isProgrammaticScroll = false;
      }
      return;
    }
    try {
      await Scrollable.ensureVisible(
        mountedContext,
        alignment: 0.35,
        duration: (immediate || _reduceEffects)
            ? Duration.zero
            : const Duration(milliseconds: 180),
        curve: Curves.easeOutCubic,
      );
    } finally {
      if (_scrollGeneration == generation) {
        _isProgrammaticScroll = false;
      }
    }
  }

  void _handleClose(BuildContext context) {
    if (widget.onClose != null) {
      widget.onClose!();
    } else {
      Navigator.of(context).maybePop();
    }
  }

  void _handleHeaderVerticalDragEnd(
    BuildContext context,
    DragEndDetails details,
  ) {
    if ((details.primaryVelocity ?? 0.0) > 300.0) {
      _handleClose(context);
    }
  }

  bool _handleBodyScrollNotification(
    BuildContext context,
    ScrollNotification notification, {
    required bool allowAutoScrollPause,
  }) {
    if (notification is ScrollStartNotification &&
        notification.dragDetails != null) {
      _dragStartedAtTop = notification.metrics.pixels <= 0.0;
      _pullDownDistance = 0.0;
      _swipeCloseTriggered = false;
      if (allowAutoScrollPause) {
        _pauseAutoScrollTemporarily();
      }
      return false;
    }

    if (notification is OverscrollNotification &&
        notification.dragDetails != null &&
        _dragStartedAtTop &&
        notification.overscroll < 0.0) {
      _pullDownDistance += -notification.overscroll;
      if (!_swipeCloseTriggered && _pullDownDistance > 96.0) {
        _swipeCloseTriggered = true;
        _handleClose(context);
        return false;
      }
    }

    if (notification is ScrollUpdateNotification &&
        notification.dragDetails != null) {
      final double deltaY = notification.dragDetails!.delta.dy;
      if (_dragStartedAtTop && notification.metrics.pixels <= 0.0 && deltaY > 0) {
        _pullDownDistance += deltaY;
      }
      if (allowAutoScrollPause) {
        _pauseAutoScrollTemporarily();
      }
      return false;
    }

    if (notification is ScrollEndNotification) {
      final double velocity = notification.dragDetails?.primaryVelocity ?? 0.0;
      if (_dragStartedAtTop &&
          !_swipeCloseTriggered &&
          notification.metrics.pixels <= 0.0 &&
          (velocity > 300.0 || _pullDownDistance > 96.0)) {
        _swipeCloseTriggered = true;
        _handleClose(context);
      }
      _dragStartedAtTop = false;
      _pullDownDistance = 0.0;
      return false;
    }

    if (allowAutoScrollPause &&
        !_isProgrammaticScroll &&
        notification is UserScrollNotification &&
        notification.direction != ScrollDirection.idle) {
      _pauseAutoScrollTemporarily();
    }
    return false;
  }

  String? _attributionLabel(LyricsSource source) {
    final String? name = formatLyricsSourceName(
      source,
      providerLabel: widget.providerLabel,
      kind: _effectiveKind,
    );
    if (name == null) {
      return null;
    }
    return 'Letras · $name';
  }

  Widget _buildEndOfScrollAttribution(String attribution) {
    return Padding(
      padding: const EdgeInsets.only(
        top: FlumusicSpacing.xl,
        bottom: FlumusicSpacing.lg,
      ),
      child: Text(
        attribution,
        key: const ValueKey<String>('lyrics_scroll_footer_attribution'),
        style: FlumusicTypography.labelSm.copyWith(
          fontFamily: FlumusicTypography.bodyFontFamily,
          fontSize: 11.5,
          letterSpacing: 0.25,
          color: FlumusicColors.onSurface.withValues(alpha: 0.34),
        ),
        textAlign: TextAlign.left,
      ),
    );
  }

  bool get _hasTransformControls =>
      widget.onToggleRomanize != null || widget.onToggleTranslate != null;

  String? _sublineAt(List<String>? lines, int index) {
    if (lines == null || index < 0 || index >= lines.length) {
      return null;
    }
    final String value = lines[index].trim();
    return value.isEmpty ? null : value;
  }

  Future<void> _showTranslationLanguageSheet(BuildContext context) {
    return showModalBottomSheet<void>(
      context: context,
      backgroundColor: Colors.transparent,
      isScrollControlled: true,
      builder: (BuildContext sheetContext) {
        return ForceDarkContent(
          child: SafeArea(
            top: false,
            child: Container(
              margin: const EdgeInsets.all(FlumusicSpacing.sm),
              padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
              decoration: BoxDecoration(
                color: FlumusicColors.surfaceContainer,
                borderRadius: BorderRadius.circular(FlumusicRadius.xl),
                border: Border.all(color: FlumusicColors.glassBorder),
              ),
              child: Material(
                type: MaterialType.transparency,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    const Padding(
                      padding: EdgeInsets.fromLTRB(
                        FlumusicSpacing.md,
                        FlumusicSpacing.xs,
                        FlumusicSpacing.md,
                        FlumusicSpacing.sm,
                      ),
                      child: Text(
                        'Idioma de traducción',
                        style: FlumusicTypography.titleMd,
                      ),
                    ),
                    Flexible(
                      child: ListView(
                        shrinkWrap: true,
                        children: <Widget>[
                          for (final ({String code, String label}) item
                              in kFlumusicLyricsTranslationLanguages)
                            ListTile(
                              key: ValueKey<String>(
                                'lyrics_lang_option_${item.code.isEmpty ? 'system' : item.code}',
                              ),
                              title: Text(
                                item.label,
                                style: FlumusicTypography.bodyMd,
                              ),
                              trailing: widget.translationLangCode == item.code
                                  ? const Icon(
                                      CupertinoIcons.check_mark,
                                      size: 18.0,
                                      color: FlumusicColors.accent,
                                    )
                                  : null,
                              onTap: () {
                                Navigator.of(sheetContext).pop();
                                widget.onSelectTranslationLang?.call(item.code);
                              },
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Future<void> _showRomanizationModeSheet(BuildContext context) {
    return showModalBottomSheet<void>(
      context: context,
      backgroundColor: Colors.transparent,
      builder: (BuildContext sheetContext) {
        return ForceDarkContent(
          child: SafeArea(
            top: false,
            child: Container(
              margin: const EdgeInsets.all(FlumusicSpacing.sm),
              padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm),
              decoration: BoxDecoration(
                color: FlumusicColors.surfaceContainer,
                borderRadius: BorderRadius.circular(FlumusicRadius.xl),
                border: Border.all(color: FlumusicColors.glassBorder),
              ),
              child: Material(
                type: MaterialType.transparency,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    const Padding(
                      padding: EdgeInsets.fromLTRB(
                        FlumusicSpacing.md,
                        FlumusicSpacing.xs,
                        FlumusicSpacing.md,
                        FlumusicSpacing.sm,
                      ),
                      child: Text(
                        'Modo de romanización',
                        style: FlumusicTypography.titleMd,
                      ),
                    ),
                    for (final LyricsRomanizationDisplayMode mode
                        in LyricsRomanizationDisplayMode.values)
                      ListTile(
                        key: ValueKey<String>(
                          'lyrics_rom_mode_option_${mode.storageKey}',
                        ),
                        title: Text(
                          mode.label,
                          style: FlumusicTypography.bodyMd,
                        ),
                        trailing: widget.romanizationDisplayMode == mode
                            ? const Icon(
                                CupertinoIcons.check_mark,
                                size: 18.0,
                                color: FlumusicColors.accent,
                              )
                            : null,
                        onTap: () {
                          Navigator.of(sheetContext).pop();
                          widget.onRomanizationDisplayModeChanged?.call(mode);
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
  }

  Widget _buildTransformBar(BuildContext context) {
    final bool romActive =
        widget.romanizedLines != null && widget.romanizedLines!.isNotEmpty;
    final bool trActive =
        widget.translatedLines != null && widget.translatedLines!.isNotEmpty;
    final bool isRomanizedOnly = widget.romanizationDisplayMode ==
        LyricsRomanizationDisplayMode.romanizedOnly;
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        FlumusicSpacing.pageMargin,
        FlumusicSpacing.xs,
        FlumusicSpacing.pageMargin,
        0.0,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Wrap(
            spacing: FlumusicSpacing.sm,
            runSpacing: FlumusicSpacing.xs,
            children: <Widget>[
              if (widget.onToggleRomanize != null)
                _LyricsTransformChip(
                  key: const ValueKey<String>('lyrics_toggle_romanize_button'),
                  icon: CupertinoIcons.textformat_abc,
                  label: 'Romanizar',
                  active: romActive,
                  loading: widget.isRomanizing,
                  onTap: widget.onToggleRomanize!,
                  onLongPress: widget.onRomanizationDisplayModeChanged != null
                      ? () => unawaited(_showRomanizationModeSheet(context))
                      : null,
                ),
              if (romActive && widget.onRomanizationDisplayModeChanged != null)
                _LyricsTransformChip(
                  key: const ValueKey<String>('lyrics_romanization_mode_button'),
                  icon: isRomanizedOnly
                      ? CupertinoIcons.eye
                      : CupertinoIcons.layers_alt,
                  label: isRomanizedOnly ? 'Solo romanizado' : 'Original + Rom.',
                  active: isRomanizedOnly,
                  loading: false,
                  onTap: () => widget.onRomanizationDisplayModeChanged!(
                    isRomanizedOnly
                        ? LyricsRomanizationDisplayMode.stacked
                        : LyricsRomanizationDisplayMode.romanizedOnly,
                  ),
                ),
              if (widget.onToggleTranslate != null)
                _LyricsTransformChip(
                  key: const ValueKey<String>('lyrics_toggle_translate_button'),
                  icon: CupertinoIcons.globe,
                  label: 'Traducir',
                  active: trActive,
                  loading: widget.isTranslating,
                  onTap: widget.onToggleTranslate!,
                  onLongPress: widget.onSelectTranslationLang != null
                      ? () => unawaited(_showTranslationLanguageSheet(context))
                      : null,
                ),
            ],
          ),
          if (widget.transformNotice != null &&
              widget.transformNotice!.trim().isNotEmpty) ...<Widget>[
            const SizedBox(height: FlumusicSpacing.xs),
            Text(
              widget.transformNotice!,
              key: const ValueKey<String>('lyrics_transform_notice'),
              style: FlumusicTypography.labelSm.copyWith(
                color: FlumusicColors.onSurfaceVariant,
              ),
            ),
          ],
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final bool isRouteCurrent = ModalRoute.of(context)?.isCurrent ?? true;
    final bool useRotatingBg = widget.backgroundStyle?.isRotating ??
        widget.dynamicBackgroundEnabled;
    return ForceDarkContent(
      child: Scaffold(
        backgroundColor: FlumusicColors.obsidian,
        body: DynamicArtworkBackground(
          artworkUrl: widget.track?.artworkUrl,
          imageProvider: widget.backgroundImageProvider,
          accentColor: widget.ambientColor,
          palette: widget.ambientPalette,
          enabled: useRotatingBg,
          isPlaying: widget.playbackStatus == PlaybackStatus.playing,
          isActive: isRouteCurrent,
          isPowerSaveMode: widget.isPowerSaveMode,
          child: SafeArea(
            child: Column(
              children: <Widget>[
                _CompactHeader(
                  track: widget.track,
                  isPlaying: widget.playbackStatus == PlaybackStatus.playing,
                  isPowerSaveMode: widget.isPowerSaveMode,
                  onClose: () => _handleClose(context),
                  onPlayPause: widget.onPlayPause,
                  onOpenAppearance: widget.onOpenAppearance,
                  onVerticalDragEnd: (DragEndDetails details) =>
                      _handleHeaderVerticalDragEnd(context, details),
                ),
                if (_hasTransformControls) _buildTransformBar(context),
                Expanded(
                  child: _buildBody(context),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildBody(BuildContext context) {
    switch (widget.state) {
      case FlumusicViewState.loading:
        return GestureDetector(
          behavior: HitTestBehavior.translucent,
          onVerticalDragEnd: (DragEndDetails details) =>
              _handleHeaderVerticalDragEnd(context, details),
          child: FlumusicSkeletonList(isPowerSaveMode: widget.isPowerSaveMode),
        );
      case FlumusicViewState.empty:
        return GestureDetector(
          behavior: HitTestBehavior.translucent,
          onVerticalDragEnd: (DragEndDetails details) =>
              _handleHeaderVerticalDragEnd(context, details),
          child: FlumusicEmptyState(
            icon: CupertinoIcons.quote_bubble,
            title: 'No synced lyrics available',
            subtitle: 'Synchronized lyrics are not available for this track.',
            actionLabel: 'Back to Player',
            onAction: () => _handleClose(context),
          ),
        );
      case FlumusicViewState.error:
        return GestureDetector(
          behavior: HitTestBehavior.translucent,
          onVerticalDragEnd: (DragEndDetails details) =>
              _handleHeaderVerticalDragEnd(context, details),
          child: Center(
            child: Padding(
              padding: const EdgeInsets.all(FlumusicSpacing.pageMargin),
              child: FlumusicErrorCard(
                title: widget.errorTitle,
                message: widget.errorMessage,
                errorCode: widget.errorCode,
                onRetry: widget.onRetry ?? () {},
                isPowerSaveMode: widget.isPowerSaveMode,
              ),
            ),
          ),
        );
      case FlumusicViewState.active:
        if (widget.lines.isEmpty || _effectiveKind == LyricsKind.none) {
          return GestureDetector(
            behavior: HitTestBehavior.translucent,
            onVerticalDragEnd: (DragEndDetails details) =>
                _handleHeaderVerticalDragEnd(context, details),
            child: FlumusicEmptyState(
              icon: CupertinoIcons.quote_bubble,
              title: 'No synced lyrics available',
              subtitle: 'Synchronized lyrics are not available for this track.',
              actionLabel: 'Back to Player',
              onAction: () => _handleClose(context),
            ),
          );
        }
        if (_effectiveKind == LyricsKind.plain) {
          return _buildPlainLyrics(context);
        }
        return _buildActiveLyrics(context);
    }
  }

  double get _normalizedFontScale => widget.lyricsFontScale.clamp(0.80, 1.40);

  Widget _buildPlainLyrics(BuildContext context) {
    final String? attribution = _attributionLabel(widget.source);
    final double scale = _normalizedFontScale;
    final TextStyle verseBase = FlumusicTypography.headlineMd.copyWith(
      color: FlumusicColors.onSurface.withValues(alpha: 0.90),
      fontFamily: widget.lyricsFontFamily,
      fontSize: (FlumusicTypography.headlineMd.fontSize ?? 20.0) * scale,
      height: 1.48,
      fontWeight: FontWeight.w500,
    );
    final int totalItems = _entries.length + (attribution != null ? 1 : 0);

    return Column(
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.only(
            left: FlumusicSpacing.pageMargin,
            right: FlumusicSpacing.pageMargin,
            bottom: FlumusicSpacing.xs,
          ),
          child: Align(
            alignment: Alignment.centerLeft,
            child: Text(
              'Texto plano · Sin sincronización',
              style: FlumusicTypography.labelSm.copyWith(
                color: FlumusicColors.muted,
              ),
            ),
          ),
        ),
        Expanded(
          child: NotificationListener<ScrollNotification>(
            onNotification: (ScrollNotification notification) =>
                _handleBodyScrollNotification(
              context,
              notification,
              allowAutoScrollPause: false,
            ),
            child: RepaintBoundary(
              child: ShaderMask(
                shaderCallback: (Rect bounds) {
                  return const LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: <Color>[
                      FlumusicColors.maskTransparent,
                      FlumusicColors.maskOpaque,
                      FlumusicColors.maskOpaque,
                      FlumusicColors.maskTransparent,
                    ],
                    stops: <double>[0.0, 0.08, 0.90, 1.0],
                  ).createShader(bounds);
                },
                blendMode: BlendMode.dstIn,
                child: ListView.builder(
                  controller: _scrollController,
                  padding: const EdgeInsets.fromLTRB(
                    FlumusicSpacing.pageMargin,
                    FlumusicSpacing.lg,
                    FlumusicSpacing.pageMargin,
                    FlumusicSpacing.xl,
                  ),
                  itemCount: totalItems,
                  itemBuilder: (BuildContext context, int index) {
                    if (index == _entries.length && attribution != null) {
                      return _buildEndOfScrollAttribution(attribution);
                    }
                    final _LyricLineEntry lineEntry =
                        _entries[index] as _LyricLineEntry;
                    final String? romText = _sublineAt(
                      widget.romanizedLines,
                      lineEntry.lineIndex,
                    );
                    final String? trText = _sublineAt(
                      widget.translatedLines,
                      lineEntry.lineIndex,
                    );
                    final bool replaceWithRomanized = romText != null &&
                        widget.romanizationDisplayMode ==
                            LyricsRomanizationDisplayMode.romanizedOnly;
                    final String primaryText =
                        replaceWithRomanized ? romText : lineEntry.plainText;
                    return Padding(
                      padding: const EdgeInsets.symmetric(
                        vertical: FlumusicSpacing.sm,
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Text(
                            primaryText,
                            key: replaceWithRomanized
                                ? ValueKey<String>(
                                    'lyric_romanized_line_${lineEntry.lineIndex}',
                                  )
                                : null,
                            style: verseBase,
                          ),
                          if (romText != null && !replaceWithRomanized) ...<Widget>[
                            const SizedBox(height: 3.0),
                            Text(
                              romText,
                              key: ValueKey<String>(
                                'lyric_romanized_line_${lineEntry.lineIndex}',
                              ),
                              style: FlumusicTypography.bodyMd.copyWith(
                                color: FlumusicColors.onSurface
                                    .withValues(alpha: 0.72),
                                fontFamily: widget.lyricsFontFamily,
                                fontSize: 14.5 * scale,
                                fontWeight: FontWeight.w500,
                              ),
                            ),
                          ],
                          if (trText != null) ...<Widget>[
                            const SizedBox(height: 2.0),
                            Text(
                              trText,
                              key: ValueKey<String>(
                                'lyric_translated_line_${lineEntry.lineIndex}',
                              ),
                              style: FlumusicTypography.bodyMd.copyWith(
                                color: FlumusicColors.onSurface
                                    .withValues(alpha: 0.58),
                                fontFamily: widget.lyricsFontFamily,
                                fontSize: 14.0 * scale,
                                fontWeight: FontWeight.w500,
                              ),
                            ),
                          ],
                        ],
                      ),
                    );
                  },
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildActiveLyrics(BuildContext context) {
    final String? attribution = _attributionLabel(widget.source);
    final Color syncAccent = widget.ambientPalette != null
        ? Color.lerp(widget.ambientPalette!.primary, Colors.white, 0.38)!
        : FlumusicColors.accent;
    final int totalItems = _entries.length + (attribution != null ? 1 : 0);

    return Stack(
      children: <Widget>[
        NotificationListener<ScrollNotification>(
          onNotification: (ScrollNotification notification) =>
              _handleBodyScrollNotification(
            context,
            notification,
            allowAutoScrollPause: true,
          ),
          child: RepaintBoundary(
            child: ShaderMask(
              shaderCallback: (Rect bounds) {
                return const LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: <Color>[
                    FlumusicColors.maskTransparent,
                    FlumusicColors.maskOpaque,
                    FlumusicColors.maskOpaque,
                    FlumusicColors.maskTransparent,
                  ],
                  stops: <double>[0.0, 0.10, 0.88, 1.0],
                ).createShader(bounds);
              },
              blendMode: BlendMode.dstIn,
              child: ListView.builder(
                controller: _scrollController,
                padding: const EdgeInsets.fromLTRB(
                  FlumusicSpacing.pageMargin,
                  FlumusicSpacing.xl,
                  FlumusicSpacing.pageMargin,
                  FlumusicSpacing.section,
                ),
                itemCount: totalItems,
                itemBuilder: (BuildContext context, int index) {
                  if (index == _entries.length && attribution != null) {
                    return _buildEndOfScrollAttribution(attribution);
                  }
                  final _LyricListItem entry = _entries[index];
                  if (entry is _InstrumentalGapEntry) {
                    return RepaintBoundary(
                      child: _InstrumentalDotsIndicator(
                        key: ValueKey<String>(
                          'instrumental_dots_${entry.gap.beforeLineIndex}',
                        ),
                        gap: entry.gap,
                        positionMsListenable: _effectivePositionMsNotifier,
                        reduceEffects: _reduceEffects,
                      ),
                    );
                  }
                  final _LyricLineEntry lineEntry = entry as _LyricLineEntry;
                  return RepaintBoundary(
                    key: ValueKey<String>(
                      'lyric_tile_boundary_${lineEntry.lineIndex}',
                    ),
                    child: _ReactiveLyricLineTile(
                      key: _keyForLine(lineEntry.lineIndex),
                      entry: lineEntry,
                      romanizedText: _sublineAt(
                        widget.romanizedLines,
                        lineEntry.lineIndex,
                      ),
                      translatedText: _sublineAt(
                        widget.translatedLines,
                        lineEntry.lineIndex,
                      ),
                      romanizationDisplayMode: widget.romanizationDisplayMode,
                      activeIndexListenable: _activeIndexNotifier,
                      positionMsListenable: _effectivePositionMsNotifier,
                      reduceEffects: _reduceEffects,
                      fontFamily: widget.lyricsFontFamily,
                      fontScale: _normalizedFontScale,
                      onTap: widget.onLineTap != null
                          ? () {
                              _resumeAutoScrollNow();
                              widget.onLineTap!(lineEntry.line);
                            }
                          : () => _resumeAutoScrollNow(),
                    ),
                  );
                },
              ),
            ),
          ),
        ),
        if (_autoScrollPaused)
          Positioned(
            right: FlumusicSpacing.pageMargin,
            bottom: FlumusicSpacing.md,
            child: _SyncResumeButton(
              key: const ValueKey<String>('lyrics_resume_sync_button'),
              accentColor: syncAccent,
              onPressed: _resumeAutoScrollNow,
            ),
          ),
      ],
    );
  }
}

class _SyncResumeButton extends StatelessWidget {
  const _SyncResumeButton({
    super.key,
    required this.accentColor,
    required this.onPressed,
  });

  final Color accentColor;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      label: 'Volver a la línea actual',
      child: Material(
        color: FlumusicColors.surfaceContainer.withValues(alpha: 0.92),
        shape: StadiumBorder(
          side: BorderSide(color: accentColor.withValues(alpha: 0.45)),
        ),
        child: InkWell(
          onTap: onPressed,
          customBorder: const StadiumBorder(),
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: 14.0,
              vertical: 8.0,
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(
                  CupertinoIcons.arrow_2_circlepath,
                  size: 16.0,
                  color: accentColor,
                ),
                const SizedBox(width: 6.0),
                Text(
                  'Volver a la línea actual',
                  style: FlumusicTypography.labelMd.copyWith(
                    color: FlumusicColors.onSurface,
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

class _InstrumentalDotsIndicator extends StatefulWidget {
  const _InstrumentalDotsIndicator({
    super.key,
    required this.gap,
    required this.positionMsListenable,
    required this.reduceEffects,
  });

  final InstrumentalGap gap;
  final ValueListenable<int> positionMsListenable;
  final bool reduceEffects;

  @override
  State<_InstrumentalDotsIndicator> createState() =>
      _InstrumentalDotsIndicatorState();
}

class _InstrumentalDotsIndicatorState
    extends State<_InstrumentalDotsIndicator> {
  late bool _isInside;
  late int _posMs;

  @override
  void initState() {
    super.initState();
    _syncFromPosition(widget.positionMsListenable.value);
    widget.positionMsListenable.addListener(_onPositionChanged);
  }

  @override
  void didUpdateWidget(covariant _InstrumentalDotsIndicator oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.positionMsListenable != widget.positionMsListenable) {
      oldWidget.positionMsListenable.removeListener(_onPositionChanged);
      widget.positionMsListenable.addListener(_onPositionChanged);
    }
    _syncFromPosition(widget.positionMsListenable.value);
  }

  @override
  void dispose() {
    widget.positionMsListenable.removeListener(_onPositionChanged);
    super.dispose();
  }

  void _syncFromPosition(int posMs) {
    _posMs = posMs;
    _isInside = posMs >= widget.gap.startMs && posMs < widget.gap.endMs;
  }

  void _onPositionChanged() {
    final int nextPos = widget.positionMsListenable.value;
    final bool nextInside =
        nextPos >= widget.gap.startMs && nextPos < widget.gap.endMs;
    // Skip rebuilds completely when playback is outside this instrumental gap.
    if (!nextInside && !_isInside) {
      return;
    }
    if (nextInside != _isInside || nextPos != _posMs) {
      setState(() {
        _isInside = nextInside;
        _posMs = nextPos;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final double progress = widget.gap.durationMs > 0
        ? ((_posMs - widget.gap.startMs) / widget.gap.durationMs)
            .clamp(0.0, 1.0)
        : 0.0;

    final Widget content = _isInside
        ? Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: FlumusicSpacing.xs,
              vertical: FlumusicSpacing.md,
            ),
            child: Semantics(
              label: 'Instrumental break',
              selected: true,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: List<Widget>.generate(3, (int dotIndex) {
                  final double dotStart = dotIndex / 3.0;
                  final double dotEnd = (dotIndex + 1) / 3.0;
                  final double dotFill = widget.reduceEffects
                      ? (progress >= dotStart ? 1.0 : 0.25)
                      : ((progress - dotStart) / (dotEnd - dotStart))
                          .clamp(0.0, 1.0);

                  final double opacity = 0.48 + 0.52 * dotFill;
                  final double scale =
                      widget.reduceEffects ? 1.0 : (0.94 + 0.20 * dotFill);

                  return Padding(
                    padding: const EdgeInsets.only(right: 10.0),
                    child: Transform.scale(
                      scale: scale,
                      child: Container(
                        width: 10.0,
                        height: 10.0,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color: FlumusicColors.onSurface.withValues(
                            alpha: opacity,
                          ),
                        ),
                      ),
                    ),
                  );
                }),
              ),
            ),
          )
        : const SizedBox.shrink();

    if (widget.reduceEffects) {
      return content;
    }
    return ClipRect(
      child: AnimatedSize(
        duration: const Duration(milliseconds: 240),
        curve: Curves.easeOutCubic,
        alignment: Alignment.topLeft,
        child: content,
      ),
    );
  }
}

class _CompactHeader extends StatelessWidget {
  const _CompactHeader({
    required this.track,
    required this.isPlaying,
    required this.isPowerSaveMode,
    required this.onClose,
    this.onPlayPause,
    this.onOpenAppearance,
    this.onVerticalDragEnd,
  });

  final Track? track;
  final bool isPlaying;
  final bool isPowerSaveMode;
  final VoidCallback onClose;
  final VoidCallback? onPlayPause;
  final VoidCallback? onOpenAppearance;
  final GestureDragEndCallback? onVerticalDragEnd;

  @override
  Widget build(BuildContext context) {
    final bool isLiquid =
        FlumusicVisualStyleScope.of(context).usesGlass && !isPowerSaveMode;
    return GestureDetector(
      key: const ValueKey<String>('lyrics_header_swipe_area'),
      behavior: HitTestBehavior.translucent,
      onVerticalDragEnd: onVerticalDragEnd,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(
          FlumusicSpacing.pageMargin,
          FlumusicSpacing.sm + 4.0,
          FlumusicSpacing.pageMargin,
          FlumusicSpacing.sm + 2.0,
        ),
        child: Row(
          children: <Widget>[
            LivelyPressButton(
              isPowerSaveMode: isPowerSaveMode,
              child: Semantics(
                button: true,
                label: 'Volver al reproductor',
                child: Tooltip(
                  message: 'Volver al reproductor',
                  child: Material(
                    type: MaterialType.transparency,
                    child: InkWell(
                      key: const ValueKey<String>('lyrics_header_artwork_close'),
                      onTap: onClose,
                      borderRadius: BorderRadius.circular(10.0),
                      child: _HeaderArtwork(artworkUrl: track?.artworkUrl),
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: FlumusicSpacing.sm + 4.0),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Text(
                    track?.title ?? 'Lyrics',
                    style: FlumusicTypography.titleMd.copyWith(
                      fontSize: 15.5,
                      height: 1.25,
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                  if (track?.artist != null && track!.artist.isNotEmpty) ...<Widget>[
                    const SizedBox(height: 1.0),
                    Text(
                      track!.artist,
                      style: FlumusicTypography.bodySm.copyWith(
                        color: FlumusicColors.onSurface.withValues(alpha: 0.68),
                      ),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ],
              ),
            ),
            if (onPlayPause != null) ...<Widget>[
              const SizedBox(width: FlumusicSpacing.xs),
              LivelyPressButton(
                heavyHaptic: true,
                pressedScale: 0.92,
                isPowerSaveMode: isPowerSaveMode,
                child: SizedBox(
                  key: const ValueKey<String>('lyrics_play_pause_button'),
                  width: 40.0,
                  height: 40.0,
                  child: IconButton(
                    onPressed: onPlayPause,
                    tooltip: isPlaying ? 'Pause' : 'Play',
                    padding: EdgeInsets.zero,
                    icon: LivelyPlayPauseIcon(
                      isPlaying: isPlaying,
                      color: FlumusicColors.onSurface,
                      size: 24.0,
                      isPowerSaveMode: isPowerSaveMode,
                    ),
                  ),
                ),
              ),
            ],
            if (onOpenAppearance != null) ...<Widget>[
              const SizedBox(width: FlumusicSpacing.xs),
              LivelyPressButton(
                isPowerSaveMode: isPowerSaveMode,
                child: SizedBox(
                  width: 40.0,
                  height: 40.0,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: FlumusicColors.onSurface.withValues(
                        alpha: isLiquid ? 0.11 : 0.08,
                      ),
                    ),
                    child: IconButton(
                      onPressed: onOpenAppearance,
                      tooltip: 'Apariencia de letras',
                      icon: const Icon(
                        CupertinoIcons.ellipsis,
                        size: 19.0,
                        color: FlumusicColors.onSurface,
                      ),
                      padding: EdgeInsets.zero,
                    ),
                  ),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _HeaderArtwork extends StatelessWidget {
  const _HeaderArtwork({this.artworkUrl});

  final String? artworkUrl;

  @override
  Widget build(BuildContext context) {
    final String? url = artworkUrl;
    if (url == null || url.isEmpty) {
      return _buildPlaceholder();
    }
    return Container(
      width: 42.0,
      height: 42.0,
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(10.0),
        border: Border.all(
          color: FlumusicColors.onSurface.withValues(alpha: 0.12),
        ),
      ),
      clipBehavior: Clip.antiAlias,
      child: FlumusicNetworkImage(
        url: url,
        width: 42.0,
        height: 42.0,
        fit: BoxFit.cover,
        errorBuilder:
            (BuildContext context, Object error, StackTrace? stackTrace) =>
                _buildPlaceholder(),
      ),
    );
  }

  Widget _buildPlaceholder() {
    return Container(
      width: 42.0,
      height: 42.0,
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow,
        borderRadius: BorderRadius.circular(10.0),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: const Icon(
        CupertinoIcons.music_note,
        size: 19.0,
        color: FlumusicColors.onSurfaceVariant,
      ),
    );
  }
}

class _VisualKaraokeLine {
  const _VisualKaraokeLine({
    required this.text,
    required this.startChar,
    required this.endChar,
    required this.dimmedText,
    required this.litText,
  });

  final String text;
  final int startChar;
  final int endChar;
  final Widget dimmedText;
  final Widget litText;
}

class _EnhancedKaraokeSweepLine extends StatefulWidget {
  const _EnhancedKaraokeSweepLine({
    required this.words,
    required this.dimmedStyle,
    required this.litStyle,
    required this.positionMsListenable,
    required this.reduceEffects,
  });

  final List<ParsedLyricWord> words;
  final TextStyle dimmedStyle;
  final TextStyle litStyle;
  final ValueListenable<int> positionMsListenable;
  final bool reduceEffects;

  @override
  State<_EnhancedKaraokeSweepLine> createState() =>
      _EnhancedKaraokeSweepLineState();
}

class _EnhancedKaraokeSweepLineState extends State<_EnhancedKaraokeSweepLine> {
  String _joinedWords = '';
  List<ParsedLyricWord>? _joinedSource;
  String _cachedFullText = '';
  double _cachedMaxWidth = -1.0;
  TextStyle? _cachedDimmedStyle;
  TextStyle? _cachedLitStyle;
  TextDirection? _cachedTextDirection;
  TextScaler? _cachedTextScaler;
  int _cachedTotalChars = 0;
  List<_VisualKaraokeLine> _cachedVisualLines = const <_VisualKaraokeLine>[];

  String _getJoinedWords() {
    if (!identical(_joinedSource, widget.words)) {
      _joinedSource = widget.words;
      _joinedWords = widget.words.map((ParsedLyricWord w) => w.text).join();
    }
    return _joinedWords;
  }

  void _ensureLayoutCache({
    required String fullText,
    required double maxWidth,
    required TextDirection textDirection,
    required TextScaler textScaler,
  }) {
    if (_cachedFullText == fullText &&
        _cachedMaxWidth == maxWidth &&
        _cachedDimmedStyle == widget.dimmedStyle &&
        _cachedLitStyle == widget.litStyle &&
        _cachedTextDirection == textDirection &&
        _cachedTextScaler == textScaler) {
      return;
    }

    _cachedFullText = fullText;
    _cachedMaxWidth = maxWidth;
    _cachedDimmedStyle = widget.dimmedStyle;
    _cachedLitStyle = widget.litStyle;
    _cachedTextDirection = textDirection;
    _cachedTextScaler = textScaler;
    _cachedTotalChars = fullText.length;

    if (fullText.isEmpty) {
      _cachedVisualLines = const <_VisualKaraokeLine>[];
      return;
    }

    final TextPainter painter = TextPainter(
      text: TextSpan(text: fullText, style: widget.litStyle),
      textDirection: textDirection,
      textScaler: textScaler,
    )..layout(maxWidth: maxWidth);

    final List<ui.LineMetrics> metrics = painter.computeLineMetrics();
    final List<_VisualKaraokeLine> lines = <_VisualKaraokeLine>[];
    int searchStart = 0;
    for (final ui.LineMetrics m in metrics) {
      if (searchStart >= fullText.length) {
        break;
      }
      final TextRange range = painter.getLineBoundary(
        TextPosition(offset: searchStart),
      );
      int start = range.start;
      int end = range.end;
      if (end <= start) {
        final double midY = m.baseline - m.ascent * 0.4;
        final int a = painter.getPositionForOffset(Offset(0.0, midY)).offset;
        final int b =
            painter.getPositionForOffset(Offset(m.width, midY)).offset;
        start = a < b ? a : b;
        end = a < b ? b : a;
      }
      if (end <= start) {
        start = searchStart;
        end = fullText.length;
      }

      final String rawSlice = fullText.substring(start, end);
      final String displaySlice = rawSlice.trimRight();
      final int sliceEnd = start + displaySlice.length;
      if (displaySlice.isNotEmpty) {
        lines.add(
          _VisualKaraokeLine(
            text: displaySlice,
            startChar: start,
            endChar: sliceEnd,
            dimmedText: Text(
              displaySlice,
              style: widget.dimmedStyle,
              softWrap: false,
              maxLines: 1,
            ),
            litText: Text(
              displaySlice,
              style: widget.litStyle,
              softWrap: false,
              maxLines: 1,
            ),
          ),
        );
      }

      searchStart = end;
      while (searchStart < fullText.length &&
          fullText.codeUnitAt(searchStart) == 0x0A) {
        searchStart++;
      }
    }
    painter.dispose();

    if (lines.isEmpty) {
      final String fallback = fullText.trimRight();
      _cachedVisualLines = <_VisualKaraokeLine>[
        _VisualKaraokeLine(
          text: fallback,
          startChar: 0,
          endChar: fallback.length,
          dimmedText: Text(
            fallback,
            style: widget.dimmedStyle,
            softWrap: false,
            maxLines: 1,
          ),
          litText: Text(
            fallback,
            style: widget.litStyle,
            softWrap: false,
            maxLines: 1,
          ),
        ),
      ];
    } else {
      _cachedVisualLines = lines;
    }
  }

  Shader _buildSweepShader(Rect bounds, double lineProgress) {
    if (lineProgress <= 0.0) {
      return const LinearGradient(
        colors: <Color>[
          FlumusicColors.maskTransparent,
          FlumusicColors.maskTransparent,
        ],
      ).createShader(bounds);
    }
    if (lineProgress >= 1.0) {
      return const LinearGradient(
        colors: <Color>[
          FlumusicColors.maskOpaque,
          FlumusicColors.maskOpaque,
        ],
      ).createShader(bounds);
    }

    final double feather = widget.reduceEffects ? 0.001 : 0.08;
    final double start = lineProgress * (1.0 + feather) - feather;
    final double end = start + feather;
    return LinearGradient(
      begin: Alignment(start * 2.0 - 1.0, 0.0),
      end: Alignment(end * 2.0 - 1.0, 0.0),
      colors: const <Color>[
        FlumusicColors.maskOpaque,
        FlumusicColors.maskTransparent,
      ],
      stops: const <double>[0.0, 1.0],
    ).createShader(bounds);
  }

  @override
  Widget build(BuildContext context) {
    final String fullText = _getJoinedWords();
    final TextDirection textDirection = Directionality.of(context);
    final TextScaler textScaler = MediaQuery.textScalerOf(context);

    return RepaintBoundary(
      key: const ValueKey<String>('lyrics_karaoke_repaint_boundary'),
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints constraints) {
          final double maxWidth =
              constraints.hasBoundedWidth && constraints.maxWidth > 0.0
                  ? constraints.maxWidth
                  : 10000.0;
          _ensureLayoutCache(
            fullText: fullText,
            maxWidth: maxWidth,
            textDirection: textDirection,
            textScaler: textScaler,
          );

          final List<_VisualKaraokeLine> lines = _cachedVisualLines;
          if (lines.isEmpty) {
            return const SizedBox.shrink();
          }

          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: List<Widget>.generate(lines.length, (int lineIdx) {
              return _KaraokeSubLineSweep(
                lineIdx: lineIdx,
                line: lines[lineIdx],
                words: widget.words,
                totalChars: _cachedTotalChars,
                positionMsListenable: widget.positionMsListenable,
                buildSweepShader: _buildSweepShader,
              );
            }),
          );
        },
      ),
    );
  }
}

/// Isolates each wrapped karaoke sub-line in its own [RepaintBoundary] and
/// skips rebuilds/repaints whenever its local progress is stationary (`0.0`
/// before sweep or `1.0` after sweep).
class _KaraokeSubLineSweep extends StatefulWidget {
  const _KaraokeSubLineSweep({
    required this.lineIdx,
    required this.line,
    required this.words,
    required this.totalChars,
    required this.positionMsListenable,
    required this.buildSweepShader,
  });

  final int lineIdx;
  final _VisualKaraokeLine line;
  final List<ParsedLyricWord> words;
  final int totalChars;
  final ValueListenable<int> positionMsListenable;
  final Shader Function(Rect bounds, double lineProgress) buildSweepShader;

  @override
  State<_KaraokeSubLineSweep> createState() => _KaraokeSubLineSweepState();
}

class _KaraokeSubLineSweepState extends State<_KaraokeSubLineSweep> {
  late double _lineProgress;

  @override
  void initState() {
    super.initState();
    _lineProgress = _computeProgress(widget.positionMsListenable.value);
    widget.positionMsListenable.addListener(_onPositionChanged);
  }

  @override
  void didUpdateWidget(covariant _KaraokeSubLineSweep oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.positionMsListenable != widget.positionMsListenable) {
      oldWidget.positionMsListenable.removeListener(_onPositionChanged);
      widget.positionMsListenable.addListener(_onPositionChanged);
    }
    _lineProgress = _computeProgress(widget.positionMsListenable.value);
  }

  @override
  void dispose() {
    widget.positionMsListenable.removeListener(_onPositionChanged);
    super.dispose();
  }

  double _computeProgress(int effectivePosMs) {
    final int span = widget.line.endChar - widget.line.startChar;
    if (span <= 0 || widget.totalChars <= 0) {
      return 0.0;
    }
    final double globalProgress = computeEnhancedLineProgress(
      widget.words,
      effectivePosMs,
    );
    final double charCursor = globalProgress * widget.totalChars;
    if (charCursor <= widget.line.startChar) {
      return 0.0;
    }
    if (charCursor >= widget.line.endChar) {
      return 1.0;
    }
    return (charCursor - widget.line.startChar) / span;
  }

  void _onPositionChanged() {
    final double next = _computeProgress(widget.positionMsListenable.value);
    final bool boundaryChanged = (next == 0.0 && _lineProgress != 0.0) ||
        (next == 1.0 && _lineProgress != 1.0);
    if (!boundaryChanged && (next - _lineProgress).abs() < 0.0005) {
      return;
    }
    setState(() {
      _lineProgress = next;
    });
  }

  @override
  Widget build(BuildContext context) {
    return RepaintBoundary(
      child: Stack(
        alignment: Alignment.centerLeft,
        children: <Widget>[
          widget.line.dimmedText,
          ShaderMask(
            key: ValueKey<String>(
              'lyrics_karaoke_shader_mask_${widget.lineIdx}',
            ),
            blendMode: BlendMode.dstIn,
            shaderCallback: (Rect bounds) =>
                widget.buildSweepShader(bounds, _lineProgress),
            child: widget.line.litText,
          ),
        ],
      ),
    );
  }
}

/// Subscribes only to the active line index and rebuilds this single tile only
/// when its own visual bucket (active / adjacent / distant) changes.
class _LyricsTransformChip extends StatelessWidget {
  const _LyricsTransformChip({
    super.key,
    required this.icon,
    required this.label,
    required this.active,
    required this.loading,
    required this.onTap,
    this.onLongPress,
  });

  final IconData icon;
  final String label;
  final bool active;
  final bool loading;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  @override
  Widget build(BuildContext context) {
    final Color bg = active
        ? FlumusicColors.accent.withValues(alpha: 0.24)
        : FlumusicColors.onSurface.withValues(alpha: 0.09);
    final Color border = active
        ? FlumusicColors.accent.withValues(alpha: 0.65)
        : FlumusicColors.glassBorder;
    return Material(
      color: bg,
      shape: StadiumBorder(side: BorderSide(color: border)),
      child: InkWell(
        onTap: loading ? null : onTap,
        onLongPress: loading ? null : onLongPress,
        customBorder: const StadiumBorder(),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 11.0, vertical: 6.0),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              if (loading)
                const SizedBox(
                  width: 13.0,
                  height: 13.0,
                  child: CircularProgressIndicator(
                    strokeWidth: 1.8,
                    color: FlumusicColors.onSurface,
                  ),
                )
              else
                Icon(
                  icon,
                  size: 14.0,
                  color: active
                      ? FlumusicColors.accent
                      : FlumusicColors.onSurface,
                ),
              const SizedBox(width: 5.0),
              Text(
                label,
                style: FlumusicTypography.labelSm.copyWith(
                  color: FlumusicColors.onSurface,
                  fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

bool _isRtlLyricsText(String text) {
  return RegExp(r'[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]').hasMatch(text);
}

class _ReactiveLyricLineTile extends StatefulWidget {
  const _ReactiveLyricLineTile({
    super.key,
    required this.entry,
    this.romanizedText,
    this.translatedText,
    this.romanizationDisplayMode = LyricsRomanizationDisplayMode.stacked,
    required this.activeIndexListenable,
    required this.positionMsListenable,
    required this.reduceEffects,
    this.fontFamily,
    this.fontScale = 1.0,
    this.onTap,
  });

  final _LyricLineEntry entry;
  final String? romanizedText;
  final String? translatedText;
  final LyricsRomanizationDisplayMode romanizationDisplayMode;
  final ValueListenable<int> activeIndexListenable;
  final ValueListenable<int> positionMsListenable;
  final bool reduceEffects;
  final String? fontFamily;
  final double fontScale;
  final VoidCallback? onTap;

  @override
  State<_ReactiveLyricLineTile> createState() => _ReactiveLyricLineTileState();
}

class _ReactiveLyricLineTileState extends State<_ReactiveLyricLineTile> {
  late bool _isActive;
  late int _distanceBucket;

  @override
  void initState() {
    super.initState();
    _syncVisualState(widget.activeIndexListenable.value);
    widget.activeIndexListenable.addListener(_onActiveIndexChanged);
  }

  @override
  void didUpdateWidget(covariant _ReactiveLyricLineTile oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.activeIndexListenable != widget.activeIndexListenable) {
      oldWidget.activeIndexListenable.removeListener(_onActiveIndexChanged);
      widget.activeIndexListenable.addListener(_onActiveIndexChanged);
    }
    _syncVisualState(widget.activeIndexListenable.value);
  }

  @override
  void dispose() {
    widget.activeIndexListenable.removeListener(_onActiveIndexChanged);
    super.dispose();
  }

  (bool, int) _computeVisualState(int activeIndex) {
    final bool isActive =
        activeIndex >= 0 && widget.entry.lineIndex == activeIndex;
    if (isActive) {
      return (true, 0);
    }
    final int distance = activeIndex >= 0
        ? (widget.entry.lineIndex - activeIndex).abs()
        : widget.entry.lineIndex + 1;
    return (false, distance == 1 ? 1 : 2);
  }

  void _syncVisualState(int activeIndex) {
    final (bool active, int bucket) = _computeVisualState(activeIndex);
    _isActive = active;
    _distanceBucket = bucket;
  }

  void _onActiveIndexChanged() {
    final (bool nextActive, int nextBucket) =
        _computeVisualState(widget.activeIndexListenable.value);
    if (nextActive == _isActive && nextBucket == _distanceBucket) {
      return;
    }
    setState(() {
      _isActive = nextActive;
      _distanceBucket = nextBucket;
    });
  }

  @override
  Widget build(BuildContext context) {
    return _LyricLineTile(
      entry: widget.entry,
      romanizedText: widget.romanizedText,
      translatedText: widget.translatedText,
      romanizationDisplayMode: widget.romanizationDisplayMode,
      isActive: _isActive,
      distanceFromActive: _distanceBucket,
      positionMsListenable: widget.positionMsListenable,
      reduceEffects: widget.reduceEffects,
      fontFamily: widget.fontFamily,
      fontScale: widget.fontScale,
      onTap: widget.onTap,
    );
  }
}

class _LyricLineTile extends StatelessWidget {
  const _LyricLineTile({
    required this.entry,
    this.romanizedText,
    this.translatedText,
    this.romanizationDisplayMode = LyricsRomanizationDisplayMode.stacked,
    required this.isActive,
    required this.distanceFromActive,
    required this.positionMsListenable,
    required this.reduceEffects,
    this.fontFamily,
    this.fontScale = 1.0,
    this.onTap,
  });

  final _LyricLineEntry entry;
  final String? romanizedText;
  final String? translatedText;
  final LyricsRomanizationDisplayMode romanizationDisplayMode;
  final bool isActive;
  final int distanceFromActive;
  final ValueListenable<int> positionMsListenable;
  final bool reduceEffects;
  final String? fontFamily;
  final double fontScale;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final String? romText = romanizedText?.trim();
    final String? trText = translatedText?.trim();
    final bool hasRom = romText != null && romText.isNotEmpty;
    final bool hasTr = trText != null && trText.isNotEmpty;
    final bool isRomanizedOnly = hasRom &&
        romanizationDisplayMode == LyricsRomanizationDisplayMode.romanizedOnly;

    final bool isBackingVocal = isBackingVocalLine(entry.plainText);
    final double targetOpacity = isBackingVocal
        ? (isActive ? 0.86 : (distanceFromActive == 1 ? 0.42 : 0.26))
        : (isActive ? 1.0 : (distanceFromActive == 1 ? 0.52 : 0.30));
    final double targetScale = isActive ? 1.0 : 0.94;
    final TextStyle baseStyle = isActive
        ? FlumusicTypography.displayLgMobile
        : FlumusicTypography.headlineLg;
    final double effectiveFontScale =
        isBackingVocal ? fontScale * 0.84 : fontScale;
    final TextStyle textStyle = baseStyle.copyWith(
      color: FlumusicColors.onSurface,
      fontFamily: fontFamily,
      fontSize: baseStyle.fontSize != null
          ? baseStyle.fontSize! * effectiveFontScale
          : null,
      fontStyle: isBackingVocal ? FontStyle.italic : null,
      fontWeight: isBackingVocal
          ? (isActive ? FontWeight.w600 : FontWeight.w500)
          : baseStyle.fontWeight,
    );

    final List<ParsedLyricWord>? enhancedWords = entry.enhancedWords;
    final Widget contentWidget;
    if (isRomanizedOnly) {
      contentWidget = Text(
        romText,
        key: ValueKey<String>('lyric_romanized_line_${entry.lineIndex}'),
        textDirection:
            _isRtlLyricsText(romText) ? TextDirection.rtl : TextDirection.ltr,
        style: textStyle,
      );
    } else if (isActive && enhancedWords != null && enhancedWords.isNotEmpty) {
      final FontWeight sweepWeight =
          isBackingVocal ? FontWeight.w600 : FontWeight.w700;
      final TextStyle dimmedStyle = textStyle.copyWith(
        color: FlumusicColors.onSurface.withValues(alpha: 0.42),
        fontWeight: sweepWeight,
      );
      final TextStyle litStyle = textStyle.copyWith(
        color: FlumusicColors.onSurface,
        fontWeight: sweepWeight,
        shadows: reduceEffects
            ? null
            : <Shadow>[
                Shadow(
                  color: Colors.black.withValues(alpha: 0.38),
                  blurRadius: 2.0,
                  offset: const Offset(0.0, 1.0),
                ),
              ],
      );
      contentWidget = _EnhancedKaraokeSweepLine(
        words: enhancedWords,
        dimmedStyle: dimmedStyle,
        litStyle: litStyle,
        positionMsListenable: positionMsListenable,
        reduceEffects: reduceEffects,
      );
    } else {
      contentWidget = Text(
        entry.plainText,
        style: textStyle,
      );
    }

    final bool showStackedRom = hasRom && !isRomanizedOnly;
    final Widget stackedContent = (showStackedRom || hasTr)
        ? Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              contentWidget,
              if (showStackedRom) ...<Widget>[
                const SizedBox(height: 3.0),
                Text(
                  romText,
                  key: ValueKey<String>(
                    'lyric_romanized_line_${entry.lineIndex}',
                  ),
                  textDirection: _isRtlLyricsText(romText)
                      ? TextDirection.rtl
                      : TextDirection.ltr,
                  style: FlumusicTypography.bodyMd.copyWith(
                    color: FlumusicColors.onSurface.withValues(alpha: 0.72),
                    fontFamily: fontFamily,
                    fontSize: 14.5 * fontScale,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ],
              if (hasTr) ...<Widget>[
                const SizedBox(height: 2.0),
                Text(
                  trText,
                  key: ValueKey<String>(
                    'lyric_translated_line_${entry.lineIndex}',
                  ),
                  textDirection: _isRtlLyricsText(trText)
                      ? TextDirection.rtl
                      : TextDirection.ltr,
                  style: FlumusicTypography.bodyMd.copyWith(
                    color: FlumusicColors.onSurface.withValues(alpha: 0.58),
                    fontFamily: fontFamily,
                    fontSize: 14.0 * fontScale,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ],
            ],
          )
        : contentWidget;

    final Widget transformed;
    if (reduceEffects) {
      transformed = Opacity(
        opacity: targetOpacity,
        child: Transform.scale(
          scale: targetScale,
          alignment: Alignment.centerLeft,
          child: stackedContent,
        ),
      );
    } else {
      const Duration animDuration = Duration(milliseconds: 200);
      transformed = AnimatedOpacity(
        opacity: targetOpacity,
        duration: animDuration,
        curve: Curves.easeOutCubic,
        child: AnimatedScale(
          scale: targetScale,
          alignment: Alignment.centerLeft,
          duration: animDuration,
          curve: Curves.easeOutCubic,
          child: stackedContent,
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: FlumusicSpacing.sm + 4.0),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: FlumusicSpacing.xs,
            vertical: FlumusicSpacing.xs,
          ),
          child: transformed,
        ),
      ),
    );
  }
}
