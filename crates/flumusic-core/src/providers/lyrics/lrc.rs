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
}
