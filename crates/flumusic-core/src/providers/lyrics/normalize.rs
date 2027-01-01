use std::collections::HashSet;

/// Maximum allowed difference between track duration and lyrics candidate duration.
pub const DURATION_TOLERANCE_MS: u64 = 3_000;

const TOPIC_SUFFIX: &str = " - topic";

const VERSION_KEYWORDS: &[&str] = &[
    "live",
    "remix",
    "acoustic",
    "unplugged",
    "instrumental",
    "karaoke",
    "slowed",
    "demo",
    "dub",
    "acapella",
    "cover",
    "orchestral",
    "symphonic",
];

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

/// Normalizes a track title for lyrics lookup and canonical caching.
///
/// Applies [`normalize_title`] and additionally strips collaborator clauses
/// (`(ft. ...)`, `(feat. ...)`, `[feat. ...]`, `ft. ...`, `feat. ...`,
/// `featuring ...`) as well as trailing unparenthesized noise suffixes after
/// ` - ` or ` | ` (e.g. `Official Video`, `Lyrics`, `Audio`, `HD`, `4K`).
pub fn normalize_title_for_lyrics(title: &str) -> String {
    let base = normalize_title(title);
    let without_brackets = strip_bracketed_collaborators(&base);
    let mut current = collapse_whitespace(&without_brackets);

    loop {
        let after_noise = strip_trailing_noise_separators(&current);
        let after_collab = strip_unbracketed_collaborators(&after_noise);
        let next = collapse_whitespace(&after_collab);
        if next == current {
            break;
        }
        current = next;
    }

    current
}

/// Normalizes a track title for lyrics lookup using the known artist name as context.
///
/// In addition to [`normalize_title_for_lyrics`], strips a redundant leading `"Artist - "`
/// (or `"Artist & Guest - "`, `"Artist feat. Guest - "`, `"Artist – "`, `"Artist — "`)
/// prefix commonly found on YouTube video uploads (e.g. `"Daft Punk - Instant Crush"` ->
/// `"Instant Crush"`, `"Artist & Guest - Song (Official Video)"` -> `"Song"`) and trailing
/// `" | ..."` channel/label suffixes (e.g. `"| VEVO"`).
pub fn normalize_title_for_lyrics_with_artist(title: &str, artist: &str) -> String {
    let mut current = strip_trailing_pipe_channel_suffix(title);
    let norm_artist = normalize_artist_for_lyrics(artist).to_lowercase();
    let primary_artist = normalize_artist_for_enhanced_search(artist).to_lowercase();
    if !norm_artist.is_empty() || !primary_artist.is_empty() {
        for sep in [" - ", " – ", " — ", " : "] {
            if let Some((prefix, rest)) = current.split_once(sep) {
                let norm_prefix = normalize_artist_for_lyrics(prefix).to_lowercase();
                let primary_prefix = normalize_artist_for_enhanced_search(prefix).to_lowercase();
                let matches_artist = (!norm_artist.is_empty() && norm_prefix == norm_artist)
                    || (!primary_artist.is_empty() && primary_prefix == primary_artist)
                    || (!norm_prefix.is_empty() && norm_prefix == primary_artist)
                    || (!primary_prefix.is_empty() && primary_prefix == norm_artist);
                if matches_artist && !rest.trim().is_empty() {
                    current = rest.trim().to_string();
                    break;
                }
            }
        }
    }
    normalize_title_for_lyrics(&current)
}

fn strip_trailing_pipe_channel_suffix(input: &str) -> String {
    let trimmed = input.trim();
    if let Some((head, _tail)) = trimmed.split_once(" | ") {
        let cleaned = head.trim();
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    trimmed.to_string()
}

/// Normalizes an artist name for lyrics lookup and canonical caching.
///
/// Applies [`normalize_artist`] (stripping ` - Topic`) and removes collaborator
/// clauses (`ft.`, `feat.`, `featuring`).
pub fn normalize_artist_for_lyrics(artist: &str) -> String {
    let base = normalize_artist(artist);
    let without_brackets = strip_bracketed_collaborators(&base);
    let without_unbracketed = strip_unbracketed_collaborators(&without_brackets);
    collapse_whitespace(&without_unbracketed)
}

/// Normalizes a track title for enhanced lyrics provider searches.
///
/// Applies [`normalize_title_for_lyrics`] and additionally strips common
/// version/remix/edition tags such as `(Remix)`, `[Radio Edit]`, `(Single Version)`,
/// `(Explicit)`, `(Clean)`, `(Acoustic)`, `(Live)`, `(2023 Remaster)`, and trailing
/// `- Remix` / `- Acoustic` / `- Live` suffixes. Falls back to
/// [`normalize_title_for_lyrics`] if stripping would produce an empty title.
pub fn normalize_title_for_enhanced_search(title: &str) -> String {
    let base = normalize_title_for_lyrics(title);
    let without_brackets = strip_matching_brackets(&base, is_enhanced_search_noise_tag);
    let mut current = collapse_whitespace(&without_brackets);

    loop {
        let after_noise = strip_trailing_separators_with(&current, is_enhanced_search_noise_tag);
        let after_collab = strip_unbracketed_collaborators(&after_noise);
        let next = collapse_whitespace(&after_collab);
        if next == current {
            break;
        }
        current = next;
    }

    fallback_non_empty(&current, &base)
}

/// Normalizes an artist name for enhanced lyrics searches by stripping `- Topic`,
/// collaborator clauses (`feat.`/`ft.`/`featuring`), and multi-artist separators
/// (`,`, `&`, `/`, `x`, `×`, `+`, `;`, `vs.`, `with`) to extract the primary artist.
pub fn normalize_artist_for_enhanced_search(artist: &str) -> String {
    let base = normalize_artist_for_lyrics(artist);
    let primary = split_primary_artist(&base);
    fallback_non_empty(&primary, &base)
}

/// Builds a deterministic lowercase cache key combining normalized title,
/// normalized artist, and duration quantized into 5-second buckets
/// (`(duration_ms + 2_500) / 5_000`).
pub fn canonical_lyrics_cache_key(title: &str, artist: &str, duration_ms: u64) -> String {
    let norm_title = normalize_title_for_lyrics(title).to_lowercase();
    let norm_artist = normalize_artist_for_lyrics(artist).to_lowercase();
    let duration_bucket = duration_ms.saturating_add(2_500) / 5_000;
    format!("{norm_artist}::{norm_title}::{duration_bucket}")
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
    strip_matching_brackets(input, is_noise_tag)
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

fn is_enhanced_search_noise_tag(inner: &str) -> bool {
    if is_noise_tag(inner) {
        return true;
    }
    let normalized = collapse_whitespace(inner).to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    matches!(
        normalized.as_str(),
        "remix"
            | "radio edit"
            | "radio version"
            | "radio mix"
            | "single version"
            | "album version"
            | "album edit"
            | "original mix"
            | "extended mix"
            | "extended version"
            | "club mix"
            | "dub mix"
            | "instrumental"
            | "karaoke"
            | "explicit"
            | "clean"
            | "clean version"
            | "explicit version"
            | "edited"
            | "acoustic"
            | "acoustic version"
            | "unplugged"
            | "live"
            | "live version"
            | "live session"
            | "sped up"
            | "slowed"
            | "slowed + reverb"
            | "slowed & reverb"
            | "nightcore"
            | "deluxe"
            | "deluxe edition"
            | "bonus track"
            | "anniversary edition"
    ) || normalized.ends_with(" remix")
        || normalized.ends_with(" radio edit")
        || normalized.ends_with(" remaster")
        || normalized.ends_with(" remastered")
        || normalized.ends_with(" mix")
        || normalized.ends_with(" version")
        || normalized.starts_with("remastered ")
        || normalized.starts_with("live at ")
        || normalized.starts_with("live in ")
        || normalized.starts_with("live from ")
        || normalized.starts_with("acoustic ")
}

fn split_primary_artist(input: &str) -> String {
    const SEPARATORS: &[&str] = &[
        ", ", " & ", " / ", " × ", " + ", "; ", " x ", " vs. ", " vs ", " with ", " con ",
    ];
    let lower = input.to_ascii_lowercase();
    let mut earliest: Option<usize> = None;

    for sep in SEPARATORS {
        if let Some(idx) = lower.find(sep) {
            earliest = Some(match earliest {
                Some(prev) => prev.min(idx),
                None => idx,
            });
        }
    }

    match earliest {
        Some(idx) => collapse_whitespace(input.get(..idx).unwrap_or_default()),
        None => input.to_string(),
    }
}

pub(crate) fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_bracketed_collaborators(input: &str) -> String {
    strip_matching_brackets(input, is_collaborator_tag)
}

fn strip_matching_brackets<F>(input: &str, predicate: F) -> String
where
    F: Fn(&str) -> bool,
{
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while let Some((open_idx, close_char)) = find_next_bracket(rest) {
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
            if !predicate(inner) {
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

fn is_collaborator_tag(inner: &str) -> bool {
    let normalized = collapse_whitespace(inner).to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "ft" | "ft." | "feat" | "feat." | "featuring"
    ) || normalized.starts_with("ft. ")
        || normalized.starts_with("ft ")
        || normalized.starts_with("feat. ")
        || normalized.starts_with("feat ")
        || normalized.starts_with("featuring ")
        || normalized.starts_with("with ")
        || normalized.starts_with("con ")
}

fn strip_trailing_noise_separators(input: &str) -> String {
    strip_trailing_separators_with(input, is_noise_tag)
}

fn strip_trailing_separators_with<F>(input: &str, predicate: F) -> String
where
    F: Fn(&str) -> bool,
{
    let mut current = input.to_string();
    loop {
        let mut stripped = None;
        let dash_split = current.rsplit_once(" - ");
        let pipe_split = current.rsplit_once(" | ");

        let candidate = match (dash_split, pipe_split) {
            (Some((p1, s1)), Some((p2, s2))) => {
                if p1.len() >= p2.len() {
                    Some((p1, s1))
                } else {
                    Some((p2, s2))
                }
            }
            (Some(pair), None) | (None, Some(pair)) => Some(pair),
            (None, None) => None,
        };

        if let Some((prefix, suffix)) = candidate {
            if predicate(suffix) {
                stripped = Some(collapse_whitespace(prefix));
            }
        }

        match stripped {
            Some(next) => current = next,
            None => break,
        }
    }
    current
}

fn strip_unbracketed_collaborators(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut cut_at: Option<usize> = None;

    for (idx, ch) in lower.char_indices() {
        if !ch.is_whitespace() {
            continue;
        }
        let Some(after_ws_idx) = idx.checked_add(ch.len_utf8()) else {
            continue;
        };
        let Some(tail) = lower.get(after_ws_idx..) else {
            continue;
        };
        let is_collab = tail.starts_with("ft.")
            || tail.starts_with("feat.")
            || tail == "featuring"
            || tail.starts_with("featuring ");
        if is_collab {
            cut_at = Some(idx);
            break;
        }
    }

    let Some(idx) = cut_at else {
        return input.to_string();
    };

    let prefix = input.get(..idx).unwrap_or_default().trim_end();
    let cleaned = prefix
        .strip_suffix(" -")
        .or_else(|| prefix.strip_suffix(" |"))
        .unwrap_or(prefix)
        .trim_end();
    cleaned.to_string()
}

pub(crate) fn extract_version_keywords(title: &str) -> HashSet<&'static str> {
    let tokens: Vec<String> = title
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(str::to_lowercase)
        .collect();

    let mut found = HashSet::new();
    for tok in &tokens {
        for &kw in VERSION_KEYWORDS {
            if tok == kw {
                found.insert(kw);
            }
        }
    }

    for pair in tokens.windows(2) {
        if let [first, second] = pair {
            if first == "sped" && second == "up" {
                found.insert("sped up");
            } else if first == "a" && second == "cappella" {
                found.insert("acapella");
            }
        }
    }

    found
}

/// Checks whether a candidate title's version qualifiers (`live`, `remix`,
/// `acoustic`, `unplugged`, `instrumental`, `karaoke`, `sped up`, `slowed`,
/// `demo`, `dub`, `acapella`/`a cappella`, `cover`, `orchestral`, `symphonic`)
/// are compatible with `requested_title`.
pub fn is_version_compatible(requested_title: &str, candidate_title: &str) -> bool {
    let req_keywords = extract_version_keywords(requested_title);
    let cand_keywords = extract_version_keywords(candidate_title);

    req_keywords == cand_keywords
}

pub(crate) fn fallback_non_empty(preferred: &str, fallback: &str) -> String {
    let trimmed = preferred.trim();
    if trimmed.is_empty() {
        fallback.trim().to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn text_similarity_score(target: &str, candidate: &str) -> i64 {
    if target.is_empty() || candidate.is_empty() {
        return 0;
    }
    if target == candidate {
        return 100;
    }
    if candidate.contains(target) || target.contains(candidate) {
        return 65;
    }

    let target_words: Vec<&str> = target.split_whitespace().collect();
    let candidate_words: Vec<&str> = candidate.split_whitespace().collect();
    if target_words.is_empty() || candidate_words.is_empty() {
        return 0;
    }
    let overlap = target_words
        .iter()
        .filter(|w| candidate_words.contains(w))
        .count();
    if overlap == 0 {
        0
    } else {
        i64::try_from(overlap.saturating_mul(40) / target_words.len()).unwrap_or(0)
    }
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

    #[test]
    fn normalize_title_for_lyrics_strips_collaborators_and_trailing_separators() {
        assert_eq!(
            normalize_title_for_lyrics("Starboy (ft. Daft Punk) (Official Video)"),
            "Starboy"
        );
        assert_eq!(
            normalize_title_for_lyrics("Peaches (feat. Daniel Caesar, Giveon) [Official Audio]"),
            "Peaches"
        );
        assert_eq!(
            normalize_title_for_lyrics("Song Name [feat. Someone] [HD]"),
            "Song Name"
        );
        assert_eq!(
            normalize_title_for_lyrics("Song Name [ft. Someone] (4K)"),
            "Song Name"
        );
        assert_eq!(
            normalize_title_for_lyrics("Song Name (featuring Guest)"),
            "Song Name"
        );
        assert_eq!(
            normalize_title_for_lyrics("Track ft. Guest A & Guest B"),
            "Track"
        );
        assert_eq!(
            normalize_title_for_lyrics("Track feat. Guest - Official Video"),
            "Track"
        );
        assert_eq!(
            normalize_title_for_lyrics("Track featuring Guest | Lyrics"),
            "Track"
        );
        assert_eq!(normalize_title_for_lyrics("Track - Audio | HD"), "Track");
        assert_eq!(normalize_title_for_lyrics("Track | 4K"), "Track");
        assert_eq!(normalize_title_for_lyrics("Track - feat. Someone"), "Track");
        assert_eq!(normalize_title_for_lyrics("Afterlife"), "Afterlife");
        assert_eq!(
            normalize_title_for_lyrics("Defeating Giants"),
            "Defeating Giants"
        );
        assert_eq!(normalize_title_for_lyrics("A Great Feat"), "A Great Feat");
    }

    #[test]
    fn normalize_artist_for_lyrics_strips_topic_and_collaborators() {
        assert_eq!(
            normalize_artist_for_lyrics("Daft Punk - Topic"),
            "Daft Punk"
        );
        assert_eq!(
            normalize_artist_for_lyrics("The Weeknd ft. Daft Punk - Topic"),
            "The Weeknd"
        );
        assert_eq!(normalize_artist_for_lyrics("Artist feat. Guest"), "Artist");
        assert_eq!(
            normalize_artist_for_lyrics("Artist (feat. Guest)"),
            "Artist"
        );
        assert_eq!(
            normalize_artist_for_lyrics("Artist [featuring Guest]"),
            "Artist"
        );
        assert_eq!(
            normalize_artist_for_lyrics("Artist featuring Guest"),
            "Artist"
        );
    }

    #[test]
    fn canonical_lyrics_cache_key_is_lowercase_and_5s_bucketed() {
        let key_a = canonical_lyrics_cache_key(
            "Instant Crush (feat. Julian Casablancas) - Official Video",
            "Daft Punk - Topic",
            180_000,
        );
        let key_b =
            canonical_lyrics_cache_key("  instant crush [HD] ", "daft punk feat. someone", 182_499);
        let key_c = canonical_lyrics_cache_key("Instant Crush", "Daft Punk", 177_500);
        assert_eq!(key_a, "daft punk::instant crush::36");
        assert_eq!(key_a, key_b);
        assert_eq!(key_a, key_c);

        // Next 5s bucket starts at 182_500 ms: (182_500 + 2_500) / 5_000 == 37
        let key_next_bucket = canonical_lyrics_cache_key("Instant Crush", "Daft Punk", 182_500);
        assert_eq!(key_next_bucket, "daft punk::instant crush::37");
    }

    #[test]
    fn normalize_for_enhanced_search_cleans_remix_edition_and_multi_artist_separators() {
        assert_eq!(
            normalize_title_for_enhanced_search("Blinding Lights (Remix)"),
            "Blinding Lights"
        );
        assert_eq!(
            normalize_title_for_enhanced_search("Midnight City [Club Remix] (Radio Edit)"),
            "Midnight City"
        );
        assert_eq!(
            normalize_title_for_enhanced_search("Summertime Sadness (Cedric Gervais Remix)"),
            "Summertime Sadness"
        );
        assert_eq!(
            normalize_title_for_enhanced_search("Track (Single Version) [Explicit]"),
            "Track"
        );
        assert_eq!(
            normalize_title_for_enhanced_search("Track (Clean) (Acoustic) (Live at Wembley)"),
            "Track"
        );
        assert_eq!(
            normalize_title_for_enhanced_search("Track - Remix"),
            "Track"
        );
        assert_eq!(
            normalize_title_for_enhanced_search("Track (2023 Remaster) - Live"),
            "Track"
        );
        assert_eq!(normalize_title_for_enhanced_search("(Remix)"), "(Remix)");

        assert_eq!(
            normalize_artist_for_enhanced_search("Daft Punk, Pharrell Williams - Topic"),
            "Daft Punk"
        );
        assert_eq!(
            normalize_artist_for_enhanced_search("Artist A & Artist B feat. Guest"),
            "Artist A"
        );
        assert_eq!(
            normalize_artist_for_enhanced_search("Artist A / Artist B"),
            "Artist A"
        );
        assert_eq!(
            normalize_artist_for_enhanced_search("Artist A x Artist B"),
            "Artist A"
        );
        assert_eq!(
            normalize_artist_for_enhanced_search("Martin Garrix con Carolina Liar"),
            "Martin Garrix"
        );
        assert_eq!(
            normalize_title_for_lyrics("Smile (con Carolina Liar)"),
            "Smile"
        );
        assert_eq!(
            normalize_title_for_lyrics("Smile (with Carolina Liar)"),
            "Smile"
        );
        // Unbracketed "with"/"con" inside a title is preserved (e.g. "Stay With Me").
        assert_eq!(normalize_title_for_lyrics("Stay With Me"), "Stay With Me");
        assert_eq!(normalize_title_for_lyrics("Baila Conmigo"), "Baila Conmigo");
    }

    #[test]
    fn normalize_title_with_artist_strips_general_artist_dash_prefixes_including_collabs_and_non_latin(
    ) {
        assert_eq!(
            normalize_title_for_lyrics_with_artist(
                "Artist A & Artist B - Neon Horizon (Official Video)",
                "Artist A"
            ),
            "Neon Horizon"
        );
        assert_eq!(
            normalize_title_for_lyrics_with_artist(
                "Artist A feat. Guest - Midnight Run | VEVO",
                "Artist A, Guest"
            ),
            "Midnight Run"
        );
        assert_eq!(
            normalize_title_for_lyrics_with_artist("歌い手 – 新しい世界 (MV)", "歌い手 - Topic"),
            "新しい世界"
        );
        assert_eq!(
            normalize_title_for_lyrics_with_artist("Spider-Man - Main Theme", "Danny Elfman"),
            "Spider-Man - Main Theme"
        );
    }

    #[test]
    fn is_version_compatible_rejects_mismatched_editions_and_accepts_matching_ones() {
        assert!(is_version_compatible(
            "Hotel California",
            "Hotel California (2013 Remaster)"
        ));
        assert!(is_version_compatible(
            "Hotel California (Live)",
            "Hotel California (Live at Hell Freezes Over)"
        ));
        assert!(is_version_compatible(
            "Song (A Cappella)",
            "Song (Acapella)"
        ));

        for variant in [
            "Song (Live)",
            "Song [Remix]",
            "Song - Acoustic",
            "Song (Unplugged)",
            "Song (Instrumental)",
            "Song (Karaoke)",
            "Song (Sped Up)",
            "Song (Slowed)",
            "Song (Demo)",
            "Song (Dub)",
            "Song (Acapella)",
            "Song (A Cappella)",
            "Song (Cover)",
            "Song (Orchestral)",
            "Song (Symphonic)",
        ] {
            assert!(
                !is_version_compatible("Song", variant),
                "expected studio track to reject {variant}"
            );
            assert!(
                !is_version_compatible(variant, "Song"),
                "expected {variant} to reject studio track"
            );
        }
    }
}
