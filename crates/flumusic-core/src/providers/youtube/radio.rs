use std::collections::{HashSet, VecDeque};

use serde_json::{json, Value};

use crate::domain::{PlaybackError, ProviderId, Track, TrackId};
use crate::providers::http::HttpRequest;
use crate::providers::lyrics::normalize::{
    collapse_whitespace, is_noise_tag, normalize_artist, normalize_title,
};

use super::innertube::{
    build_innertube_request_with_options, extract_text, parse_duration_text_ms, InnerTubeClient,
};

/// Base URL for YouTube Music InnerTube requests.
pub const YOUTUBE_MUSIC_BASE_URL: &str = "https://music.youtube.com";

/// InnerTube `/next` endpoint path used for radio/autoplay queues.
pub const INNERTUBE_NEXT_PATH: &str = "/youtubei/v1/next";

/// Playlist prefix for YouTube Music `RDAMVM<videoId>` radio mixes.
pub const RADIO_PLAYLIST_PREFIX: &str = "RDAMVM";

/// Minimum allowed duration (60 s) for radio candidates.
pub const RADIO_MIN_DURATION_MS: u64 = 60_000;

/// Maximum allowed duration (540 s / 9 min) for radio candidates.
pub const RADIO_MAX_DURATION_MS: u64 = 540_000;

/// Threshold (20 s) below which skipping an autoplay suggestion penalizes its artist.
pub const RADIO_EARLY_SKIP_THRESHOLD_MS: u64 = 20_000;

/// Minimum listening percentage required to anchor a track in the current radio session.
pub const RADIO_ANCHOR_LISTEN_PERCENT: u64 = 60;

/// Maximum number of recent anchored tracks retained per session.
pub const RADIO_MAX_ANCHOR_TRACKS: usize = 3;

const BLOCKED_COMBINED_PATTERNS: &[&str] = &[
    "mix",
    "megamix",
    "enganchado",
    "mashup",
    "full album",
    "1 hora",
    "1 hour",
    "compilation",
    "medley",
    "podcast",
    "nonstop",
];

const TRAILING_NOISE_SEPARATORS: &[&str] = &[" - ", " | "];

/// Builds the YouTube Music radio playlist identifier `RDAMVM<videoId>`.
pub fn build_radio_playlist_id(video_id: &str) -> String {
    format!("{RADIO_PLAYLIST_PREFIX}{}", video_id.trim())
}

/// Builds an InnerTube `/next` JSON payload targeting the `WEB_REMIX` YouTube Music client.
pub fn build_music_next_payload(video_id: &str, visitor_data: Option<&str>) -> String {
    let trimmed_id = video_id.trim();
    let client = InnerTubeClient::WebRemix;

    let mut client_map = serde_json::Map::new();
    client_map.insert("clientName".to_string(), json!(client.client_name()));
    client_map.insert("clientVersion".to_string(), json!(client.client_version()));
    client_map.insert("hl".to_string(), json!("en"));
    client_map.insert("gl".to_string(), json!("US"));

    if let Some(vd) = visitor_data.map(str::trim).filter(|v| !v.is_empty()) {
        client_map.insert("visitorData".to_string(), json!(vd));
    }

    json!({
        "videoId": trimmed_id,
        "playlistId": build_radio_playlist_id(trimmed_id),
        "isAudioOnly": true,
        "enablePersistentPlaylistPanel": true,
        "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
        "context": {
            "client": Value::Object(client_map)
        }
    })
    .to_string()
}

/// Constructs an HTTP POST request targeting YouTube Music's InnerTube `/next` endpoint.
pub fn build_music_next_request(
    base_url: &str,
    body: String,
    visitor_data: Option<&str>,
    cookie: Option<&str>,
) -> HttpRequest {
    build_innertube_request_with_options(
        base_url,
        INNERTUBE_NEXT_PATH,
        InnerTubeClient::WebRemix,
        body,
        visitor_data,
        cookie,
    )
}

/// Recursively parses a YouTube Music InnerTube `/next` JSON response into candidate `Track`s.
pub fn parse_music_next_response(body: &str) -> Result<Vec<Track>, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse /next JSON: {err}"),
            recoverable: true,
        })?;

    let mut tracks = Vec::new();
    collect_radio_tracks(&root, &mut tracks);
    Ok(tracks)
}

/// Returns `true` when `duration_ms` falls within `[RADIO_MIN_DURATION_MS, RADIO_MAX_DURATION_MS]`.
pub fn is_valid_radio_duration(duration_ms: u64) -> bool {
    (RADIO_MIN_DURATION_MS..=RADIO_MAX_DURATION_MS).contains(&duration_ms)
}

/// Returns `true` when `title` matches a blocked combined-track pattern (case-insensitive).
pub fn is_blocked_combined_title(title: &str) -> bool {
    let lower = title.to_lowercase();
    BLOCKED_COMBINED_PATTERNS.iter().any(|pattern| {
        if *pattern == "mix" {
            contains_isolated_mix(&lower)
        } else {
            lower.contains(pattern)
        }
    })
}

/// Computes a normalized deduplication key (`<artist>::<title>`) across noisy YouTube suffixes.
pub fn canonical_track_key(track: &Track) -> String {
    let artist = normalized_artist_key(&track.artist);
    let title = normalized_title_key(&track.title);
    format!("{artist}::{title}")
}

/// Ephemeral in-memory radio session tracker maintaining anchors, suggestions, and skip penalties.
#[derive(Debug, Clone, Default)]
pub struct RadioSessionState {
    seed_track: Option<Track>,
    anchored_tracks: VecDeque<Track>,
    autoplay_suggested_ids: HashSet<String>,
    skipped_track_ids: HashSet<String>,
    penalized_artists: HashSet<String>,
    seen_canonical_keys: HashSet<String>,
}

impl RadioSessionState {
    /// Creates an empty [`RadioSessionState`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Anchors a new `seed` track and clears previous session anchors and skip penalties.
    pub fn reset_with_seed(&mut self, seed: Track) {
        self.anchored_tracks.clear();
        self.autoplay_suggested_ids.clear();
        self.skipped_track_ids.clear();
        self.penalized_artists.clear();
        self.seen_canonical_keys.clear();
        self.seen_canonical_keys.insert(canonical_track_key(&seed));
        self.seed_track = Some(seed);
    }

    /// Anchors `track` into the session when listened for at least `60%` of its duration.
    pub fn record_listen_progress(&mut self, track: &Track, listened_ms: u64) -> bool {
        if track.duration_ms == 0 {
            return false;
        }
        let meets_threshold = listened_ms.saturating_mul(100)
            >= track
                .duration_ms
                .saturating_mul(RADIO_ANCHOR_LISTEN_PERCENT);
        if !meets_threshold {
            return false;
        }

        let vid = track.id.external_id.trim();
        if vid.is_empty() {
            return false;
        }

        let key = canonical_track_key(track);
        self.seen_canonical_keys.insert(key.clone());

        self.anchored_tracks.retain(|existing| {
            existing.id.external_id.trim() != vid && canonical_track_key(existing) != key
        });
        self.anchored_tracks.push_back(track.clone());
        while self.anchored_tracks.len() > RADIO_MAX_ANCHOR_TRACKS {
            self.anchored_tracks.pop_front();
        }
        true
    }

    /// Records tracks returned as autoplay suggestions so early skips can be detected later.
    pub fn record_autoplay_suggestions(&mut self, tracks: &[Track]) {
        for track in tracks {
            let vid = track.id.external_id.trim();
            if !vid.is_empty() {
                self.autoplay_suggested_ids.insert(vid.to_string());
            }
            self.seen_canonical_keys.insert(canonical_track_key(track));
        }
    }

    /// Penalizes an autoplay-suggested `track` and its artist when skipped before `20 s`.
    pub fn record_skip(&mut self, track: &Track, position_ms: u64) -> bool {
        if position_ms >= RADIO_EARLY_SKIP_THRESHOLD_MS {
            return false;
        }
        let vid = track.id.external_id.trim();
        if vid.is_empty() || !self.autoplay_suggested_ids.contains(vid) {
            return false;
        }

        self.skipped_track_ids.insert(vid.to_string());
        let artist_key = normalized_artist_key(&track.artist);
        if !artist_key.is_empty() {
            self.penalized_artists.insert(artist_key);
        }
        true
    }

    /// Returns deduplicated anchor `videoId`s (recent `>= 60%` tracks followed by the session seed).
    pub fn anchor_video_ids(&self, fallback_seed: Option<&str>) -> Vec<String> {
        let mut ids = Vec::new();
        let mut seen = HashSet::new();

        for track in self.anchored_tracks.iter().rev() {
            push_unique_video_id(&track.id.external_id, &mut seen, &mut ids);
        }

        if let Some(seed) = self.seed_track.as_ref() {
            push_unique_video_id(&seed.id.external_id, &mut seen, &mut ids);
        } else if let Some(fallback) = fallback_seed {
            push_unique_video_id(fallback, &mut seen, &mut ids);
        }

        ids
    }

    /// Filters radio `candidates` against duration, combined-title, skip, and duplicate rules.
    pub fn filter_candidates(
        &self,
        candidates: Vec<Track>,
        existing_queue: &[Track],
        limit: usize,
    ) -> Vec<Track> {
        if limit == 0 {
            return Vec::new();
        }

        let mut seen_ids: HashSet<String> = self.skipped_track_ids.iter().cloned().collect();
        let mut seen_keys: HashSet<String> = self.seen_canonical_keys.iter().cloned().collect();

        if let Some(ref seed) = self.seed_track {
            let sid = seed.id.external_id.trim();
            if !sid.is_empty() {
                seen_ids.insert(sid.to_string());
            }
            seen_keys.insert(canonical_track_key(seed));
        }

        for track in existing_queue {
            let vid = track.id.external_id.trim();
            if !vid.is_empty() {
                seen_ids.insert(vid.to_string());
            }
            seen_keys.insert(canonical_track_key(track));
        }

        let mut accepted = Vec::new();
        for track in candidates {
            let vid = track.id.external_id.trim();
            if vid.is_empty() {
                continue;
            }
            if !is_valid_radio_duration(track.duration_ms) {
                continue;
            }
            if is_blocked_combined_title(&track.title) {
                continue;
            }
            if seen_ids.contains(vid) {
                continue;
            }
            let artist_key = normalized_artist_key(&track.artist);
            if !artist_key.is_empty() && self.penalized_artists.contains(&artist_key) {
                continue;
            }
            let ckey = canonical_track_key(&track);
            if seen_keys.contains(&ckey) {
                continue;
            }

            seen_ids.insert(vid.to_string());
            seen_keys.insert(ckey);
            accepted.push(track);

            if accepted.len() >= limit {
                break;
            }
        }

        accepted
    }

    /// Returns the currently anchored session seed track, if any.
    pub fn seed_track(&self) -> Option<&Track> {
        self.seed_track.as_ref()
    }

    /// Returns the bounded deque of tracks listened for `>= 60%` in this session.
    pub fn anchored_tracks(&self) -> &VecDeque<Track> {
        &self.anchored_tracks
    }

    /// Returns normalized artist keys penalized by early skips in this session.
    pub fn penalized_artists(&self) -> &HashSet<String> {
        &self.penalized_artists
    }

    /// Returns `true` if `video_id` was previously recorded as an autoplay suggestion.
    pub fn is_autoplay_suggestion(&self, video_id: &str) -> bool {
        let trimmed = video_id.trim();
        !trimmed.is_empty() && self.autoplay_suggested_ids.contains(trimmed)
    }
}

fn push_unique_video_id(raw_id: &str, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    let trimmed = raw_id.trim();
    if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
        out.push(trimmed.to_string());
    }
}

fn contains_isolated_mix(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut cursor = 0usize;
    while let Some(slice) = lower.get(cursor..) {
        let Some(rel_idx) = slice.find("mix") else {
            return false;
        };
        let abs_idx = cursor.saturating_add(rel_idx);
        let preceded_by_letter = abs_idx
            .checked_sub(1)
            .and_then(|prev| bytes.get(prev))
            .is_some_and(|b| b.is_ascii_alphabetic());
        if !preceded_by_letter {
            return true;
        }
        cursor = abs_idx.saturating_add(3);
    }
    false
}

fn normalized_artist_key(artist: &str) -> String {
    normalize_artist(artist).to_lowercase()
}

fn normalized_title_key(title: &str) -> String {
    let mut current = normalize_title(title);
    loop {
        let mut stripped = None;
        for sep in TRAILING_NOISE_SEPARATORS {
            if let Some((prefix, suffix)) = current.rsplit_once(sep) {
                if is_noise_tag(suffix) {
                    stripped = Some(collapse_whitespace(prefix));
                    break;
                }
            }
        }
        match stripped {
            Some(next) => current = next,
            None => break,
        }
    }
    collapse_whitespace(&current).to_lowercase()
}

fn collect_radio_tracks(value: &Value, tracks: &mut Vec<Track>) {
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map
                .get("playlistPanelVideoRenderer")
                .and_then(Value::as_object)
            {
                if let Some(track) = parse_playlist_panel_video_renderer(renderer) {
                    tracks.push(track);
                }
            }
            if let Some(wrapper) = map
                .get("playlistPanelVideoWrapperRenderer")
                .and_then(Value::as_object)
            {
                if let Some(primary) = wrapper.get("primaryRenderer") {
                    collect_radio_tracks(primary, tracks);
                }
            }
            for (key, child) in map {
                if key == "playlistPanelVideoRenderer" || key == "playlistPanelVideoWrapperRenderer"
                {
                    continue;
                }
                collect_radio_tracks(child, tracks);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_radio_tracks(item, tracks);
            }
        }
        _ => {}
    }
}

pub(crate) fn parse_playlist_panel_video_renderer(
    renderer: &serde_json::Map<String, Value>,
) -> Option<Track> {
    let external_id = renderer
        .get("videoId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_string();

    let title = renderer
        .get("title")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let long_byline = renderer.get("longBylineText").and_then(extract_text);
    let short_byline = renderer.get("shortBylineText").and_then(extract_text);

    let artist = long_byline
        .as_deref()
        .and_then(first_byline_segment)
        .or_else(|| short_byline.as_deref().and_then(first_byline_segment))
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let album = extract_album_from_renderer(renderer, long_byline.as_deref());

    let duration_ms = renderer
        .get("lengthText")
        .and_then(extract_text)
        .and_then(|s| parse_duration_text_ms(&s))
        .unwrap_or(0);

    let artwork_url = renderer
        .get("thumbnail")
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|list| list.last())
        .and_then(|item| item.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToString::to_string);

    let explicit = renderer
        .get("badges")
        .and_then(Value::as_array)
        .is_some_and(|badges| {
            badges.iter().any(|badge| {
                let is_metadata_explicit = badge
                    .get("metadataBadgeRenderer")
                    .and_then(|b| b.get("label"))
                    .and_then(Value::as_str)
                    .is_some_and(|label| label.eq_ignore_ascii_case("explicit"));
                let is_music_inline_explicit = badge
                    .get("musicInlineBadgeRenderer")
                    .and_then(|b| {
                        b.get("icon")
                            .and_then(|i| i.get("iconType"))
                            .and_then(Value::as_str)
                            .map(|icon| icon.eq_ignore_ascii_case("MUSIC_EXPLICIT_BADGE"))
                            .or_else(|| {
                                b.get("accessibilityData")
                                    .and_then(|a| a.get("accessibilityData"))
                                    .and_then(|d| d.get("label"))
                                    .and_then(Value::as_str)
                                    .map(|label| label.eq_ignore_ascii_case("explicit"))
                            })
                    })
                    .unwrap_or(false);
                is_metadata_explicit || is_music_inline_explicit
            })
        });

    Some(Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id,
        },
        title,
        artist,
        album,
        duration_ms,
        artwork_url,
        explicit,
    })
}

fn first_byline_segment(byline: &str) -> Option<String> {
    byline
        .split(" • ")
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn extract_album_from_renderer(
    renderer: &serde_json::Map<String, Value>,
    long_byline: Option<&str>,
) -> Option<String> {
    if let Some(album) = renderer
        .get("album")
        .and_then(extract_text)
        .filter(|a| !a.is_empty())
    {
        return Some(album);
    }

    if let Some(runs) = renderer
        .get("longBylineText")
        .and_then(|v| v.get("runs"))
        .and_then(Value::as_array)
    {
        for run in runs {
            let page_type = run
                .get("navigationEndpoint")
                .and_then(|n| n.get("browseEndpoint"))
                .and_then(|b| b.get("browseEndpointContextSupportedConfigs"))
                .and_then(|c| c.get("browseEndpointContextMusicConfig"))
                .and_then(|m| m.get("pageType"))
                .and_then(Value::as_str);
            if page_type == Some("MUSIC_PAGE_TYPE_ALBUM") {
                if let Some(text) = run
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    return Some(text.to_string());
                }
            }
        }
    }

    if let Some(byline) = long_byline {
        let mut segments = byline.split(" • ").map(str::trim);
        let _artist = segments.next();
        if let Some(second) = segments.next().filter(|s| !s.is_empty()) {
            let lower = second.to_ascii_lowercase();
            let looks_like_stats_or_year = lower.ends_with("views")
                || lower.ends_with("plays")
                || lower.ends_with("subscribers")
                || lower.ends_with("ago")
                || (second.len() == 4 && second.bytes().all(|b| b.is_ascii_digit()));
            if !looks_like_stats_or_year {
                return Some(second.to_string());
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_track(id: &str, title: &str, artist: &str, duration_ms: u64) -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: id.to_string(),
            },
            title: title.to_string(),
            artist: artist.to_string(),
            album: Some("Album".to_string()),
            duration_ms,
            artwork_url: Some("https://img.test/art.jpg".to_string()),
            explicit: false,
        }
    }

    #[test]
    fn builds_rdamvm_playlist_id_and_music_next_request() {
        assert_eq!(build_radio_playlist_id("  abc123  "), "RDAMVMabc123");

        let payload = build_music_next_payload("abc123", Some(" CgtVisitor "));
        let parsed: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(parsed["videoId"], "abc123");
        assert_eq!(parsed["playlistId"], "RDAMVMabc123");
        assert_eq!(parsed["isAudioOnly"], true);
        assert_eq!(parsed["enablePersistentPlaylistPanel"], true);
        assert_eq!(parsed["tunerSettingValue"], "AUTOMIX_SETTING_NORMAL");
        assert_eq!(parsed["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(parsed["context"]["client"]["visitorData"], "CgtVisitor");

        let req = build_music_next_request(
            YOUTUBE_MUSIC_BASE_URL,
            payload,
            Some("CgtVisitor"),
            Some("SID=abc"),
        );
        assert_eq!(req.url, "https://music.youtube.com/youtubei/v1/next");
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "X-YouTube-Client-Name" && v == "67"));
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "CgtVisitor"));
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "Cookie" && v == "SID=abc"));
    }

    #[test]
    fn parses_music_next_response_direct_and_wrapped_renderers() {
        let body = r#"{
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [{
                                "tabRenderer": {
                                    "content": {
                                        "musicQueueRenderer": {
                                            "content": {
                                                "playlistPanelRenderer": {
                                                    "contents": [
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "vid-1",
                                                                "title": {"runs": [{"text": "Instant Crush"}]},
                                                                "longBylineText": {
                                                                    "runs": [
                                                                        {"text": "Daft Punk"},
                                                                        {"text": " • "},
                                                                        {
                                                                            "text": "Random Access Memories",
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": {
                                                                                    "browseEndpointContextSupportedConfigs": {
                                                                                        "browseEndpointContextMusicConfig": {
                                                                                            "pageType": "MUSIC_PAGE_TYPE_ALBUM"
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        },
                                                                        {"text": " • "},
                                                                        {"text": "2013"}
                                                                    ]
                                                                },
                                                                "lengthText": {"runs": [{"text": "5:37"}]},
                                                                "thumbnail": {
                                                                    "thumbnails": [
                                                                        {"url": "https://img.test/small.jpg"},
                                                                        {"url": "https://img.test/large.jpg"}
                                                                    ]
                                                                },
                                                                "badges": [{
                                                                    "musicInlineBadgeRenderer": {
                                                                        "icon": {"iconType": "MUSIC_EXPLICIT_BADGE"}
                                                                    }
                                                                }]
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoWrapperRenderer": {
                                                                "primaryRenderer": {
                                                                    "playlistPanelVideoRenderer": {
                                                                        "videoId": "vid-2",
                                                                        "title": {"simpleText": "Starboy"},
                                                                        "shortBylineText": {"simpleText": "The Weeknd • 12M views"},
                                                                        "album": {"simpleText": "Starboy"},
                                                                        "lengthText": {"simpleText": "1:02:10"},
                                                                        "thumbnail": {"thumbnails": [{"url": "https://img.test/starboy.jpg"}]},
                                                                        "badges": [{
                                                                            "metadataBadgeRenderer": {"label": "Explicit"}
                                                                        }]
                                                                    }
                                                                },
                                                                "counterpart": [{
                                                                    "counterpartRenderer": {
                                                                        "playlistPanelVideoRenderer": {
                                                                            "videoId": "vid-2-alt",
                                                                            "title": {"simpleText": "Starboy Video"}
                                                                        }
                                                                    }
                                                                }]
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        }
                                    }
                                }
                            }]
                        }
                    }
                }
            }
        }"#;

        let tracks = parse_music_next_response(body).unwrap();
        assert_eq!(tracks.len(), 2);

        assert_eq!(tracks[0].id.external_id, "vid-1");
        assert_eq!(tracks[0].title, "Instant Crush");
        assert_eq!(tracks[0].artist, "Daft Punk");
        assert_eq!(tracks[0].album.as_deref(), Some("Random Access Memories"));
        assert_eq!(tracks[0].duration_ms, 337_000);
        assert_eq!(
            tracks[0].artwork_url.as_deref(),
            Some("https://img.test/large.jpg")
        );
        assert!(tracks[0].explicit);

        assert_eq!(tracks[1].id.external_id, "vid-2");
        assert_eq!(tracks[1].title, "Starboy");
        assert_eq!(tracks[1].artist, "The Weeknd");
        assert_eq!(tracks[1].album.as_deref(), Some("Starboy"));
        assert_eq!(tracks[1].duration_ms, 3_730_000);
        assert!(tracks[1].explicit);

        assert!(parse_music_next_response("not json").is_err());
    }

    #[test]
    fn validates_radio_duration_boundaries() {
        assert!(!is_valid_radio_duration(0));
        assert!(!is_valid_radio_duration(59_999));
        assert!(is_valid_radio_duration(60_000));
        assert!(is_valid_radio_duration(210_000));
        assert!(is_valid_radio_duration(540_000));
        assert!(!is_valid_radio_duration(540_001));
    }

    #[test]
    fn blocks_all_combined_title_patterns_case_insensitively() {
        let blocked = [
            "Summer Mix 2025",
            "LO-FI MIX",
            "MegaMix 90s",
            "Enganchado de Cuarteto",
            "ENGANCHADOS CUMBIA",
            "Pop Mashup 2024",
            "Discovery Full Album",
            "1 Hora de Rock Nacional",
            "1 HOUR Study Beats",
            "Best 80s Compilation",
            "Queen Medley Live",
            "Tech Talk Podcast #42",
            "Nonstop Party Hits",
        ];
        for title in blocked {
            assert!(
                is_blocked_combined_title(title),
                "expected blocked for {title:?}"
            );
        }

        let allowed = [
            "Blinding Lights",
            "Blinding Lights (Chromatics Remix)",
            "Instant Crush",
            "Get Lucky (Radio Edit)",
        ];
        for title in allowed {
            assert!(
                !is_blocked_combined_title(title),
                "expected allowed for {title:?}"
            );
        }
    }

    #[test]
    fn canonical_track_key_deduplicates_noisy_suffixes_and_topic_artists() {
        let base = make_track("1", "Blinding Lights", "The Weeknd", 200_000);
        let variants = [
            make_track(
                "2",
                "Blinding Lights (Official Video)",
                "The Weeknd - Topic",
                200_000,
            ),
            make_track("3", "Blinding Lights [Lyrics]", "the weeknd", 200_000),
            make_track(
                "4",
                "Blinding Lights - Official Video",
                "The Weeknd",
                200_000,
            ),
            make_track(
                "5",
                "Blinding Lights - Lyrics",
                "The Weeknd - TOPIC",
                200_000,
            ),
            make_track("6", "Blinding Lights - Audio", "The Weeknd", 200_000),
            make_track(
                "7",
                "Blinding Lights | Official Audio",
                "The Weeknd",
                200_000,
            ),
            make_track(
                "8",
                "Blinding Lights - Official Music Video [4K]",
                "The Weeknd",
                200_000,
            ),
        ];

        let expected = canonical_track_key(&base);
        for variant in variants {
            assert_eq!(canonical_track_key(&variant), expected);
        }

        let different = make_track("9", "Blinding Lights - Live", "The Weeknd", 200_000);
        assert_ne!(canonical_track_key(&different), expected);
    }

    #[test]
    fn radio_session_anchor_progress_skip_penalty_and_filtering() {
        let mut session = RadioSessionState::new();
        let seed = make_track("seed", "Seed Song", "Seed Artist", 200_000);
        session.reset_with_seed(seed.clone());

        // < 60% listen progress is ignored
        let t1 = make_track("a1", "Anchor 1", "Artist A", 200_000);
        assert!(!session.record_listen_progress(&t1, 119_999));
        assert!(session.anchored_tracks().is_empty());

        // >= 60% listen progress anchors up to 3 most recent tracks
        assert!(session.record_listen_progress(&t1, 120_000));
        let t2 = make_track("a2", "Anchor 2", "Artist B", 200_000);
        let t3 = make_track("a3", "Anchor 3", "Artist C", 200_000);
        let t4 = make_track("a4", "Anchor 4", "Artist D", 200_000);
        assert!(session.record_listen_progress(&t2, 150_000));
        assert!(session.record_listen_progress(&t3, 180_000));
        assert!(session.record_listen_progress(&t4, 190_000));

        assert_eq!(session.anchored_tracks().len(), RADIO_MAX_ANCHOR_TRACKS);
        assert_eq!(
            session.anchor_video_ids(None),
            vec!["a4", "a3", "a2", "seed"]
        );

        // Suggesting tracks and skipping early (< 20s) penalizes artist
        let sug_bad = make_track("sug-bad", "Bad Suggestion", "Bad Artist - Topic", 180_000);
        let sug_ok = make_track("sug-ok", "Ok Suggestion", "Good Artist", 180_000);
        session.record_autoplay_suggestions(&[sug_bad.clone(), sug_ok.clone()]);
        assert!(session.is_autoplay_suggestion("sug-bad"));

        // >= 20s does NOT penalize
        assert!(!session.record_skip(&sug_ok, 20_000));
        assert!(!session.penalized_artists().contains("good artist"));

        // < 20s DOES penalize
        assert!(session.record_skip(&sug_bad, 19_999));
        assert!(session.penalized_artists().contains("bad artist"));

        // Manual non-autoplay track early skip does NOT penalize
        let manual = make_track("manual", "Manual", "Manual Artist", 180_000);
        assert!(!session.record_skip(&manual, 5_000));

        let queued = make_track("queued", "Already Queued", "Queue Artist", 180_000);
        let candidates = vec![
            make_track("short", "Too Short", "Artist X", 59_000),
            make_track("long", "Too Long", "Artist Y", 541_000),
            make_track("mix", "Party Mix 2025", "Artist Z", 180_000),
            make_track("bad-artist-2", "Another Song", "Bad Artist", 180_000),
            make_track("seed", "Seed Song", "Seed Artist", 200_000),
            make_track(
                "dup-queue",
                "Already Queued (Official Video)",
                "Queue Artist - Topic",
                180_000,
            ),
            make_track("valid-1", "Fresh Song", "Fresh Artist", 210_000),
            make_track(
                "valid-1-dup",
                "Fresh Song - Lyrics",
                "Fresh Artist - Topic",
                210_000,
            ),
            make_track("valid-2", "Second Fresh", "Another Artist", 220_000),
        ];

        let filtered = session.filter_candidates(candidates, &[queued], 5);
        let ids: Vec<&str> = filtered.iter().map(|t| t.id.external_id.as_str()).collect();
        assert_eq!(ids, vec!["valid-1", "valid-2"]);

        // Reset clears previous anchors and penalized artists
        let new_seed = make_track("new-seed", "New Seed", "New Artist", 200_000);
        session.reset_with_seed(new_seed);
        assert!(session.anchored_tracks().is_empty());
        assert!(session.penalized_artists().is_empty());
        assert_eq!(session.anchor_video_ids(None), vec!["new-seed"]);
    }
}
