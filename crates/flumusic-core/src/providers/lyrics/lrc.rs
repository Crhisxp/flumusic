use std::collections::VecDeque;

use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, LyricsWord};

pub(super) struct NormalizedSegment {
    pub(super) start_ms: u64,
    pub(super) end_ms: Option<u64>,
    pub(super) text: String,
}

struct ParsedLrcEntry {
    start_ms: u64,
    text: String,
    raw_words: Option<Vec<NormalizedSegment>>,
}

/// Returns the quality rank of a [`LyricsKind`] (`Enhanced` > `Synced` > `Plain` > `None`).
pub fn lyrics_kind_rank(kind: LyricsKind) -> u8 {
    match kind {
        LyricsKind::Enhanced => 3,
        LyricsKind::Synced => 2,
        LyricsKind::Plain => 1,
        LyricsKind::None => 0,
    }
}

/// Validates that timed lyrics timestamps fit within `track_duration_ms`.
///
/// Returns `true` when `track_duration_ms == 0` or `lines.is_empty()`. Rejects
/// wildly longer tracks (`max_ts > track_duration_ms + 30_000`) and obviously
/// truncated matches (`track_duration_ms >= 90_000 && lines.len() >= 5 && max_ts > 0 && max_ts < track_duration_ms / 5`).
pub fn timestamps_fit_duration(lines: &[LyricsLine], track_duration_ms: u64) -> bool {
    if track_duration_ms == 0 || lines.is_empty() {
        return true;
    }

    let mut max_ts = 0u64;
    for line in lines {
        max_ts = max_ts.max(line.start_ms);
        if let Some(end_ms) = line.end_ms {
            max_ts = max_ts.max(end_ms);
        }
        if let Some(ref words) = line.words {
            for word in words {
                max_ts = max_ts.max(word.end_ms);
            }
        }
    }

    if max_ts > track_duration_ms.saturating_add(30_000) {
        return false;
    }
    if track_duration_ms >= 90_000
        && lines.len() >= 5
        && max_ts > 0
        && max_ts < track_duration_ms / 5
    {
        return false;
    }

    true
}

const CJK_CREDIT_PREFIXES: &[&str] = &[
    "作词",
    "作詞",
    "作曲",
    "编曲",
    "編曲",
    "制作人",
    "製作人",
    "混音",
    "母带",
    "母帶",
    "监制",
    "監製",
    "录音",
    "錄音",
    "翻译",
    "翻譯",
    "歌词",
    "歌詞",
    "词曲",
    "詞曲",
    "演唱",
    "原唱",
    "出品",
    "统筹",
    "統籌",
    "和声",
    "和聲",
    "合声",
    "合聲",
    "企划",
    "企劃",
    "版权",
    "版權",
    "发行",
    "發行",
    "鸣谢",
    "鳴謝",
];

const CJK_COLON_CREDIT_PREFIXES: &[&str] = &["词", "詞", "曲"];

const ENGLISH_BY_CREDIT_PREFIXES: &[&str] = &[
    "lyrics by",
    "composed by",
    "arranged by",
    "produced by",
    "written by",
    "music by",
    "words by",
    "mixed by",
    "mastered by",
    "recorded by",
    "performed by",
    "translated by",
    "synced by",
    "lrc by",
];

const ENGLISH_COLON_CREDIT_PREFIXES: &[&str] =
    &["composer", "lyricist", "producer", "arranger", "songwriter"];

const INSTRUMENTAL_BANNERS: &[&str] = &[
    "纯音乐，请欣赏",
    "纯音乐,请欣赏",
    "纯音乐 请欣赏",
    "纯音乐请欣赏",
    "纯音乐，敬请欣赏",
    "纯音乐 敬请欣赏",
    "此歌曲为没有填词的纯音乐",
];

/// Strips leading and stray trailing credit/metadata lines and instrumental
/// placeholder banners from parsed lyrics while preserving the exact `start_ms`,
/// `end_ms`, and `words` of the first real vocal line.
///
/// For predominantly non-CJK songs (at least 2 lines containing
/// Latin/Cyrillic/Greek/Arabic vocal letters and more non-CJK vocal lines than
/// CJK lines), also strips short leading CJK-only credit fragments (`<= 40`
/// chars) preceding the first non-CJK vocal line. Genuine CJK verses are never
/// stripped.
pub fn strip_leading_metadata_lines(lines: Vec<LyricsLine>) -> Vec<LyricsLine> {
    if lines.is_empty() {
        return lines;
    }

    let mut deque: VecDeque<LyricsLine> = lines.into_iter().collect();
    while let Some(front) = deque.front() {
        if is_explicit_credit_or_banner_line(&front.text) {
            deque.pop_front();
        } else {
            break;
        }
    }
    while let Some(back) = deque.back() {
        if is_explicit_credit_or_banner_line(&back.text) {
            deque.pop_back();
        } else {
            break;
        }
    }

    let non_cjk_vocal_lines = deque
        .iter()
        .filter(|line| {
            line.text.chars().any(is_non_cjk_vocal_letter) && !line.text.chars().any(is_cjk_char)
        })
        .count();
    let cjk_vocal_lines = deque
        .iter()
        .filter(|line| line.text.chars().any(is_cjk_char))
        .count();

    if non_cjk_vocal_lines >= 2 && non_cjk_vocal_lines > cjk_vocal_lines {
        while let Some(front) = deque.front() {
            let trimmed = front.text.trim();
            if trimmed.chars().count() <= 40
                && trimmed.chars().any(is_cjk_char)
                && !trimmed.chars().any(is_non_cjk_vocal_letter)
            {
                deque.pop_front();
            } else {
                break;
            }
        }
    }

    deque.into_iter().collect()
}

fn unwrap_outer_credit_brackets(raw: &str) -> &str {
    let trimmed = raw.trim();
    for (open, close) in [('(', ')'), ('[', ']'), ('【', '】')] {
        if let Some(inner) = trimmed
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            return inner.trim();
        }
    }
    trimmed
}

fn is_explicit_credit_or_banner_line(raw: &str) -> bool {
    let text = unwrap_outer_credit_brackets(raw);
    if text.is_empty() {
        return false;
    }

    if INSTRUMENTAL_BANNERS
        .iter()
        .any(|banner| text.contains(banner))
    {
        return true;
    }

    if CJK_CREDIT_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }

    for prefix in CJK_COLON_CREDIT_PREFIXES {
        if let Some(rest) = text.strip_prefix(prefix) {
            let rest_trimmed = rest.trim_start();
            if rest_trimmed.starts_with(':') || rest_trimmed.starts_with('：') {
                return true;
            }
        }
    }

    let lower = text.to_ascii_lowercase();
    for prefix in ["op", "sp", "op/sp"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest_trimmed = rest.trim_start();
            if rest_trimmed.starts_with(':') || rest_trimmed.starts_with('：') {
                return true;
            }
        }
    }

    for prefix in ENGLISH_BY_CREDIT_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty()
                || rest.starts_with(|ch: char| {
                    ch.is_whitespace() || matches!(ch, ':' | '：' | '-' | '/' | ',')
                })
            {
                return true;
            }
        }
    }

    for prefix in ENGLISH_COLON_CREDIT_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest_trimmed = rest.trim_start();
            if rest_trimmed.starts_with(':') || rest_trimmed.starts_with('：') {
                return true;
            }
        }
    }

    false
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{11FF}'
            | '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{3100}'..='\u{312F}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
    )
}

fn is_non_cjk_vocal_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(
            ch,
            '\u{00C0}'..='\u{024F}'
                | '\u{0370}'..='\u{03FF}'
                | '\u{0400}'..='\u{052F}'
                | '\u{0600}'..='\u{06FF}'
                | '\u{0750}'..='\u{077F}'
                | '\u{1E00}'..='\u{1EFF}'
        )
}

/// Parses NetEase YRC word-by-word lyrics (`[line_start,line_dur](word_start,word_dur,0)word...`)
/// into sorted `LyricsLine` entries with `words: Some(Vec<LyricsWord>)`.
pub fn parse_yrc_lyrics(input: &str) -> Vec<LyricsLine> {
    parse_timed_bracket_lyrics(input, '(', ')', false)
}

/// Parses KuGou KRC word-by-word lyrics
/// (`[line_start,line_dur]<word_offset,word_dur,0>word...` where `word_start = line_start + word_offset`)
/// into sorted `LyricsLine` entries with `words: Some(Vec<LyricsWord>)`.
pub fn parse_krc_lyrics(input: &str) -> Vec<LyricsLine> {
    parse_timed_bracket_lyrics(input, '<', '>', true)
}

fn parse_timed_bracket_lyrics(
    input: &str,
    word_open: char,
    word_close: char,
    relative_word_offsets: bool,
) -> Vec<LyricsLine> {
    let mut lines = Vec::new();

    for raw_line in input.lines() {
        let Some((line_start_ms, line_dur_ms, body)) = parse_timed_bracket_header(raw_line) else {
            continue;
        };

        let offset_base = relative_word_offsets.then_some(line_start_ms);
        let (text, words) = parse_delimited_word_line(body, word_open, word_close, offset_base);
        if text.is_empty() {
            continue;
        }

        lines.push(LyricsLine {
            start_ms: line_start_ms,
            end_ms: Some(line_start_ms.saturating_add(line_dur_ms)),
            text,
            words,
        });
    }

    lines.sort_by_key(|line| line.start_ms);
    strip_leading_metadata_lines(lines)
}

fn parse_timed_bracket_header(raw_line: &str) -> Option<(u64, u64, &str)> {
    let trimmed = raw_line.trim();
    let after_open = trimmed.strip_prefix('[')?;
    let (header, body) = after_open.split_once(']')?;
    let (line_start_str, line_dur_str) = header.split_once(',')?;
    let line_start_ms = parse_digits_u64(line_start_str.trim())?;
    let line_dur_ms = parse_digits_u64(line_dur_str.trim())?;
    Some((line_start_ms, line_dur_ms, body))
}

/// Parses open TTML lyrics (`<p begin="..." end="..."><span begin="..." end="...">word</span></p>`
/// or `<p begin="..." end="...">text</p>`) into sorted `LyricsLine` entries.
///
/// Supports `hh:mm:ss.mmm`, `mm:ss.mmm`, `ss.mmm`, and `12.5s` / `500ms` timestamps.
pub fn parse_ttml_lyrics(input: &str) -> Vec<LyricsLine> {
    let lower = input.to_ascii_lowercase();
    let mut lines = Vec::new();
    let mut cursor = 0usize;

    while let Some(tail_lower) = lower.get(cursor..) {
        let Some(rel_p) = find_tag_start(tail_lower, "p") else {
            break;
        };
        let tag_start = cursor + rel_p;
        let Some(after_name) = lower.get(tag_start + 2..) else {
            break;
        };
        let Some((rel_gt, self_closing)) = find_tag_close(after_name) else {
            break;
        };
        let attrs_raw = input
            .get(tag_start + 2..tag_start + 2 + rel_gt)
            .unwrap_or("");
        let content_start = tag_start + 2 + rel_gt + 1;

        if self_closing {
            cursor = content_start;
            continue;
        }

        let Some(close_rel) = lower.get(content_start..).and_then(|s| s.find("</p>")) else {
            break;
        };
        let content_end = content_start + close_rel;
        cursor = content_end + 4;

        let begin_ms = extract_xml_attr(attrs_raw, "begin").and_then(parse_ttml_timestamp_ms);
        let Some(start_ms) = begin_ms else {
            continue;
        };
        let end_ms = extract_xml_attr(attrs_raw, "end")
            .and_then(parse_ttml_timestamp_ms)
            .or_else(|| {
                extract_xml_attr(attrs_raw, "dur")
                    .and_then(parse_ttml_timestamp_ms)
                    .map(|dur| start_ms.saturating_add(dur))
            })
            .map(|end| end.max(start_ms));

        let inner = input.get(content_start..content_end).unwrap_or("");
        let mut line_text = extract_ttml_plain_text(inner);
        if line_text.is_empty() {
            continue;
        }

        let mut words = parse_ttml_span_words(inner, end_ms);
        let is_backing_vocal = extract_xml_attr(attrs_raw, "ttm:role")
            .is_some_and(|role| role.trim().eq_ignore_ascii_case("x-bg"));
        if is_backing_vocal && !(line_text.starts_with('(') && line_text.ends_with(')')) {
            line_text = format!("({line_text})");
            if let Some(ref mut word_list) = words {
                if let Some(first) = word_list.first_mut() {
                    first.text.insert(0, '(');
                }
                if let Some(last) = word_list.last_mut() {
                    last.text.push(')');
                }
            }
        }

        lines.push(LyricsLine {
            start_ms,
            end_ms,
            text: line_text,
            words,
        });
    }

    lines.sort_by_key(|line| line.start_ms);
    strip_leading_metadata_lines(lines)
}

/// Parses synchronized LRC text into sorted `LyricsLine` entries.
///
/// Supports `[mm:ss.xx]` (centiseconds), `[mm:ss.xxx]` (milliseconds),
/// `[mm:ss]` timestamps, multiple timestamps per line, and Enhanced LRC
/// inline word timestamps (`<mm:ss.xx>` or `<mm:ss.xxx>`).
/// Metadata tags (e.g. `[ar:...]`, `[ti:...]`, `[al:...]`, `[offset:...]`)
/// and blank lines are ignored. Each line's `end_ms` is set to the next line's
/// `start_ms` (`None` for the last line). Standard lines keep `words: None`.
pub fn parse_lrc(input: &str) -> Vec<LyricsLine> {
    let mut entries: Vec<ParsedLrcEntry> = Vec::new();

    for raw_line in input.lines() {
        let mut rest = raw_line.trim();
        let mut timestamps: Vec<u64> = Vec::new();

        while rest.starts_with('[') {
            let Some(close_idx) = rest.find(']') else {
                break;
            };
            let Some(tag) = rest.get(1..close_idx) else {
                break;
            };
            let Some(after_tag) = close_idx.checked_add(1).and_then(|idx| rest.get(idx..)) else {
                break;
            };

            if let Some(ms) = parse_timestamp_ms(tag.trim()) {
                timestamps.push(ms);
            }
            rest = after_tag;
        }

        if timestamps.is_empty() {
            continue;
        }

        for start_ms in timestamps {
            let (clean_text, raw_words) = parse_enhanced_lrc_segments(rest, start_ms);
            if clean_text.is_empty() {
                continue;
            }
            entries.push(ParsedLrcEntry {
                start_ms,
                text: clean_text,
                raw_words,
            });
        }
    }

    entries.sort_by_key(|entry| entry.start_ms);

    let mut iter = entries.into_iter().peekable();
    let mut lines = Vec::new();
    while let Some(entry) = iter.next() {
        let end_ms = iter.peek().map(|next_entry| next_entry.start_ms);
        let words = entry
            .raw_words
            .map(|segments| build_words_from_segments(&segments, end_ms));
        lines.push(LyricsLine {
            start_ms: entry.start_ms,
            end_ms,
            text: entry.text,
            words,
        });
    }

    strip_leading_metadata_lines(lines)
}

/// Parses plain (unsynchronized) lyrics text into `LyricsLine` entries,
/// preserving line order and trimming empty lines.
pub fn parse_plain_lyrics(input: &str) -> Vec<LyricsLine> {
    let lines = input
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| LyricsLine {
            start_ms: 0,
            end_ms: None,
            text: line.to_string(),
            words: None,
        })
        .collect();
    strip_leading_metadata_lines(lines)
}

/// Parses a 3-tier [`LyricsPayload`] prioritizing synchronized lyrics
/// (`Enhanced` if any line contains non-empty word timings, otherwise `Synced`)
/// over `Plain` lyrics, returning [`LyricsKind::None`] when neither is usable.
pub fn parse_lyrics_payload(
    synced_lyrics: Option<&str>,
    plain_lyrics: Option<&str>,
    source: LyricsSource,
) -> LyricsPayload {
    if let Some(raw_synced) = synced_lyrics {
        let lines = parse_lrc(raw_synced);
        if !lines.is_empty() {
            let kind = if lines
                .iter()
                .any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
            {
                LyricsKind::Enhanced
            } else {
                LyricsKind::Synced
            };
            return LyricsPayload {
                kind,
                source,
                lines,
            };
        }
    }

    if let Some(raw_plain) = plain_lyrics {
        let lines = parse_plain_lyrics(raw_plain);
        if !lines.is_empty() {
            return LyricsPayload {
                kind: LyricsKind::Plain,
                source,
                lines,
            };
        }
    }

    LyricsPayload {
        kind: LyricsKind::None,
        source: LyricsSource::None,
        lines: Vec::new(),
    }
}

fn normalize_raw_word_text(raw: &str) -> (String, bool, bool) {
    let has_leading_ws = raw.chars().next().is_some_and(char::is_whitespace);
    let has_trailing_ws = raw.chars().last().is_some_and(char::is_whitespace);
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (collapsed, has_leading_ws, has_trailing_ws)
}

fn transfer_trailing_space_to_last_non_empty(segments: &mut [NormalizedSegment]) {
    if let Some(prev) = segments.iter_mut().rev().find(|s| !s.text.is_empty()) {
        if !prev.text.ends_with(' ') {
            prev.text.push(' ');
        }
    }
}

pub(super) fn push_normalized_segment(
    segments: &mut Vec<NormalizedSegment>,
    start_ms: u64,
    end_ms: Option<u64>,
    raw_text: &str,
    keep_empty_for_timing: bool,
) {
    let (collapsed, has_leading_ws, has_trailing_ws) = normalize_raw_word_text(raw_text);
    if collapsed.is_empty() {
        if has_leading_ws || has_trailing_ws {
            transfer_trailing_space_to_last_non_empty(segments);
        }
        if keep_empty_for_timing {
            segments.push(NormalizedSegment {
                start_ms,
                end_ms,
                text: String::new(),
            });
        }
        return;
    }

    if has_leading_ws {
        transfer_trailing_space_to_last_non_empty(segments);
    }

    let mut text = collapsed;
    if has_trailing_ws {
        text.push(' ');
    }

    segments.push(NormalizedSegment {
        start_ms,
        end_ms,
        text,
    });
}

pub(super) fn trim_trailing_space_on_last_non_empty(segments: &mut [NormalizedSegment]) {
    if let Some(last) = segments.iter_mut().rev().find(|s| !s.text.is_empty()) {
        while last.text.ends_with(' ') {
            last.text.pop();
        }
    }
}

pub(super) fn build_words_from_segments(
    segments: &[NormalizedSegment],
    line_end_ms: Option<u64>,
) -> Vec<LyricsWord> {
    let mut words = Vec::with_capacity(segments.len());
    for (idx, seg) in segments.iter().enumerate() {
        if seg.text.is_empty() {
            continue;
        }
        let next_ts = segments.get(idx + 1).map(|next_seg| next_seg.start_ms);
        let end_ms = seg
            .end_ms
            .or(next_ts)
            .or(line_end_ms)
            .unwrap_or(seg.start_ms)
            .max(seg.start_ms);
        words.push(LyricsWord {
            start_ms: seg.start_ms,
            end_ms,
            text: seg.text.clone(),
        });
    }
    words
}

fn parse_enhanced_lrc_segments(
    rest: &str,
    line_start_ms: u64,
) -> (String, Option<Vec<NormalizedSegment>>) {
    let mut clean_text = String::with_capacity(rest.len());
    let mut segments: Vec<NormalizedSegment> = Vec::new();
    let mut current_start_ms: Option<u64> = None;
    let mut current_buf = String::new();
    let mut has_enhanced_tags = false;
    let mut cursor = 0usize;

    while let Some(tail) = rest.get(cursor..) {
        if tail.is_empty() {
            break;
        }
        let Some(rel_open) = tail.find('<') else {
            clean_text.push_str(tail);
            current_buf.push_str(tail);
            break;
        };

        if let Some(before_open) = tail.get(..rel_open) {
            clean_text.push_str(before_open);
            current_buf.push_str(before_open);
        }

        let tag_start = cursor + rel_open + 1;
        let after_open = rest.get(tag_start..).unwrap_or("");
        if let Some(rel_close) = after_open.find('>') {
            if let Some(tag) = after_open.get(..rel_close) {
                if let Some(ts_ms) = parse_timestamp_ms(tag.trim()) {
                    has_enhanced_tags = true;
                    if let Some(prev_start) = current_start_ms {
                        push_normalized_segment(
                            &mut segments,
                            prev_start,
                            None,
                            &current_buf,
                            true,
                        );
                    } else if !current_buf.trim().is_empty() {
                        push_normalized_segment(
                            &mut segments,
                            line_start_ms,
                            None,
                            &current_buf,
                            false,
                        );
                    }
                    current_buf.clear();
                    current_start_ms = Some(ts_ms);
                    cursor = tag_start + rel_close + 1;
                    continue;
                }
            }
        }

        clean_text.push('<');
        current_buf.push('<');
        cursor = tag_start;
    }

    if !has_enhanced_tags {
        return (clean_text.trim().to_string(), None);
    }

    if let Some(last_start) = current_start_ms {
        push_normalized_segment(&mut segments, last_start, None, &current_buf, true);
    }

    trim_trailing_space_on_last_non_empty(&mut segments);
    let cleaned: String = segments.iter().map(|seg| seg.text.as_str()).collect();
    if cleaned.is_empty() {
        return (String::new(), None);
    }

    (cleaned, Some(segments))
}

fn parse_timestamp_ms(tag: &str) -> Option<u64> {
    let (minutes_str, seconds_part) = tag.split_once(':')?;
    let minutes = parse_digits_u64(minutes_str)?;

    let (seconds_str, frac_ms) = if let Some((secs, frac)) = seconds_part.split_once('.') {
        let ms = match frac.len() {
            2 => parse_digits_u64(frac)?.checked_mul(10)?,
            3 => parse_digits_u64(frac)?,
            _ => return None,
        };
        (secs, ms)
    } else {
        (seconds_part, 0)
    };

    let seconds = parse_digits_u64(seconds_str)?;
    minutes
        .checked_mul(60_000)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(frac_ms)
}

fn parse_digits_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn parse_delimited_word_line(
    body: &str,
    open: char,
    close: char,
    line_start_offset: Option<u64>,
) -> (String, Option<Vec<LyricsWord>>) {
    let mut line_text = String::with_capacity(body.len());
    let mut segments: Vec<NormalizedSegment> = Vec::new();
    let mut current_word: Option<(u64, u64)> = None;
    let mut current_buf = String::new();
    let mut has_word_tags = false;
    let mut cursor = 0usize;

    while let Some(tail) = body.get(cursor..) {
        if tail.is_empty() {
            break;
        }
        let Some(rel_open) = tail.find(open) else {
            line_text.push_str(tail);
            current_buf.push_str(tail);
            break;
        };

        if let Some(before) = tail.get(..rel_open) {
            line_text.push_str(before);
            current_buf.push_str(before);
        }

        let after_open_idx = cursor + rel_open + open.len_utf8();
        let after_open = body.get(after_open_idx..).unwrap_or("");
        if let Some(rel_close) = after_open.find(close) {
            if let Some(tag_inner) = after_open.get(..rel_close) {
                if let Some((word_val, word_dur)) = parse_yrc_word_tag(tag_inner) {
                    has_word_tags = true;
                    if let Some((prev_start, prev_end)) = current_word.take() {
                        push_normalized_segment(
                            &mut segments,
                            prev_start,
                            Some(prev_end),
                            &current_buf,
                            false,
                        );
                    }
                    let word_start = match line_start_offset {
                        Some(base) => base.saturating_add(word_val),
                        None => word_val,
                    };
                    let word_end = word_start.saturating_add(word_dur);
                    current_buf.clear();
                    current_word = Some((word_start, word_end));
                    cursor = after_open_idx + rel_close + close.len_utf8();
                    continue;
                }
            }
        }

        line_text.push(open);
        current_buf.push(open);
        cursor = after_open_idx;
    }

    if let Some((last_start, last_end)) = current_word {
        push_normalized_segment(
            &mut segments,
            last_start,
            Some(last_end),
            &current_buf,
            false,
        );
    }

    if has_word_tags {
        trim_trailing_space_on_last_non_empty(&mut segments);
        let words = build_words_from_segments(&segments, None);
        if words.is_empty() {
            return (String::new(), None);
        }
        let cleaned: String = words.iter().map(|w| w.text.as_str()).collect();
        return (cleaned, Some(words));
    }

    let cleaned = line_text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return (String::new(), None);
    }
    (cleaned, None)
}

fn parse_yrc_word_tag(tag: &str) -> Option<(u64, u64)> {
    let mut parts = tag.split(',');
    let start_ms = parse_digits_u64(parts.next()?.trim())?;
    let dur_ms = parse_digits_u64(parts.next()?.trim())?;
    if let Some(flag) = parts.next() {
        parse_digits_u64(flag.trim())?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some((start_ms, dur_ms))
}

fn find_tag_start(haystack_lower: &str, tag_name: &str) -> Option<usize> {
    let pattern = format!("<{tag_name}");
    let mut offset = 0usize;
    while let Some(slice) = haystack_lower.get(offset..) {
        let rel = slice.find(&pattern)?;
        let abs = offset + rel;
        let after_idx = abs + pattern.len();
        if let Some(next_byte) = haystack_lower.as_bytes().get(after_idx) {
            if next_byte.is_ascii_whitespace() || *next_byte == b'>' || *next_byte == b'/' {
                return Some(abs);
            }
        }
        offset = after_idx;
    }
    None
}

fn find_tag_close(after_name: &str) -> Option<(usize, bool)> {
    let mut quote: Option<u8> = None;
    let bytes = after_name.as_bytes();
    for (idx, &byte) in bytes.iter().enumerate() {
        match quote {
            Some(q) => {
                if byte == q {
                    quote = None;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'>' {
                    let self_closing = idx > 0 && bytes.get(idx - 1) == Some(&b'/');
                    return Some((idx, self_closing));
                }
            }
        }
    }
    None
}

fn extract_xml_attr<'a>(attrs: &'a str, target_name: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        while idx < bytes.len() && bytes.get(idx).is_some_and(u8::is_ascii_whitespace) {
            idx += 1;
        }
        if idx >= bytes.len() || bytes.get(idx) == Some(&b'/') {
            break;
        }

        let name_start = idx;
        while idx < bytes.len()
            && bytes
                .get(idx)
                .is_some_and(|b| !b.is_ascii_whitespace() && *b != b'=')
        {
            idx += 1;
        }
        let attr_name = attrs.get(name_start..idx).unwrap_or("");

        while idx < bytes.len() && bytes.get(idx).is_some_and(u8::is_ascii_whitespace) {
            idx += 1;
        }
        if bytes.get(idx) != Some(&b'=') {
            continue;
        }
        idx += 1;
        while idx < bytes.len() && bytes.get(idx).is_some_and(u8::is_ascii_whitespace) {
            idx += 1;
        }

        let Some(&quote) = bytes.get(idx) else {
            break;
        };
        if quote != b'"' && quote != b'\'' {
            let val_start = idx;
            while idx < bytes.len() && bytes.get(idx).is_some_and(|b| !b.is_ascii_whitespace()) {
                idx += 1;
            }
            let val = attrs.get(val_start..idx).unwrap_or("");
            if attr_name.eq_ignore_ascii_case(target_name) {
                return Some(val);
            }
            continue;
        }

        idx += 1;
        let val_start = idx;
        while idx < bytes.len() && bytes.get(idx) != Some(&quote) {
            idx += 1;
        }
        let val = attrs.get(val_start..idx).unwrap_or("");
        if bytes.get(idx) == Some(&quote) {
            idx += 1;
        }
        if attr_name.eq_ignore_ascii_case(target_name) {
            return Some(val);
        }
    }
    None
}

fn merge_ttml_gap_text(segments: &mut [NormalizedSegment], gap_raw: &str) {
    let Some(last) = segments.iter_mut().rev().find(|s| !s.text.is_empty()) else {
        return;
    };
    let decoded = extract_ttml_raw_text(gap_raw);
    let (collapsed, has_leading_ws, has_trailing_ws) = normalize_raw_word_text(&decoded);
    if collapsed.is_empty() {
        if (has_leading_ws || has_trailing_ws) && !last.text.ends_with(' ') {
            last.text.push(' ');
        }
        return;
    }
    if has_leading_ws && !last.text.ends_with(' ') {
        last.text.push(' ');
    }
    last.text.push_str(&collapsed);
    if has_trailing_ws && !last.text.ends_with(' ') {
        last.text.push(' ');
    }
}

fn find_matching_span_close(lower: &str, content_start: usize) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut pos = content_start;

    while let Some(tail) = lower.get(pos..) {
        let rel_lt = tail.find('<')?;
        let abs_lt = pos + rel_lt;
        let after_lt = lower.get(abs_lt..).unwrap_or("");

        if after_lt.starts_with("</span") {
            let next_byte = after_lt.as_bytes().get(6).copied();
            if next_byte.is_some_and(|b| b.is_ascii_whitespace() || b == b'>') {
                let rel_gt = after_lt.find('>')?;
                depth -= 1;
                let close_end = abs_lt + rel_gt + 1;
                if depth == 0 {
                    return Some((abs_lt, close_end));
                }
                pos = close_end;
                continue;
            }
        } else if after_lt.starts_with("<span") {
            let next_byte = after_lt.as_bytes().get(5).copied();
            if next_byte.is_some_and(|b| b.is_ascii_whitespace() || b == b'>' || b == b'/') {
                let after_name = lower.get(abs_lt + 5..)?;
                let (rel_gt, self_closing) = find_tag_close(after_name)?;
                if !self_closing {
                    depth += 1;
                }
                pos = abs_lt + 5 + rel_gt + 1;
                continue;
            }
        }

        pos = abs_lt + 1;
    }

    None
}

fn collect_ttml_span_segments(inner: &str, segments: &mut Vec<NormalizedSegment>) {
    let lower = inner.to_ascii_lowercase();
    let mut cursor = 0usize;

    while let Some(tail_lower) = lower.get(cursor..) {
        let Some(rel_span) = find_tag_start(tail_lower, "span") else {
            break;
        };
        let tag_start = cursor + rel_span;
        if let Some(gap_before) = inner.get(cursor..tag_start) {
            merge_ttml_gap_text(segments, gap_before);
        }

        let Some(after_name) = lower.get(tag_start + 5..) else {
            cursor = tag_start;
            break;
        };
        let Some((rel_gt, self_closing)) = find_tag_close(after_name) else {
            cursor = tag_start;
            break;
        };
        let attrs_raw = inner
            .get(tag_start + 5..tag_start + 5 + rel_gt)
            .unwrap_or("");
        let content_start = tag_start + 5 + rel_gt + 1;

        if self_closing {
            cursor = content_start;
            continue;
        }

        let Some((content_end, close_end)) = find_matching_span_close(&lower, content_start) else {
            cursor = content_start;
            continue;
        };
        cursor = close_end;

        let span_inner = inner.get(content_start..content_end).unwrap_or("");
        let Some(start_ms) = extract_xml_attr(attrs_raw, "begin").and_then(parse_ttml_timestamp_ms)
        else {
            collect_ttml_span_segments(span_inner, segments);
            continue;
        };
        let end_ms = extract_xml_attr(attrs_raw, "end")
            .and_then(parse_ttml_timestamp_ms)
            .or_else(|| {
                extract_xml_attr(attrs_raw, "dur")
                    .and_then(parse_ttml_timestamp_ms)
                    .map(|dur| start_ms.saturating_add(dur))
            });

        let mut nested_segments = Vec::new();
        collect_ttml_span_segments(span_inner, &mut nested_segments);
        if nested_segments.is_empty() {
            let span_raw = extract_ttml_raw_text(span_inner);
            push_normalized_segment(segments, start_ms, end_ms, &span_raw, false);
        } else {
            segments.extend(nested_segments);
        }
    }

    if let Some(trailing) = inner.get(cursor..) {
        merge_ttml_gap_text(segments, trailing);
    }
}

fn parse_ttml_span_words(inner: &str, line_end_ms: Option<u64>) -> Option<Vec<LyricsWord>> {
    let mut segments: Vec<NormalizedSegment> = Vec::new();
    collect_ttml_span_segments(inner, &mut segments);
    trim_trailing_space_on_last_non_empty(&mut segments);

    let words = build_words_from_segments(&segments, line_end_ms);
    if words.is_empty() {
        None
    } else {
        Some(words)
    }
}

fn extract_ttml_raw_text(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut cursor = 0usize;

    while let Some(tail) = raw.get(cursor..) {
        let Some(rel_lt) = tail.find('<') else {
            stripped.push_str(tail);
            break;
        };
        if let Some(before) = tail.get(..rel_lt) {
            stripped.push_str(before);
        }
        let after_lt_idx = cursor + rel_lt + 1;
        let after_lt = raw.get(after_lt_idx..).unwrap_or("");
        if let Some(rel_gt) = after_lt.find('>') {
            let tag_content = after_lt.get(..rel_gt).unwrap_or("").trim();
            if tag_content
                .get(..2)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("br"))
            {
                stripped.push(' ');
            }
            cursor = after_lt_idx + rel_gt + 1;
        } else {
            stripped.push('<');
            cursor = after_lt_idx;
        }
    }

    decode_xml_entities(&stripped)
}

fn extract_ttml_plain_text(raw: &str) -> String {
    extract_ttml_raw_text(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(tail) = input.get(cursor..) {
        let Some(rel_amp) = tail.find('&') else {
            out.push_str(tail);
            break;
        };
        if let Some(before) = tail.get(..rel_amp) {
            out.push_str(before);
        }
        let after_amp = cursor + rel_amp + 1;
        if let Some(rel_semi) = input.get(after_amp..).and_then(|s| s.find(';')) {
            if rel_semi <= 10 {
                let entity = input.get(after_amp..after_amp + rel_semi).unwrap_or("");
                let replacement = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => entity
                        .get(2..)
                        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                        .and_then(char::from_u32),
                    _ if entity.starts_with('#') => entity
                        .get(1..)
                        .and_then(|dec| dec.parse::<u32>().ok())
                        .and_then(char::from_u32),
                    _ => None,
                };
                if let Some(ch) = replacement {
                    out.push(ch);
                    cursor = after_amp + rel_semi + 1;
                    continue;
                }
            }
        }
        out.push('&');
        cursor = after_amp;
    }
    out
}

fn parse_ttml_timestamp_ms(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(ms_part) = trimmed
        .strip_suffix("ms")
        .or_else(|| trimmed.strip_suffix("MS"))
    {
        return parse_seconds_or_millis_ms(ms_part.trim(), true);
    }

    if let Some(sec_part) = trimmed
        .strip_suffix('s')
        .or_else(|| trimmed.strip_suffix('S'))
    {
        if sec_part.contains(':') {
            return None;
        }
        return parse_seconds_or_millis_ms(sec_part.trim(), false);
    }

    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [secs] => parse_seconds_or_millis_ms(secs.trim(), false),
        [mins, secs] => {
            let m = parse_digits_u64(mins.trim())?;
            let s_ms = parse_seconds_or_millis_ms(secs.trim(), false)?;
            m.checked_mul(60_000)?.checked_add(s_ms)
        }
        [hours, mins, secs] => {
            let h = parse_digits_u64(hours.trim())?;
            let m = parse_digits_u64(mins.trim())?;
            let s_ms = parse_seconds_or_millis_ms(secs.trim(), false)?;
            h.checked_mul(3_600_000)?
                .checked_add(m.checked_mul(60_000)?)?
                .checked_add(s_ms)
        }
        _ => None,
    }
}

fn parse_seconds_or_millis_ms(input: &str, is_millis: bool) -> Option<u64> {
    let (whole_str, frac_str) = if let Some(pair) = input.split_once('.') {
        pair
    } else if let Some(pair) = input.split_once(',') {
        pair
    } else {
        (input, "")
    };

    let whole = parse_digits_u64(whole_str)?;
    if is_millis {
        return Some(whole);
    }

    let frac_ms = if frac_str.is_empty() {
        0
    } else {
        if !frac_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match frac_str.len() {
            1 => parse_digits_u64(frac_str)?.checked_mul(100)?,
            2 => parse_digits_u64(frac_str)?.checked_mul(10)?,
            _ => parse_digits_u64(frac_str.get(..3)?)?,
        }
    };

    whole.checked_mul(1_000)?.checked_add(frac_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_centiseconds_milliseconds_and_whole_seconds() {
        let input = "\
[00:05.25]First line
[00:10.123]Second line
[01:02]Third line
";
        let lines = parse_lrc(input);
        assert_eq!(lines.len(), 3);

        assert_eq!(lines[0].start_ms, 5_250);
        assert_eq!(lines[0].end_ms, Some(10_123));
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[0].words, None);

        assert_eq!(lines[1].start_ms, 10_123);
        assert_eq!(lines[1].end_ms, Some(62_000));
        assert_eq!(lines[1].text, "Second line");
        assert_eq!(lines[1].words, None);

        assert_eq!(lines[2].start_ms, 62_000);
        assert_eq!(lines[2].end_ms, None);
        assert_eq!(lines[2].text, "Third line");
        assert_eq!(lines[2].words, None);
    }

    #[test]
    fn supports_multiple_timestamps_and_sorts_ascending() {
        let input = "\
[00:30.00]Outro line
[00:10.00][01:20.500]Chorus line
[00:02.00]Intro line
";
        let lines = parse_lrc(input);
        assert_eq!(lines.len(), 4);

        assert_eq!(lines[0].start_ms, 2_000);
        assert_eq!(lines[0].end_ms, Some(10_000));
        assert_eq!(lines[0].text, "Intro line");

        assert_eq!(lines[1].start_ms, 10_000);
        assert_eq!(lines[1].end_ms, Some(30_000));
        assert_eq!(lines[1].text, "Chorus line");

        assert_eq!(lines[2].start_ms, 30_000);
        assert_eq!(lines[2].end_ms, Some(80_500));
        assert_eq!(lines[2].text, "Outro line");

        assert_eq!(lines[3].start_ms, 80_500);
        assert_eq!(lines[3].end_ms, None);
        assert_eq!(lines[3].text, "Chorus line");
    }

    #[test]
    fn ignores_metadata_tags_empty_lines_and_malformed_timestamps() {
        let input = "\
[ar:Daft Punk]
[ti:Instant Crush]
[al:Random Access Memories]
[offset:500]
[00:01.00]
[00:02.00]   
[00:03.5]Bad single fractional digit
[00:04.1234]Bad four fractional digits
[xx:05.00]Non-numeric minutes
[00:06.00Unclosed bracket
plain text without tag

[00:12.34]   Valid trimmed line   
";
        let lines = parse_lrc(input);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].start_ms, 12_340);
        assert_eq!(lines[0].end_ms, None);
        assert_eq!(lines[0].text, "Valid trimmed line");
        assert_eq!(lines[0].words, None);
    }

    #[test]
    fn empty_input_returns_empty_vec() {
        assert!(parse_lrc("").is_empty());
        assert!(parse_lrc("   \n\n\t").is_empty());
    }

    #[test]
    fn parses_enhanced_lrc_words_and_strips_inline_markers() {
        let input = "\
[00:10.00]<00:10.00>Hello <00:10.50>world <00:11.20>today
[00:13.00]<00:13.00>Closing <00:13.450>marker <00:14.00>
[00:15.00]Standard line without inline tags
[00:18.00]Lead <00:18.30>trailing
[00:20.00]Angle <tag> stays literal
[00:21.00]<00:21.00><00:21.50>
";
        let lines = parse_lrc(input);
        assert_eq!(lines.len(), 5);

        assert_eq!(lines[0].start_ms, 10_000);
        assert_eq!(lines[0].end_ms, Some(13_000));
        assert_eq!(lines[0].text, "Hello world today");
        assert_eq!(
            lines[0].words,
            Some(vec![
                LyricsWord {
                    start_ms: 10_000,
                    end_ms: 10_500,
                    text: "Hello ".to_string(),
                },
                LyricsWord {
                    start_ms: 10_500,
                    end_ms: 11_200,
                    text: "world ".to_string(),
                },
                LyricsWord {
                    start_ms: 11_200,
                    end_ms: 13_000,
                    text: "today".to_string(),
                },
            ])
        );

        assert_eq!(lines[1].start_ms, 13_000);
        assert_eq!(lines[1].end_ms, Some(15_000));
        assert_eq!(lines[1].text, "Closing marker");
        assert_eq!(
            lines[1].words,
            Some(vec![
                LyricsWord {
                    start_ms: 13_000,
                    end_ms: 13_450,
                    text: "Closing ".to_string(),
                },
                LyricsWord {
                    start_ms: 13_450,
                    end_ms: 14_000,
                    text: "marker".to_string(),
                },
            ])
        );

        assert_eq!(lines[2].text, "Standard line without inline tags");
        assert_eq!(lines[2].words, None);

        assert_eq!(lines[3].text, "Lead trailing");
        assert_eq!(
            lines[3].words,
            Some(vec![
                LyricsWord {
                    start_ms: 18_000,
                    end_ms: 18_300,
                    text: "Lead ".to_string(),
                },
                LyricsWord {
                    start_ms: 18_300,
                    end_ms: 20_000,
                    text: "trailing".to_string(),
                },
            ])
        );

        assert_eq!(lines[4].text, "Angle <tag> stays literal");
        assert_eq!(lines[4].words, None);
    }

    #[test]
    fn parse_plain_lyrics_trims_and_skips_empty_lines() {
        let plain = "\n  First verse  \n\n\tSecond verse\t\n   \nThird verse\n";
        let lines = parse_plain_lyrics(plain);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "First verse");
        assert_eq!(lines[0].start_ms, 0);
        assert_eq!(lines[0].end_ms, None);
        assert_eq!(lines[0].words, None);
        assert_eq!(lines[1].text, "Second verse");
        assert_eq!(lines[2].text, "Third verse");
    }

    #[test]
    fn parse_lyrics_payload_handles_enhanced_synced_plain_and_none() {
        let enhanced = parse_lyrics_payload(
            Some("[00:01.00]<00:01.00>Hello <00:01.50>world"),
            Some("Plain fallback"),
            LyricsSource::Lrclib,
        );
        assert_eq!(enhanced.kind, LyricsKind::Enhanced);
        assert_eq!(enhanced.source, LyricsSource::Lrclib);
        assert_eq!(enhanced.lines.len(), 1);
        assert!(enhanced.lines[0].words.is_some());

        let synced = parse_lyrics_payload(
            Some("[00:01.00]Hello world"),
            Some("Plain fallback"),
            LyricsSource::Lrclib,
        );
        assert_eq!(synced.kind, LyricsKind::Synced);
        assert_eq!(synced.source, LyricsSource::Lrclib);
        assert_eq!(synced.lines[0].words, None);

        let plain = parse_lyrics_payload(
            Some("not valid lrc"),
            Some("  Line one \n\n Line two  "),
            LyricsSource::Embedded,
        );
        assert_eq!(plain.kind, LyricsKind::Plain);
        assert_eq!(plain.source, LyricsSource::Embedded);
        assert_eq!(plain.lines.len(), 2);
        assert_eq!(plain.lines[0].text, "Line one");
        assert_eq!(plain.lines[1].text, "Line two");

        let none = parse_lyrics_payload(Some("   "), Some("\n\t "), LyricsSource::Lrclib);
        assert_eq!(none.kind, LyricsKind::None);
        assert_eq!(none.source, LyricsSource::None);
        assert!(none.lines.is_empty());
    }

    #[test]
    fn lyrics_kind_rank_orders_enhanced_synced_plain_none() {
        assert_eq!(lyrics_kind_rank(LyricsKind::Enhanced), 3);
        assert_eq!(lyrics_kind_rank(LyricsKind::Synced), 2);
        assert_eq!(lyrics_kind_rank(LyricsKind::Plain), 1);
        assert_eq!(lyrics_kind_rank(LyricsKind::None), 0);
    }

    #[test]
    fn parse_yrc_lyrics_parses_word_timings_and_ignores_metadata() {
        let input = "\
{\"t\":0,\"c\":[{\"tx\":\"Composer: Someone\"}]}
[ar:Artist]
[20000,2500](20000,400,0)Goodbye (20500,600,0)moon
[10000,3000](10000,500,0)Hello (10500,700,0)world (11200,300,0)
[15000,1000](15000,500,0)   
[30000,1500]Literal (paren) text
";
        let lines = parse_yrc_lyrics(input);
        assert_eq!(lines.len(), 3);

        assert_eq!(lines[0].start_ms, 10_000);
        assert_eq!(lines[0].end_ms, Some(13_000));
        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(
            lines[0].words,
            Some(vec![
                LyricsWord {
                    start_ms: 10_000,
                    end_ms: 10_500,
                    text: "Hello ".to_string(),
                },
                LyricsWord {
                    start_ms: 10_500,
                    end_ms: 11_200,
                    text: "world".to_string(),
                },
            ])
        );

        assert_eq!(lines[1].start_ms, 20_000);
        assert_eq!(lines[1].end_ms, Some(22_500));
        assert_eq!(lines[1].text, "Goodbye moon");
        assert_eq!(lines[1].words.as_ref().map(Vec::len), Some(2));

        assert_eq!(lines[2].start_ms, 30_000);
        assert_eq!(lines[2].end_ms, Some(31_500));
        assert_eq!(lines[2].text, "Literal (paren) text");
        assert_eq!(lines[2].words, None);
    }

    #[test]
    fn parse_ttml_lyrics_supports_all_time_formats_spans_and_entities() {
        let input = r#"<?xml version="1.0" encoding="UTF-8"?>
<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="01:02:03.450" end="01:02:05.000">Hour &amp; entity</p>
      <p begin="00:10.50" end="00:12.000">
        <span begin="00:10.500" end="00:11.000">Hello</span>
        <span begin="00:11.100">world</span>
      </p>
      <p begin="12.5s" dur="2.5s">Seconds <br/> suffix</p>
      <p begin="500ms" end="1500ms">Millis first</p>
      <p begin="00:20" end="00:21"/>
      <p begin="invalid">Ignored</p>
    </div>
  </body>
</tt>"#;
        let lines = parse_ttml_lyrics(input);
        assert_eq!(lines.len(), 4);

        assert_eq!(lines[0].start_ms, 500);
        assert_eq!(lines[0].end_ms, Some(1_500));
        assert_eq!(lines[0].text, "Millis first");
        assert_eq!(lines[0].words, None);

        assert_eq!(lines[1].start_ms, 10_500);
        assert_eq!(lines[1].end_ms, Some(12_000));
        assert_eq!(lines[1].text, "Hello world");
        assert_eq!(
            lines[1].words,
            Some(vec![
                LyricsWord {
                    start_ms: 10_500,
                    end_ms: 11_000,
                    text: "Hello ".to_string(),
                },
                LyricsWord {
                    start_ms: 11_100,
                    end_ms: 12_000,
                    text: "world".to_string(),
                },
            ])
        );

        assert_eq!(lines[2].start_ms, 12_500);
        assert_eq!(lines[2].end_ms, Some(15_000));
        assert_eq!(lines[2].text, "Seconds suffix");
        assert_eq!(lines[2].words, None);

        assert_eq!(lines[3].start_ms, 3_723_450);
        assert_eq!(lines[3].end_ms, Some(3_725_000));
        assert_eq!(lines[3].text, "Hour & entity");
        assert_eq!(lines[3].words, None);
    }

    #[test]
    fn parse_yrc_and_ttml_edge_cases_and_malformed_inputs() {
        // YRC edge cases: missing bracket/comma/digits, 2-arg vs 4-arg tags, unclosed paren
        let yrc_edge = "\
no bracket
[1000no_close
[1000]no_comma
[abc,1000](1000,100,0)bad
[1000,abc](1000,100,0)bad
[1000,500](1000,200)TwoArgs (1200,200,0,9)FourArgs (unclosed
";
        let yrc_lines = parse_yrc_lyrics(yrc_edge);
        assert_eq!(yrc_lines.len(), 1);
        assert_eq!(yrc_lines[0].start_ms, 1_000);
        assert_eq!(yrc_lines[0].end_ms, Some(1_500));
        assert_eq!(yrc_lines[0].words.as_ref().map(Vec::len), Some(1));

        // TTML edge cases: unquoted attrs, numeric entities, self-closing span, span without begin, bad timestamps
        let ttml_edge = r#"
<tt>
  <body>
    <param name="x"/>
    <p begin=10s end=12.5s>Unquoted &lt;tag&gt; &quot;hi&quot; &apos;ok&apos;&nbsp;&#33;&#x21;</p>
    <p begin="00:15,25" end="00:16,5">
      <span begin="00:15,25"/>
      <span>NoBegin</span>
      <span begin="00:15,25" dur="0.5s">CommaFrac</span>
    </p>
    <p begin="1:2:3:4">Too many colons</p>
    <p begin="00:10s">Bad colon with s</p>
    <p begin="00:20">   </p>
    <p begin="25.1234">Four frac digits</p>
  </body>
</tt>"#;
        let ttml_lines = parse_ttml_lyrics(ttml_edge);
        assert_eq!(ttml_lines.len(), 3);
        assert_eq!(ttml_lines[0].start_ms, 10_000);
        assert_eq!(ttml_lines[0].end_ms, Some(12_500));
        assert_eq!(ttml_lines[0].text, "Unquoted <tag> \"hi\" 'ok' !!");

        assert_eq!(ttml_lines[1].start_ms, 15_250);
        assert_eq!(ttml_lines[1].end_ms, Some(16_500));
        assert_eq!(ttml_lines[1].text, "NoBegin CommaFrac");
        assert_eq!(ttml_lines[1].words.as_ref().map(Vec::len), Some(1));
        assert_eq!(ttml_lines[1].words.as_ref().unwrap()[0].end_ms, 15_750);

        assert_eq!(ttml_lines[2].start_ms, 25_123);
        assert_eq!(ttml_lines[2].end_ms, None);
    }

    #[test]
    fn preserves_and_normalizes_word_spacing_across_yrc_enhanced_lrc_ttml_and_krc() {
        let joined = |line: &LyricsLine| -> String {
            line.words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect()
        };

        // 1. YRC: leading spaces, multiple spaces/tabs, space-only tokens, punctuation, CJK
        let yrc_input = "\
[1000,3000](1000,300,0)  Hello\t  (1300,100,0)   (1400,400,0)  world!  
[4000,2000](4000,300,0)Hello(4300,200,0),(4500,400,0) world
[6000,2000](6000,400,0)你(6400,400,0)好(6800,400,0)世(7200,400,0)界
";
        let yrc = parse_yrc_lyrics(yrc_input);
        assert_eq!(yrc.len(), 3);
        assert_eq!(yrc[0].text, "Hello world!");
        assert_eq!(
            yrc[0]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello ", "world!"]
        );
        assert_eq!(joined(&yrc[0]), yrc[0].text);

        assert_eq!(yrc[1].text, "Hello, world");
        assert_eq!(
            yrc[1]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello", ", ", "world"]
        );
        assert_eq!(joined(&yrc[1]), yrc[1].text);

        assert_eq!(yrc[2].text, "你好世界");
        assert_eq!(
            yrc[2]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["你", "好", "世", "界"]
        );
        assert_eq!(joined(&yrc[2]), yrc[2].text);

        // 2. Enhanced LRC: trailing vs leading spaces, multiple spaces, space-only token, CJK
        let elrc_input = "\
[00:01.00]<00:01.00>Hello <00:01.50>world
[00:02.00]<00:02.00>Hello<00:02.50> world
[00:03.00]   <00:03.10>Hello\t  there<00:03.40>   <00:03.60>  friend  
[00:04.00]<00:04.00>さ<00:04.20>く<00:04.40>ら
";
        let elrc = parse_lrc(elrc_input);
        assert_eq!(elrc.len(), 4);
        for line in &elrc {
            assert_eq!(joined(line), line.text);
        }
        assert_eq!(elrc[0].text, "Hello world");
        assert_eq!(
            elrc[0]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello ", "world"]
        );
        assert_eq!(elrc[1].text, "Hello world");
        assert_eq!(
            elrc[1]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello ", "world"]
        );
        assert_eq!(elrc[2].text, "Hello there friend");
        assert_eq!(
            elrc[2]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello there ", "friend"]
        );
        assert_eq!(elrc[3].text, "さくら");
        assert_eq!(
            elrc[3]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["さ", "く", "ら"]
        );

        // 3. TTML: space between spans, no space between spans, space inside span, punctuation gap
        let ttml_input = r#"<tt><body><div>
            <p begin="1s" end="2s"><span begin="1s" end="1.5s">Hello</span> <span begin="1.5s" end="2s">world</span></p>
            <p begin="3s" end="4s"><span begin="3s" end="3.5s">Sun</span><span begin="3.5s" end="4s">flower</span></p>
            <p begin="5s" end="6s"><span begin="5s" end="5.4s">  Keep </span><span begin="5.4s" end="6s">  going  </span></p>
            <p begin="7s" end="8s"><span begin="7s" end="7.4s">Wait</span>, <span begin="7.5s" end="8s">now!</span></p>
        </div></body></tt>"#;
        let ttml = parse_ttml_lyrics(ttml_input);
        assert_eq!(ttml.len(), 4);
        for line in &ttml {
            assert_eq!(joined(line), line.text);
        }
        assert_eq!(ttml[0].text, "Hello world");
        assert_eq!(
            ttml[0]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello ", "world"]
        );
        assert_eq!(ttml[1].text, "Sunflower");
        assert_eq!(
            ttml[1]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Sun", "flower"]
        );
        assert_eq!(ttml[2].text, "Keep going");
        assert_eq!(
            ttml[2]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Keep ", "going"]
        );
        assert_eq!(ttml[3].text, "Wait, now!");
        assert_eq!(
            ttml[3]
                .words
                .as_ref()
                .unwrap()
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Wait, ", "now!"]
        );

        // 4. KRC: line_start + word_offset, metadata ignored, spacing normalized, CJK
        let krc_input = "\
[id:12345]
[ar:KuGou Artist]
[ti:KuGou Song]
[offset:0]
[15000,3000]<0,400,0>Hello<400,100,0>   <500,600,0>world
[10000,2000]<0,300,0>  First <300,400,0>  line  
[20000,1500]<0,300,0>月<300,300,0>亮
";
        let krc = parse_krc_lyrics(krc_input);
        assert_eq!(krc.len(), 3);
        for line in &krc {
            assert_eq!(joined(line), line.text);
        }
        assert_eq!(krc[0].start_ms, 10_000);
        assert_eq!(krc[0].end_ms, Some(12_000));
        assert_eq!(krc[0].text, "First line");
        assert_eq!(
            krc[0].words,
            Some(vec![
                LyricsWord {
                    start_ms: 10_000,
                    end_ms: 10_300,
                    text: "First ".to_string(),
                },
                LyricsWord {
                    start_ms: 10_300,
                    end_ms: 10_700,
                    text: "line".to_string(),
                },
            ])
        );
        assert_eq!(krc[1].start_ms, 15_000);
        assert_eq!(krc[1].end_ms, Some(18_000));
        assert_eq!(krc[1].text, "Hello world");
        assert_eq!(
            krc[1].words,
            Some(vec![
                LyricsWord {
                    start_ms: 15_000,
                    end_ms: 15_400,
                    text: "Hello ".to_string(),
                },
                LyricsWord {
                    start_ms: 15_500,
                    end_ms: 16_100,
                    text: "world".to_string(),
                },
            ])
        );
        assert_eq!(krc[2].start_ms, 20_000);
        assert_eq!(krc[2].text, "月亮");
    }

    #[test]
    fn parse_ttml_handles_nested_spans_and_backing_vocals() {
        let input = r#"<tt xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div>
            <p begin="1s" end="4s">
                <span begin="1s" end="1.8s">Main</span>
                <span ttm:role="x-bg"><span begin="2s" end="2.8s">ooh</span> <span begin="2.8s" end="3.5s">yeah</span></span>
                <span begin="3.5s" end="4s">now</span>
            </p>
            <p begin="5s" end="7s" ttm:role="x-bg"><span begin="5s" end="6s">backing</span> <span begin="6s" end="7s">vocals</span></p>
            <p begin="8s" end="9s" ttm:role="x-bg">(already wrapped)</p>
            <p begin="10s" end="11s" ttm:role="x-bg">plain backing</p>
        </div></body></tt>"#;

        let lines = parse_ttml_lyrics(input);
        assert_eq!(lines.len(), 4);

        assert_eq!(lines[0].text, "Main ooh yeah now");
        let w0 = lines[0].words.as_ref().unwrap();
        let joined0: String = w0.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined0, "Main ooh yeah now");
        assert_eq!(w0.len(), 4);
        assert_eq!(w0[1].text, "ooh ");
        assert_eq!(w0[1].start_ms, 2_000);
        assert_eq!(w0[2].text, "yeah ");
        assert_eq!(w0[2].start_ms, 2_800);
        assert_eq!(w0[3].text, "now");

        assert_eq!(lines[1].text, "(backing vocals)");
        let w1 = lines[1].words.as_ref().unwrap();
        assert_eq!(w1.len(), 2);
        assert_eq!(w1[0].text, "(backing ");
        assert_eq!(w1[1].text, "vocals)");
        let joined1: String = w1.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined1, "(backing vocals)");

        assert_eq!(lines[2].text, "(already wrapped)");
        assert_eq!(lines[2].words, None);

        assert_eq!(lines[3].text, "(plain backing)");
        assert_eq!(lines[3].words, None);
    }

    #[test]
    fn timestamps_fit_duration_validates_bounds_and_truncation() {
        assert!(timestamps_fit_duration(&[], 180_000));

        let valid_lines = vec![
            LyricsLine {
                start_ms: 10_000,
                end_ms: Some(15_000),
                text: "Line 1".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 10_000,
                    end_ms: 14_500,
                    text: "Line 1".to_string(),
                }]),
            },
            LyricsLine {
                start_ms: 170_000,
                end_ms: Some(179_000),
                text: "Line 2".to_string(),
                words: None,
            },
        ];
        // track_duration_ms == 0 always passes
        assert!(timestamps_fit_duration(&valid_lines, 0));
        // Within +30s margin passes
        assert!(timestamps_fit_duration(&valid_lines, 180_000));
        assert!(timestamps_fit_duration(&valid_lines, 150_000));
        // Wildly longer track mismatch (> duration + 30_000) fails
        assert!(!timestamps_fit_duration(&valid_lines, 148_000));

        // Word end_ms exceeding duration + 30_000 also fails
        let long_word_line = vec![LyricsLine {
            start_ms: 10_000,
            end_ms: None,
            text: "Word".to_string(),
            words: Some(vec![LyricsWord {
                start_ms: 10_000,
                end_ms: 215_000,
                text: "Word".to_string(),
            }]),
        }];
        assert!(!timestamps_fit_duration(&long_word_line, 180_000));

        // Obviously truncated mismatch: duration >= 90s, >= 5 lines, max_ts < duration / 5
        let truncated: Vec<LyricsLine> = (0..5)
            .map(|i| LyricsLine {
                start_ms: (i + 1) * 5_000,
                end_ms: Some((i + 1) * 5_000 + 2_000),
                text: format!("Line {i}"),
                words: None,
            })
            .collect();
        // max_ts = 27_000, track_duration_ms = 200_000 (200_000 / 5 = 40_000) -> rejected
        assert!(!timestamps_fit_duration(&truncated, 200_000));
        // Same lines on a 100s track (100_000 / 5 = 20_000) -> accepted
        assert!(timestamps_fit_duration(&truncated, 100_000));
        // Plain lyrics (max_ts == 0) -> accepted
        let plain = parse_plain_lyrics("a\nb\nc\nd\ne\nf");
        assert!(timestamps_fit_duration(&plain, 200_000));
    }

    #[test]
    fn strip_leading_metadata_lines_cleans_cjk_and_english_credits_and_preserves_real_lyrics() {
        // 1. CJK credits (including colon-required 词：/曲：) and trailing credits in LRC
        let lrc_with_credits = "\
[00:00.50]作词 : 方文山
[00:01.00]作詞：方文山
[00:01.50]作曲：周杰伦
[00:02.00]编曲 : 钟兴民
[00:02.50]制作人：周杰伦
[00:03.00]混音：杨大纬
[00:03.50]词：方文山
[00:04.00]曲：周杰伦
[00:04.50]OP: Warner Chappell
[00:15.20]素胚勾勒出青花笔锋浓转淡
[00:20.10]瓶身描绘的牡丹一如你初妆
[03:40.00]鸣谢：杰威尔音乐
[03:45.00]SP：Sony/ATV
";
        let cjk_lines = parse_lrc(lrc_with_credits);
        assert_eq!(cjk_lines.len(), 2);
        assert_eq!(cjk_lines[0].start_ms, 15_200);
        assert_eq!(cjk_lines[0].text, "素胚勾勒出青花笔锋浓转淡");
        assert_eq!(cjk_lines[1].text, "瓶身描绘的牡丹一如你初妆");

        // 2. Genuine CJK vocal lines starting with 词/曲 without colon are NOT stripped!
        let genuine_cjk = "\
[00:02.00]词不达意的心事
[00:06.00]曲终人散的时候
[00:10.00]依然记得你的微笑
";
        let genuine_lines = parse_lrc(genuine_cjk);
        assert_eq!(genuine_lines.len(), 3);
        assert_eq!(genuine_lines[0].start_ms, 2_000);
        assert_eq!(genuine_lines[0].text, "词不达意的心事");
        assert_eq!(genuine_lines[1].text, "曲终人散的时候");

        // 3. English credits (case-insensitive) + trailing credits + instrumental banner
        let english_with_credits = "\
[00:00.50]Lyrics by: John Lennon
[00:01.00]Composed by Paul McCartney
[00:01.50]Arranged by George Martin
[00:02.00]Produced by: George Martin
[00:02.50]Written by Lennon-McCartney
[00:03.00]Composer: Lennon
[00:12.34]Yesterday all my troubles seemed so far away
[00:18.00]Now it looks as though they're here to stay
[02:10.00]LRC by: SyncMaster
";
        let english_lines = parse_lrc(english_with_credits);
        assert_eq!(english_lines.len(), 2);
        assert_eq!(english_lines[0].start_ms, 12_340);
        assert_eq!(
            english_lines[0].text,
            "Yesterday all my troubles seemed so far away"
        );

        let instrumental =
            parse_lrc("[00:00.00]纯音乐，请欣赏\n[00:10.00]此歌曲为没有填词的纯音乐");
        assert!(instrumental.is_empty());

        // 4. Non-CJK song strips short leading CJK-only fragments while preserving first real vocal line's start_ms/end_ms/words
        let non_cjk_with_cjk_header = vec![
            LyricsLine {
                start_ms: 500,
                end_ms: Some(1_000),
                text: "迈克尔·杰克逊".to_string(),
                words: None,
            },
            LyricsLine {
                start_ms: 1_500,
                end_ms: Some(2_000),
                text: "经典名曲珍藏版".to_string(),
                words: None,
            },
            LyricsLine {
                start_ms: 14_500,
                end_ms: Some(18_000),
                text: "She was more like a beauty queen".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 14_500,
                    end_ms: 15_000,
                    text: "She ".to_string(),
                }]),
            },
            LyricsLine {
                start_ms: 18_000,
                end_ms: Some(22_000),
                text: "From a movie scene".to_string(),
                words: None,
            },
            LyricsLine {
                start_ms: 22_000,
                end_ms: Some(26_000),
                text: "I said don't mind, but what do you mean".to_string(),
                words: None,
            },
        ];
        let cleaned = strip_leading_metadata_lines(non_cjk_with_cjk_header);
        assert_eq!(cleaned.len(), 3);
        assert_eq!(cleaned[0].start_ms, 14_500);
        assert_eq!(cleaned[0].end_ms, Some(18_000));
        assert_eq!(cleaned[0].text, "She was more like a beauty queen");
        assert_eq!(cleaned[0].words.as_ref().map(Vec::len), Some(1));

        // 4b. Predominantly CJK song with a couple of English ad-libs keeps its CJK lines intact
        let cjk_dominant = parse_lrc(
            "[00:05.00]天青色等烟雨\n[00:08.00]而我在等你\n[00:12.00]炊烟袅袅升起\n[00:16.00]Oh yeah\n[00:20.00]Baby",
        );
        assert_eq!(cjk_dominant.len(), 5);
        assert_eq!(cjk_dominant[0].text, "天青色等烟雨");

        // 5. Plain lyrics, YRC, KRC, and TTML also strip leading/trailing credits
        let plain = parse_plain_lyrics("【作词：林夕】\nHello world\n(Produced by Someone)");
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].text, "Hello world");

        let yrc = parse_yrc_lyrics(
            "[0,1000](0,500,0)作词(500,500,0)：林夕\n[5000,2000](5000,500,0)Real (5500,500,0)verse",
        );
        assert_eq!(yrc.len(), 1);
        assert_eq!(yrc[0].start_ms, 5_000);
        assert_eq!(yrc[0].text, "Real verse");

        let krc = parse_krc_lyrics(
            "[0,1000]<0,500,0>作曲<500,500,0>：Someone\n[4000,2000]<0,500,0>Sing <500,500,0>now",
        );
        assert_eq!(krc.len(), 1);
        assert_eq!(krc[0].start_ms, 4_000);
        assert_eq!(krc[0].text, "Sing now");

        let ttml = parse_ttml_lyrics(
            r#"<tt><body><p begin="0s" end="2s">Lyrics by Someone</p><p begin="5s" end="8s"><span begin="5s" end="6s">First</span> <span begin="6s" end="8s">line</span></p></body></tt>"#,
        );
        assert_eq!(ttml.len(), 1);
        assert_eq!(ttml[0].start_ms, 5_000);
        assert_eq!(ttml[0].text, "First line");
    }
}
