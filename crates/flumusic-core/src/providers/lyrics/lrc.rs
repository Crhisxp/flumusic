use crate::domain::LyricsLine;

/// Parses synchronized LRC text into sorted `LyricsLine` entries.
///
/// Supports `[mm:ss.xx]` (centiseconds), `[mm:ss.xxx]` (milliseconds),
/// `[mm:ss]` timestamps, and multiple timestamps per line.
/// Metadata tags (e.g. `[ar:...]`, `[ti:...]`, `[al:...]`, `[offset:...]`)
/// and blank lines are ignored. Each line's `end_ms` is set to the next line's
/// `start_ms` (`None` for the last line). `words` is always `None` in v1.
pub fn parse_lrc(input: &str) -> Vec<LyricsLine> {
    let mut entries: Vec<(u64, String)> = Vec::new();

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

        let text = rest.trim();
        if timestamps.is_empty() || text.is_empty() {
            continue;
        }

        for start_ms in timestamps {
            entries.push((start_ms, text.to_string()));
        }
    }

    entries.sort_by_key(|(start_ms, _)| *start_ms);

    let mut iter = entries.into_iter().peekable();
    let mut lines = Vec::new();
    while let Some((start_ms, text)) = iter.next() {
        let end_ms = iter.peek().map(|(next_start_ms, _)| *next_start_ms);
        lines.push(LyricsLine {
            start_ms,
            end_ms,
            text,
            words: None,
        });
    }

    lines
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
}
