use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::domain::{AlbumDetail, PlaybackError, ProviderId, Track, TrackId};
use crate::providers::http::HttpClient;
use crate::providers::playlist_import::INNERTUBE_BROWSE_PATH;

use super::artist::{
    browse_http_error, extract_music_item_video_id, extract_text_or_str, extract_thumbnail_url,
    extract_uc_browse_id, extract_year_from_subtitle, has_explicit_badge, is_stats_segment,
    upgrade_if_square,
};
use super::auth::{YouTubeAuthSession, YOUTUBE_MUSIC_ORIGIN};
use super::innertube::{
    build_innertube_request, extract_text, parse_duration_text_ms, InnerTubeClient,
};
use super::radio::YOUTUBE_MUSIC_BASE_URL;
use super::resilience::{rate_limited_error, Clock, SystemClock};

/// Default in-memory cache TTL (10 minutes) for resolved [`AlbumDetail`] entries.
pub const DEFAULT_ALBUM_CACHE_TTL_MS: u64 = 10 * 60 * 1_000;

/// Maximum number of [`AlbumDetail`] entries kept in the in-memory LRU/FIFO cache.
pub const MAX_ALBUM_CACHE_ENTRIES: usize = 32;

/// Short connect/read timeout (4 seconds) for album InnerTube `/browse` requests.
pub const DEFAULT_ALBUM_TIMEOUT_MS: u64 = 4_000;

/// Normalizes album/playlist browse IDs for YouTube Music `/youtubei/v1/browse`.
///
/// Bare playlist IDs (`RDCLAK...` or `PL...`) are prefixed with `VL`.
pub(crate) fn normalize_album_or_playlist_browse_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("RDCLAK") || trimmed.starts_with("PL") {
        format!("VL{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// Builds an InnerTube `WEB_REMIX` `/youtubei/v1/browse` JSON payload for an album (`MPREb_...` / `OLAK...`)
/// or curated playlist (`VL...` / `RDCLAK...` / `PL...`).
pub fn build_album_browse_payload(browse_id: &str) -> String {
    let client = InnerTubeClient::WebRemix;
    let normalized_id = normalize_album_or_playlist_browse_id(browse_id);
    json!({
        "browseId": normalized_id,
        "context": {
            "client": {
                "clientName": client.client_name(),
                "clientVersion": client.client_version(),
                "hl": "en",
                "gl": "US"
            }
        }
    })
    .to_string()
}

/// Parses a YouTube Music InnerTube `/youtubei/v1/browse` album JSON response into [`AlbumDetail`].
pub fn parse_album_browse_response(
    body: &str,
    browse_id: &str,
) -> Result<AlbumDetail, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse album /browse JSON: {err}"),
            recoverable: true,
        })?;

    let mut header = AlbumHeaderInfo::default();
    if let Some(header_val) = root.get("header") {
        extract_album_header_from_value(header_val, &mut header);
    }
    if header.title.is_none() || header.artwork_url.is_none() || header.artist.is_none() {
        extract_album_header_from_value(&root, &mut header);
    }
    if header.artwork_url.is_none() {
        header.artwork_url = root
            .pointer("/microformat/microformatDataRenderer/thumbnail")
            .and_then(extract_thumbnail_url)
            .map(upgrade_if_square);
    }

    let title = header
        .title
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Unknown Album".to_string());
    let artist = header
        .artist
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "Unknown Artist".to_string());
    let artwork_url = header.artwork_url;

    let mut tracks = Vec::new();
    let mut seen_track_ids = HashSet::new();
    collect_album_tracks(
        &root,
        &title,
        &artist,
        artwork_url.as_deref(),
        &mut tracks,
        &mut seen_track_ids,
    );

    Ok(AlbumDetail {
        browse_id: browse_id.trim().to_string(),
        title,
        artist,
        artist_browse_id: header.artist_browse_id,
        year: header.year,
        artwork_url,
        tracks,
    })
}

#[derive(Clone)]
struct CachedAlbumDetail {
    detail: AlbumDetail,
    expires_at_epoch_ms: u64,
    inserted_at_epoch_ms: u64,
}

/// Resolves YouTube Music album details via `WEB_REMIX` `/youtubei/v1/browse`
/// with a bounded in-memory TTL cache (10 min, max 32 entries).
pub struct AlbumDetailResolver {
    http: Arc<dyn HttpClient>,
    music_base_url: String,
    clock: Arc<dyn Clock>,
    cache: Mutex<HashMap<String, CachedAlbumDetail>>,
}

impl AlbumDetailResolver {
    /// Creates an [`AlbumDetailResolver`] targeting [`YOUTUBE_MUSIC_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self::with_base_url(http, YOUTUBE_MUSIC_BASE_URL)
    }

    /// Creates an [`AlbumDetailResolver`] targeting a custom `music_base_url`.
    pub fn with_base_url(http: Arc<dyn HttpClient>, music_base_url: impl Into<String>) -> Self {
        Self {
            http,
            music_base_url: music_base_url.into().trim_end_matches('/').to_string(),
            clock: Arc::new(SystemClock {}),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Overrides the clock used for TTL cache expiry (intended for tests).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Clears cached album/playlist entries (e.g. when YouTube auth session changes).
    pub fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            guard.clear();
        }
    }

    /// Fetches [`AlbumDetail`] for `browse_id`, serving valid cached entries before querying `/browse`.
    pub fn fetch_album_detail(&self, browse_id: &str) -> Result<AlbumDetail, PlaybackError> {
        self.fetch_album_detail_with_auth(browse_id, None)
    }

    /// Fetches [`AlbumDetail`] for `browse_id` with optional authenticated YouTube Music cookies
    /// (allowing access to user playlists when signed in).
    pub fn fetch_album_detail_with_auth(
        &self,
        browse_id: &str,
        auth: Option<&YouTubeAuthSession>,
    ) -> Result<AlbumDetail, PlaybackError> {
        let normalized = normalize_album_or_playlist_browse_id(browse_id);
        let trimmed = normalized.as_str();
        if trimmed.is_empty() {
            return Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "album browse_id must not be empty".to_string(),
                recoverable: true,
            });
        }

        let now_ms = self.clock.now_epoch_ms();
        {
            let mut guard = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = guard.get(trimmed) {
                if now_ms < entry.expires_at_epoch_ms {
                    return Ok(entry.detail.clone());
                }
            }
            guard.remove(trimmed);
        }

        let payload = build_album_browse_payload(trimmed);
        let mut request = build_innertube_request(
            &self.music_base_url,
            INNERTUBE_BROWSE_PATH,
            InnerTubeClient::WebRemix,
            payload,
        )
        .with_timeouts(DEFAULT_ALBUM_TIMEOUT_MS, DEFAULT_ALBUM_TIMEOUT_MS);

        if let Some(session) = auth {
            session.apply_headers(&mut request, YOUTUBE_MUSIC_ORIGIN, now_ms / 1_000);
        }

        let response = self.http.send(&request)?;
        let detail = match response.status {
            429 => return Err(rate_limited_error(ProviderId::YouTube, &response)),
            200 => parse_album_browse_response(&response.body, trimmed)?,
            status => return Err(browse_http_error(status, &response)),
        };

        let store_now_ms = self.clock.now_epoch_ms();
        {
            let mut guard = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.retain(|_, entry| store_now_ms < entry.expires_at_epoch_ms);
            while guard.len() >= MAX_ALBUM_CACHE_ENTRIES && !guard.contains_key(trimmed) {
                let oldest_key = guard
                    .iter()
                    .min_by(|(k_a, a), (k_b, b)| {
                        a.inserted_at_epoch_ms
                            .cmp(&b.inserted_at_epoch_ms)
                            .then_with(|| k_a.cmp(k_b))
                    })
                    .map(|(k, _)| k.clone());
                if let Some(key) = oldest_key {
                    guard.remove(&key);
                } else {
                    break;
                }
            }
            guard.insert(
                trimmed.to_string(),
                CachedAlbumDetail {
                    detail: detail.clone(),
                    expires_at_epoch_ms: store_now_ms.saturating_add(DEFAULT_ALBUM_CACHE_TTL_MS),
                    inserted_at_epoch_ms: store_now_ms,
                },
            );
        }

        Ok(detail)
    }
}

#[derive(Default)]
struct AlbumHeaderInfo {
    title: Option<String>,
    artist: Option<String>,
    artist_browse_id: Option<String>,
    year: Option<String>,
    artwork_url: Option<String>,
}

fn extract_album_header_from_value(value: &Value, header: &mut AlbumHeaderInfo) {
    match value {
        Value::Object(map) => {
            if let Some(r) = map
                .get("musicResponsiveHeaderRenderer")
                .and_then(Value::as_object)
            {
                apply_album_header(r, header);
                return;
            }
            if let Some(r) = map
                .get("musicDetailHeaderRenderer")
                .and_then(Value::as_object)
            {
                apply_album_header(r, header);
                return;
            }
            if let Some(editable_header) = map
                .get("musicEditablePlaylistDetailHeaderRenderer")
                .and_then(|e| e.get("header"))
            {
                extract_album_header_from_value(editable_header, header);
                if header.title.is_some() && header.artist.is_some() && header.artwork_url.is_some()
                {
                    return;
                }
            }
            for (key, child) in map {
                if key == "musicShelfRenderer" || key == "musicPlaylistShelfRenderer" {
                    continue;
                }
                extract_album_header_from_value(child, header);
                if header.title.is_some() && header.artist.is_some() && header.artwork_url.is_some()
                {
                    return;
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                extract_album_header_from_value(item, header);
                if header.title.is_some() && header.artist.is_some() && header.artwork_url.is_some()
                {
                    return;
                }
            }
        }
        _ => {}
    }
}

fn apply_album_header(renderer: &serde_json::Map<String, Value>, header: &mut AlbumHeaderInfo) {
    if header.title.is_none() {
        header.title = renderer
            .get("title")
            .and_then(extract_text_or_str)
            .filter(|s| !s.is_empty());
    }

    if header.artwork_url.is_none() {
        header.artwork_url = renderer
            .get("thumbnail")
            .and_then(extract_thumbnail_url)
            .map(upgrade_if_square);
    }

    if let Some(strapline) = renderer.get("straplineTextOne") {
        extract_artist_and_browse_id_from_text(
            strapline,
            &mut header.artist,
            &mut header.artist_browse_id,
        );
    }

    if let Some(subtitle) = renderer.get("subtitle") {
        if header.year.is_none() {
            if let Some(sub_text) = extract_text(subtitle) {
                header.year = extract_year_from_subtitle(&sub_text);
            }
        }
        if header.artist.is_none() || header.artist_browse_id.is_none() {
            extract_artist_and_browse_id_from_text(
                subtitle,
                &mut header.artist,
                &mut header.artist_browse_id,
            );
        }
    }
}

fn extract_artist_and_browse_id_from_text(
    text_val: &Value,
    artist: &mut Option<String>,
    artist_browse_id: &mut Option<String>,
) {
    if let Some(runs) = text_val.get("runs").and_then(Value::as_array) {
        for run in runs {
            let Some(text) = run
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
            else {
                continue;
            };
            if is_album_subtitle_noise(text) {
                continue;
            }
            if let Some(bid) = run.get("navigationEndpoint").and_then(extract_uc_browse_id) {
                if artist_browse_id.is_none() {
                    *artist_browse_id = Some(bid);
                }
                if artist.is_none() {
                    *artist = Some(text.to_string());
                }
            }
        }
    }

    if artist.is_none() {
        if let Some(raw) = extract_text(text_val) {
            for segment in raw.split(" • ").map(str::trim).filter(|s| !s.is_empty()) {
                if is_album_subtitle_noise(segment) || is_stats_segment(segment) {
                    continue;
                }
                *artist = Some(segment.to_string());
                break;
            }
        }
    }
}

fn is_album_subtitle_noise(segment: &str) -> bool {
    let trimmed = segment.trim();
    if trimmed == "•" || trimmed == "," || trimmed == "&" {
        return true;
    }
    if trimmed.len() == 4
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && trimmed
            .parse::<u32>()
            .is_ok_and(|y| (1900..=2100).contains(&y))
    {
        return true;
    }
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "album" | "álbum" | "single" | "sencillo" | "ep"
    )
}

fn collect_album_tracks(
    value: &Value,
    album_title: &str,
    album_artist: &str,
    album_artwork_url: Option<&str>,
    tracks: &mut Vec<Track>,
    seen_track_ids: &mut HashSet<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(shelf) = map
                .get("musicShelfRenderer")
                .or_else(|| map.get("musicPlaylistShelfRenderer"))
                .and_then(Value::as_object)
            {
                if let Some(contents) = shelf.get("contents").and_then(Value::as_array) {
                    for item in contents {
                        if let Some(renderer) = item
                            .get("musicResponsiveListItemRenderer")
                            .and_then(Value::as_object)
                        {
                            if let Some(track) = parse_album_track_item(
                                renderer,
                                album_title,
                                album_artist,
                                album_artwork_url,
                            ) {
                                let vid = track.id.external_id.trim().to_string();
                                if !vid.is_empty() && seen_track_ids.insert(vid) {
                                    tracks.push(track);
                                }
                            }
                        }
                    }
                }
                return;
            }
            for child in map.values() {
                collect_album_tracks(
                    child,
                    album_title,
                    album_artist,
                    album_artwork_url,
                    tracks,
                    seen_track_ids,
                );
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_album_tracks(
                    item,
                    album_title,
                    album_artist,
                    album_artwork_url,
                    tracks,
                    seen_track_ids,
                );
            }
        }
        _ => {}
    }
}

fn parse_album_track_item(
    renderer: &serde_json::Map<String, Value>,
    album_title: &str,
    album_artist: &str,
    album_artwork_url: Option<&str>,
) -> Option<Track> {
    let external_id = extract_music_item_video_id(renderer)?;
    let flex_cols = renderer.get("flexColumns").and_then(Value::as_array)?;

    let title = flex_cols
        .first()
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let mut artist: Option<String> = None;
    let mut duration_ms = 0u64;

    for col in flex_cols.iter().skip(1) {
        if let Some(col_text) = col
            .get("musicResponsiveListItemFlexColumnRenderer")
            .and_then(|r| r.get("text"))
            .and_then(extract_text)
        {
            for segment in col_text
                .split(" • ")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some(ms) = parse_duration_text_ms(segment) {
                    if duration_ms == 0 {
                        duration_ms = ms;
                    }
                } else if !is_stats_segment(segment) && artist.is_none() {
                    artist = Some(segment.to_string());
                }
            }
        }
    }

    if duration_ms == 0 {
        if let Some(fixed_cols) = renderer.get("fixedColumns").and_then(Value::as_array) {
            for col in fixed_cols {
                if let Some(ms) = col
                    .get("musicResponsiveListItemFixedColumnRenderer")
                    .and_then(|r| r.get("text"))
                    .and_then(extract_text)
                    .and_then(|s| parse_duration_text_ms(&s))
                {
                    duration_ms = ms;
                    break;
                }
            }
        }
    }

    let artwork_url = renderer
        .get("thumbnail")
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square)
        .or_else(|| album_artwork_url.map(ToString::to_string));

    Some(Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id,
        },
        title,
        artist: artist
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| album_artist.to_string()),
        album: Some(album_title.to_string()),
        duration_ms,
        artwork_url,
        explicit: has_explicit_badge(renderer),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::providers::http::{HttpRequest, HttpResponse};

    use super::*;

    struct MockHttpClient {
        responses: Mutex<VecDeque<Result<HttpResponse, PlaybackError>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl MockHttpClient {
        fn with_responses(responses: Vec<Result<HttpResponse, PlaybackError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn recorded_requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpClient for MockHttpClient {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            Err(PlaybackError::NetworkUnavailable {
                detail: "unexpected GET".to_string(),
                recoverable: true,
            })
        }

        fn post(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra POST request")
        }
    }

    struct ManualClock {
        now_ms: AtomicU64,
    }

    impl ManualClock {
        fn new(initial_ms: u64) -> Self {
            Self {
                now_ms: AtomicU64::new(initial_ms),
            }
        }

        fn advance(&self, delta_ms: u64) {
            self.now_ms.fetch_add(delta_ms, Ordering::SeqCst);
        }
    }

    impl Clock for ManualClock {
        fn now_epoch_ms(&self) -> u64 {
            self.now_ms.load(Ordering::SeqCst)
        }
    }

    fn ok_json(body: &str) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.to_string(),
        })
    }

    fn status_response(status: u16) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status,
            headers: Vec::new(),
            body: String::new(),
        })
    }

    #[test]
    fn build_album_browse_payload_uses_web_remix() {
        let payload: Value =
            serde_json::from_str(&build_album_browse_payload("  MPREb_test ")).unwrap();
        assert_eq!(payload["browseId"], "MPREb_test");
        assert_eq!(payload["context"]["client"]["clientName"], "WEB_REMIX");
    }

    #[test]
    fn parse_album_browse_response_handles_responsive_and_detail_headers_and_inheritance() {
        let responsive_json = r#"{
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicResponsiveHeaderRenderer": {
                                            "title": {"runs": [{"text": "Random Access Memories"}]},
                                            "straplineTextOne": {
                                                "runs": [
                                                    {"text": "Daft Punk", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_daft_punk"}}}
                                                ]
                                            },
                                            "subtitle": {"runs": [{"text": "Album"}, {"text": " • "}, {"text": "2013"}]},
                                            "thumbnail": {
                                                "musicThumbnailRenderer": {
                                                    "thumbnail": {
                                                        "thumbnails": [
                                                            {"url": "https://lh3.googleusercontent.com/ram=w120-h120-l90-rj", "width": 120, "height": 120},
                                                            {"url": "https://lh3.googleusercontent.com/ram=w544-h544-l90-rj", "width": 544, "height": 544}
                                                        ]
                                                    }
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }
                    }],
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicShelfRenderer": {
                                    "contents": [
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": {"videoId": "trk-1"},
                                                "flexColumns": [
                                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Give Life Back to Music"}}}
                                                ],
                                                "fixedColumns": [
                                                    {"musicResponsiveListItemFixedColumnRenderer": {"text": {"simpleText": "4:35"}}}
                                                ]
                                            }
                                        },
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": {"videoId": "trk-2"},
                                                "badges": [{"metadataBadgeRenderer": {"label": "Explicit"}}],
                                                "flexColumns": [
                                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Get Lucky"}}},
                                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk feat. Pharrell • 4:08"}}}
                                                ],
                                                "thumbnail": {
                                                    "musicThumbnailRenderer": {
                                                        "thumbnail": {
                                                            "thumbnails": [
                                                                {"url": "https://lh3.googleusercontent.com/gl=w120-h120-l90-rj"}
                                                            ]
                                                        }
                                                    }
                                                }
                                            }
                                        },
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": {"videoId": "trk-1"},
                                                "flexColumns": [
                                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Duplicate Track"}}}
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }]
                        }
                    }
                }
            }
        }"#;

        let detail = parse_album_browse_response(responsive_json, "MPREb_ram").unwrap();
        assert_eq!(detail.browse_id, "MPREb_ram");
        assert_eq!(detail.title, "Random Access Memories");
        assert_eq!(detail.artist, "Daft Punk");
        assert_eq!(detail.artist_browse_id.as_deref(), Some("UC_daft_punk"));
        assert_eq!(detail.year.as_deref(), Some("2013"));
        assert_eq!(
            detail.artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/ram=w600-h600-l90-rj")
        );
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[0].title, "Give Life Back to Music");
        assert_eq!(detail.tracks[0].artist, "Daft Punk");
        assert_eq!(
            detail.tracks[0].album.as_deref(),
            Some("Random Access Memories")
        );
        assert_eq!(detail.tracks[0].duration_ms, 275_000);
        assert_eq!(detail.tracks[0].artwork_url, detail.artwork_url);

        assert_eq!(detail.tracks[1].artist, "Daft Punk feat. Pharrell");
        assert_eq!(detail.tracks[1].duration_ms, 248_000);
        assert!(detail.tracks[1].explicit);
        assert_eq!(
            detail.tracks[1].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/gl=w600-h600-l90-rj")
        );

        let detail_header_json = r#"{
            "header": {
                "musicDetailHeaderRenderer": {
                    "title": {"simpleText": "Homework"},
                    "subtitle": {
                        "runs": [
                            {"text": "Album"},
                            {"text": " • "},
                            {"text": "Daft Punk", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_hw"}}},
                            {"text": " • "},
                            {"text": "1997"}
                        ]
                    },
                    "thumbnail": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {
                                "thumbnails": [{"url": "https://lh3.googleusercontent.com/hw=w120-h120-l90-rj"}]
                            }
                        }
                    }
                }
            },
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": {"videoId": "hw-1"},
                                                    "flexColumns": [
                                                        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Around the World"}}},
                                                        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "7:09"}}}
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        }"#;
        let hw = parse_album_browse_response(detail_header_json, "MPREb_hw").unwrap();
        assert_eq!(hw.title, "Homework");
        assert_eq!(hw.artist, "Daft Punk");
        assert_eq!(hw.artist_browse_id.as_deref(), Some("UC_hw"));
        assert_eq!(hw.year.as_deref(), Some("1997"));
        assert_eq!(hw.tracks.len(), 1);
        assert_eq!(hw.tracks[0].duration_ms, 429_000);
        assert_eq!(hw.tracks[0].artwork_url, hw.artwork_url);

        let err = parse_album_browse_response("{invalid", "MPREb_bad").unwrap_err();
        assert!(matches!(err, PlaybackError::SourceResolutionFailed { .. }));
    }

    #[test]
    fn album_detail_resolver_caches_with_ttl_handles_errors_and_caps_entries() {
        let album_body = |name: &str| -> String {
            format!(
                r#"{{
                    "header": {{
                        "musicDetailHeaderRenderer": {{
                            "title": {{"simpleText": "{name}"}},
                            "subtitle": {{"simpleText": "Album • Artist • 2020"}}
                        }}
                    }},
                    "contents": {{
                        "musicShelfRenderer": {{
                            "contents": [{{
                                "musicResponsiveListItemRenderer": {{
                                    "playlistItemData": {{"videoId": "v-{name}"}},
                                    "flexColumns": [
                                        {{"musicResponsiveListItemFlexColumnRenderer": {{"text": {{"simpleText": "Track {name}"}}}}}}
                                    ]
                                }}
                            }}]
                        }}
                    }}
                }}"#
            )
        };

        let mut responses = vec![
            ok_json(&album_body("A1")),
            ok_json(&album_body("A1-refetched")),
            status_response(429),
            status_response(404),
            status_response(500),
        ];
        for idx in 0..=MAX_ALBUM_CACHE_ENTRIES {
            responses.push(ok_json(&album_body(&format!("Cap-{idx}"))));
        }

        let http = Arc::new(MockHttpClient::with_responses(responses));
        let clock = Arc::new(ManualClock::new(1_000_000));
        let resolver = AlbumDetailResolver::new(http.clone()).with_clock(clock.clone());

        // Blank browse_id fails cleanly
        let blank_err = resolver.fetch_album_detail("   ").unwrap_err();
        assert!(matches!(
            blank_err,
            PlaybackError::SourceResolutionFailed { .. }
        ));

        // First fetch hits /youtubei/v1/browse
        let first = resolver.fetch_album_detail("MPREb_1").unwrap();
        assert_eq!(first.title, "A1");
        assert_eq!(http.recorded_requests().len(), 1);
        assert_eq!(
            http.recorded_requests()[0].url,
            "https://music.youtube.com/youtubei/v1/browse"
        );
        assert_eq!(
            http.recorded_requests()[0].connect_timeout_ms,
            DEFAULT_ALBUM_TIMEOUT_MS
        );

        // Within 10 min TTL: cache hit -> 0 new HTTP requests
        clock.advance(DEFAULT_ALBUM_CACHE_TTL_MS - 1_000);
        let cached = resolver.fetch_album_detail("MPREb_1").unwrap();
        assert_eq!(cached.title, "A1");
        assert_eq!(http.recorded_requests().len(), 1);

        // Past 10 min TTL: expired -> re-fetches
        clock.advance(2_000);
        let refetched = resolver.fetch_album_detail("MPREb_1").unwrap();
        assert_eq!(refetched.title, "A1-refetched");
        assert_eq!(http.recorded_requests().len(), 2);

        // Error statuses
        assert!(matches!(
            resolver.fetch_album_detail("MPREb_429").unwrap_err(),
            PlaybackError::RateLimited { .. }
        ));
        assert!(matches!(
            resolver.fetch_album_detail("MPREb_404").unwrap_err(),
            PlaybackError::SourceResolutionFailed { .. }
        ));
        assert!(matches!(
            resolver.fetch_album_detail("MPREb_500").unwrap_err(),
            PlaybackError::NetworkUnavailable { .. }
        ));

        // Cap enforcement at MAX_ALBUM_CACHE_ENTRIES (32)
        for idx in 0..=MAX_ALBUM_CACHE_ENTRIES {
            clock.advance(10);
            let item = resolver
                .fetch_album_detail(&format!("MPREb_cap_{idx}"))
                .unwrap();
            assert_eq!(item.title, format!("Cap-{idx}"));
        }
        let cache_len = resolver.cache.lock().unwrap().len();
        assert_eq!(cache_len, MAX_ALBUM_CACHE_ENTRIES);
    }

    #[test]
    fn normalizes_playlist_browse_ids_and_parses_editable_playlist_header() {
        let p1: Value = serde_json::from_str(&build_album_browse_payload("RDCLAK5uy_abc")).unwrap();
        assert_eq!(p1["browseId"], "VLRDCLAK5uy_abc");

        let p2: Value = serde_json::from_str(&build_album_browse_payload("PL12345")).unwrap();
        assert_eq!(p2["browseId"], "VLPL12345");

        let p3: Value =
            serde_json::from_str(&build_album_browse_payload("VLRDCLAK5uy_abc")).unwrap();
        assert_eq!(p3["browseId"], "VLRDCLAK5uy_abc");

        let playlist_json = r#"{
            "header": {
                "musicEditablePlaylistDetailHeaderRenderer": {
                    "header": {
                        "musicResponsiveHeaderRenderer": {
                            "title": {"runs": [{"text": "Viva Latino"}]},
                            "subtitle": {"runs": [{"text": "YouTube Music"}]},
                            "thumbnail": {
                                "musicThumbnailRenderer": {
                                    "thumbnail": {
                                        "thumbnails": [{"url": "https://lh3.googleusercontent.com/pl=w120-h120-l90-rj"}]
                                    }
                                }
                            }
                        }
                    }
                }
            },
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicPlaylistShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": {"videoId": "pl-trk-1"},
                                            "flexColumns": [
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Latina Hit"}}},
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Artist X • 3:20"}}}
                                            ]
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }
        }"#;
        let detail = parse_album_browse_response(playlist_json, "VLRDCLAK5uy_abc").unwrap();
        assert_eq!(detail.title, "Viva Latino");
        assert_eq!(detail.artist, "YouTube Music");
        assert_eq!(
            detail.artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/pl=w600-h600-l90-rj")
        );
        assert_eq!(detail.tracks.len(), 1);
        assert_eq!(detail.tracks[0].id.external_id, "pl-trk-1");
        assert_eq!(detail.tracks[0].duration_ms, 200_000);
    }
}
