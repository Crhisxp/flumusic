use crate::domain::{LyricsKind, LyricsLine, LyricsPayload, LyricsSource, LyricsWord};

struct WordSegment {
    start_ms: u64,
    text: String,
}

struct ParsedLrcEntry {
    start_ms: u64,
    text: String,
    raw_words: Option<Vec<WordSegment>>,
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

/// Parses NetEase YRC word-by-word lyrics (`[line_start,line_dur](word_start,word_dur,0)word...`)
/// into sorted `LyricsLine` entries with `words: Some(Vec<LyricsWord>)`.
pub fn parse_yrc_lyrics(input: &str) -> Vec<LyricsLine> {
    let mut lines = Vec::new();

    for raw_line in input.lines() {
        let trimmed = raw_line.trim();
        let Some(after_open) = trimmed.strip_prefix('[') else {
            continue;
        };
        let Some((header, body)) = after_open.split_once(']') else {
            continue;
        };
        let Some((line_start_str, line_dur_str)) = header.split_once(',') else {
            continue;
        };
        let Some(line_start_ms) = parse_digits_u64(line_start_str.trim()) else {
            continue;
        };
        let Some(line_dur_ms) = parse_digits_u64(line_dur_str.trim()) else {
            continue;
        };

        let (text, words) = parse_yrc_line_words(body);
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
    lines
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
        let line_text = extract_ttml_plain_text(inner);
        if line_text.is_empty() {
            continue;
        }

        let words = parse_ttml_span_words(inner, end_ms);
        lines.push(LyricsLine {
            start_ms,
            end_ms,
            text: line_text,
            words,
        });
    }

    lines.sort_by_key(|line| line.start_ms);
    lines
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
            .map(|segments| finalize_words(&segments, end_ms));
        lines.push(LyricsLine {
            start_ms: entry.start_ms,
            end_ms,
            text: entry.text,
            words,
        });
    }

    lines
}

/// Parses plain (unsynchronized) lyrics text into `LyricsLine` entries,
/// preserving line order and trimming empty lines.
pub fn parse_plain_lyrics(input: &str) -> Vec<LyricsLine> {
    input
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| LyricsLine {
            start_ms: 0,
            end_ms: None,
            text: line.to_string(),
            words: None,
        })
        .collect()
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

fn parse_enhanced_lrc_segments(
    rest: &str,
    line_start_ms: u64,
) -> (String, Option<Vec<WordSegment>>) {
    let mut clean_text = String::with_capacity(rest.len());
    let mut segments: Vec<WordSegment> = Vec::new();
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
                    let word_text = current_buf.trim();
                    if let Some(prev_start) = current_start_ms {
                        segments.push(WordSegment {
                            start_ms: prev_start,
                            text: word_text.to_string(),
                        });
                    } else if !word_text.is_empty() {
                        segments.push(WordSegment {
                            start_ms: line_start_ms,
                            text: word_text.to_string(),
                        });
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
        segments.push(WordSegment {
            start_ms: last_start,
            text: current_buf.trim().to_string(),
        });
    }

    let cleaned = clean_text.trim().to_string();
    if cleaned.is_empty() {
        return (String::new(), None);
    }

    (cleaned, Some(segments))
}

fn finalize_words(segments: &[WordSegment], line_end_ms: Option<u64>) -> Vec<LyricsWord> {
    let mut words = Vec::with_capacity(segments.len());
    for (idx, seg) in segments.iter().enumerate() {
        if seg.text.is_empty() {
            continue;
        }
        let next_ts = segments.get(idx + 1).map(|next_seg| next_seg.start_ms);
        let end_ms = next_ts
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

fn parse_yrc_line_words(body: &str) -> (String, Option<Vec<LyricsWord>>) {
    let mut line_text = String::with_capacity(body.len());
    let mut words: Vec<LyricsWord> = Vec::new();
    let mut current_word: Option<(u64, u64)> = None;
    let mut current_buf = String::new();
    let mut has_word_tags = false;
    let mut cursor = 0usize;

    while let Some(tail) = body.get(cursor..) {
        if tail.is_empty() {
            break;
        }
        let Some(rel_open) = tail.find('(') else {
            line_text.push_str(tail);
            current_buf.push_str(tail);
            break;
        };

        if let Some(before) = tail.get(..rel_open) {
            line_text.push_str(before);
            current_buf.push_str(before);
        }

        let after_open_idx = cursor + rel_open + 1;
        let after_open = body.get(after_open_idx..).unwrap_or("");
        if let Some(rel_close) = after_open.find(')') {
            if let Some(tag_inner) = after_open.get(..rel_close) {
                if let Some((word_start, word_dur)) = parse_yrc_word_tag(tag_inner) {
                    has_word_tags = true;
                    if let Some((prev_start, prev_dur)) = current_word.take() {
                        push_yrc_word(&mut words, prev_start, prev_dur, &current_buf);
                    }
                    current_buf.clear();
                    current_word = Some((word_start, word_dur));
                    cursor = after_open_idx + rel_close + 1;
                    continue;
                }
            }
        }

        line_text.push('(');
        current_buf.push('(');
        cursor = after_open_idx;
    }

    if let Some((last_start, last_dur)) = current_word {
        push_yrc_word(&mut words, last_start, last_dur, &current_buf);
    }

    let cleaned = line_text.trim().to_string();
    if cleaned.is_empty() {
        return (String::new(), None);
    }

    let words_opt = if has_word_tags && !words.is_empty() {
        Some(words)
    } else {
        None
    };
    (cleaned, words_opt)
}

fn push_yrc_word(words: &mut Vec<LyricsWord>, start_ms: u64, dur_ms: u64, raw_text: &str) {
    let trimmed = raw_text.trim();
    if !trimmed.is_empty() {
        words.push(LyricsWord {
            start_ms,
            end_ms: start_ms.saturating_add(dur_ms),
            text: trimmed.to_string(),
        });
    }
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

fn parse_ttml_span_words(inner: &str, line_end_ms: Option<u64>) -> Option<Vec<LyricsWord>> {
    let lower = inner.to_ascii_lowercase();
    let mut raw_words: Vec<(u64, Option<u64>, String)> = Vec::new();
    let mut cursor = 0usize;

    while let Some(tail_lower) = lower.get(cursor..) {
        let Some(rel_span) = find_tag_start(tail_lower, "span") else {
            break;
        };
        let tag_start = cursor + rel_span;
        let Some(after_name) = lower.get(tag_start + 5..) else {
            break;
        };
        let Some((rel_gt, self_closing)) = find_tag_close(after_name) else {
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

        let Some(close_rel) = lower.get(content_start..).and_then(|s| s.find("</span>")) else {
            cursor = content_start;
            continue;
        };
        let content_end = content_start + close_rel;
        cursor = content_end + 7;

        let Some(start_ms) = extract_xml_attr(attrs_raw, "begin").and_then(parse_ttml_timestamp_ms)
        else {
            continue;
        };
        let end_ms = extract_xml_attr(attrs_raw, "end")
            .and_then(parse_ttml_timestamp_ms)
            .or_else(|| {
                extract_xml_attr(attrs_raw, "dur")
                    .and_then(parse_ttml_timestamp_ms)
                    .map(|dur| start_ms.saturating_add(dur))
            });

        let span_text =
            extract_ttml_plain_text(inner.get(content_start..content_end).unwrap_or(""));
        if !span_text.is_empty() {
            raw_words.push((start_ms, end_ms, span_text));
        }
    }

    if raw_words.is_empty() {
        return None;
    }

    let mut words = Vec::with_capacity(raw_words.len());
    for (idx, (start_ms, end_opt, text)) in raw_words.iter().enumerate() {
        let next_start = raw_words.get(idx + 1).map(|(next_s, _, _)| *next_s);
        let end_ms = (*end_opt)
            .or(next_start)
            .or(line_end_ms)
            .unwrap_or(*start_ms)
            .max(*start_ms);
        words.push(LyricsWord {
            start_ms: *start_ms,
            end_ms,
            text: text.clone(),
        });
    }

    Some(words)
}

fn extract_ttml_plain_text(raw: &str) -> String {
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

    let decoded = decode_xml_entities(&stripped);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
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
                    text: "Hello".to_string(),
                },
                LyricsWord {
                    start_ms: 10_500,
                    end_ms: 11_200,
                    text: "world".to_string(),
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
                    text: "Closing".to_string(),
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
                    text: "Lead".to_string(),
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
                    text: "Hello".to_string(),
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
                    text: "Hello".to_string(),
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
}
