/// Maximum allowed difference between track duration and lyrics candidate duration.
pub const DURATION_TOLERANCE_MS: u64 = 3_000;

const TOPIC_SUFFIX: &str = " - topic";

const NOISE_TAGS: &[&str] = &[
    "official video",
    "official audio",
    "official music video",
    "official lyric video",
    "official lyrics video",
    "official visualizer",
    "official visualiser",
    "official hd video",
    "official 4k video",
    "official 4k",
    "official hd",
    "music video",
    "lyric video",
    "lyrics video",
    "lyrics",
    "lyric",
    "audio",
    "audio only",
    "full audio",
    "video",
    "full video",
    "hd",
    "4k",
    "hq",
    "mv",
    "visualizer",
    "visualiser",
    "remaster",
    "remastered",
];

/// Normalizes a track title by stripping common video/audio noise tags in
/// `(...)` or `[...]` and collapsing repeated whitespace.
pub fn normalize_title(title: &str) -> String {
    let stripped = strip_noise_suffixes(title);
    collapse_whitespace(&stripped)
}

/// Normalizes an artist name by stripping a trailing ` - Topic` suffix
/// (case-insensitive) and collapsing repeated whitespace.
pub fn normalize_artist(artist: &str) -> String {
    let collapsed = collapse_whitespace(artist);
    let suffix_len = TOPIC_SUFFIX.len();

    if collapsed.len() >= suffix_len {
        let split_at = collapsed.len().saturating_sub(suffix_len);
        if let (Some(prefix), Some(suffix)) = (collapsed.get(..split_at), collapsed.get(split_at..))
        {
            if suffix.eq_ignore_ascii_case(TOPIC_SUFFIX) {
                return collapse_whitespace(prefix);
            }
        }
    }

    collapsed
}

/// Checks whether a candidate duration in seconds is within `DURATION_TOLERANCE_MS`
/// of `track_duration_ms`. Returns `false` for negative or non-finite values.
pub fn is_duration_within_tolerance(track_duration_ms: u64, candidate_duration_secs: f64) -> bool {
    if !candidate_duration_secs.is_finite() || candidate_duration_secs < 0.0 {
        return false;
    }

    let candidate_ms_f64 = (candidate_duration_secs * 1000.0).round();
    if !candidate_ms_f64.is_finite() || candidate_ms_f64 >= u64::MAX as f64 {
        return false;
    }

    let candidate_ms = candidate_ms_f64 as u64;
    track_duration_ms.abs_diff(candidate_ms) <= DURATION_TOLERANCE_MS
}

fn strip_noise_suffixes(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(next_open) = find_next_bracket(rest) {
        let (open_idx, close_char) = next_open;
        if let Some(before) = rest.get(..open_idx) {
            output.push_str(before);
        }

        let Some(after_open_idx) = open_idx.checked_add(1) else {
            break;
        };
        let Some(after_open) = rest.get(after_open_idx..) else {
            break;
        };

        if let Some(rel_close_idx) = after_open.find(close_char) {
            let inner = after_open.get(..rel_close_idx).unwrap_or_default();
            if !is_noise_tag(inner) {
                let end_idx = after_open_idx
                    .saturating_add(rel_close_idx)
                    .saturating_add(close_char.len_utf8());
                if let Some(original_segment) = rest.get(open_idx..end_idx) {
                    output.push_str(original_segment);
                }
            } else {
                output.push(' ');
            }

            let next_start = rel_close_idx.saturating_add(close_char.len_utf8());
            rest = after_open.get(next_start..).unwrap_or_default();
        } else {
            if let Some(remainder) = rest.get(open_idx..) {
                output.push_str(remainder);
            }
            rest = "";
        }
    }

    output.push_str(rest);
    output
}

fn find_next_bracket(input: &str) -> Option<(usize, char)> {
    input.char_indices().find_map(|(idx, ch)| match ch {
        '(' => Some((idx, ')')),
        '[' => Some((idx, ']')),
        _ => None,
    })
}

pub(crate) fn is_noise_tag(inner: &str) -> bool {
    let normalized = collapse_whitespace(inner).to_ascii_lowercase();
    NOISE_TAGS.contains(&normalized.as_str())
}

pub(crate) fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_title_strips_common_noise_tags_and_collapses_space() {
        assert_eq!(
            normalize_title("Instant Crush (Official Video)"),
            "Instant Crush"
        );
        assert_eq!(
            normalize_title("  Blinding   Lights  [Official Audio]  "),
            "Blinding Lights"
        );
        assert_eq!(
            normalize_title("Midnight City (Official Music Video) [4K]"),
            "Midnight City"
        );
        assert_eq!(
            normalize_title("Starboy (Official Lyric Video) (HD)"),
            "Starboy"
        );
        assert_eq!(normalize_title("Song Title [Lyric Video]"), "Song Title");
        assert_eq!(
            normalize_title("Track Name (Official Visualizer) [Remastered]"),
            "Track Name"
        );
        assert_eq!(normalize_title("Track (Lyrics) [Audio]"), "Track");
        assert_eq!(
            normalize_title("Track (feat. Someone) (Official Video)"),
            "Track (feat. Someone)"
        );
        assert_eq!(
            normalize_title("Unclosed (Official Video"),
            "Unclosed (Official Video"
        );
    }

    #[test]
    fn normalize_artist_strips_topic_suffix_case_insensitively() {
        assert_eq!(normalize_artist("Daft Punk - Topic"), "Daft Punk");
        assert_eq!(normalize_artist("  The   Weeknd  -  TOPIC  "), "The Weeknd");
        assert_eq!(normalize_artist("Radiohead"), "Radiohead");
        assert_eq!(normalize_artist("Topic"), "Topic");
    }

    #[test]
    fn duration_tolerance_boundaries_and_invalid_values() {
        assert!(is_duration_within_tolerance(180_000, 180.0));
        assert!(is_duration_within_tolerance(180_000, 183.0));
        assert!(is_duration_within_tolerance(180_000, 177.0));
        assert!(!is_duration_within_tolerance(180_000, 183.001));
        assert!(!is_duration_within_tolerance(180_000, 176.999));
        assert!(!is_duration_within_tolerance(180_000, -1.0));
        assert!(!is_duration_within_tolerance(180_000, f64::NAN));
        assert!(!is_duration_within_tolerance(180_000, f64::INFINITY));
        assert!(!is_duration_within_tolerance(180_000, f64::NEG_INFINITY));
        assert!(!is_duration_within_tolerance(180_000, 1e30));
    }
}
