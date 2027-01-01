use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::domain::{
    AlbumSearchItem, GenreBrowseResult, GenrePlaylistItem, MusicGenreCategory, MusicSearchFilter,
    PlaybackError, ProviderId, Track,
};
use crate::providers::http::HttpClient;
use crate::providers::playlist_import::INNERTUBE_BROWSE_PATH;

use super::artist::{
    browse_http_error, extract_music_item_video_id, extract_thumbnail_url, upgrade_if_square,
};
use super::innertube::{build_innertube_request, extract_text, InnerTubeClient};
use super::music_search::{
    build_track_from_responsive, flex_column_text, parse_album_subtitle_metadata,
    MusicSearchResolver,
};
use super::radio::YOUTUBE_MUSIC_BASE_URL;
use super::resilience::{rate_limited_error, Clock, SystemClock};
use super::AudioSourceProvider;

/// InnerTube `WEB_REMIX` browseId for the Moods & Genres hub.
pub const MOODS_AND_GENRES_BROWSE_ID: &str = "FEmusic_moods_and_genres";

/// InnerTube `WEB_REMIX` browseId for a specific Moods & Genres category.
pub const MOODS_AND_GENRES_CATEGORY_BROWSE_ID: &str = "FEmusic_moods_and_genres_category";

/// Default in-memory TTL (30 minutes) for Moods & Genres categories and category browse results.
pub const DEFAULT_GENRES_CACHE_TTL_MS: u64 = 30 * 60 * 1_000;

/// Short connect/read timeout (4 seconds) for YouTube Music genres `/browse` requests.
pub const DEFAULT_GENRES_TIMEOUT_MS: u64 = 4_000;

/// Maximum number of per-category [`GenreBrowseResult`] entries cached in memory.
pub const MAX_GENRE_CACHE_ENTRIES: usize = 32;

/// Builds an InnerTube `WEB_REMIX` `/youtubei/v1/browse` payload for `FEmusic_moods_and_genres`.
pub fn build_moods_and_genres_payload() -> String {
    let client = InnerTubeClient::WebRemix;
    json!({
        "browseId": MOODS_AND_GENRES_BROWSE_ID,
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

/// Builds an InnerTube `WEB_REMIX` `/youtubei/v1/browse` payload for a genre category `params`.
pub fn build_genre_category_payload(params: &str) -> String {
    let client = InnerTubeClient::WebRemix;
    json!({
        "browseId": MOODS_AND_GENRES_CATEGORY_BROWSE_ID,
        "params": params.trim(),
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

/// Parses a `FEmusic_moods_and_genres` InnerTube `/browse` JSON response into deduplicated
/// [`MusicGenreCategory`] tiles.
pub fn parse_moods_and_genres_response(
    body: &str,
) -> Result<Vec<MusicGenreCategory>, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse moods_and_genres /browse JSON: {err}"),
            recoverable: true,
        })?;

    let mut categories = Vec::new();
    let mut seen_params = HashSet::new();
    collect_navigation_buttons(&root, &mut categories, &mut seen_params);
    Ok(categories)
}

/// Parses a `FEmusic_moods_and_genres_category` InnerTube `/browse` JSON response into
/// playlists, albums, and songs.
pub fn parse_genre_category_response(
    body: &str,
    fallback_title: &str,
) -> Result<GenreBrowseResult, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse genre category /browse JSON: {err}"),
            recoverable: true,
        })?;

    let header_title = root
        .get("header")
        .and_then(find_music_header_title)
        .or_else(|| find_music_header_title(&root));

    let title = header_title
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let trimmed = fallback_title.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .unwrap_or_else(|| "Genre".to_string());

    let mut state = CategoryParseState::default();
    collect_category_items(&root, &mut state);

    Ok(GenreBrowseResult {
        title,
        playlists: state.playlists,
        albums: state.albums,
        songs: state.songs,
        used_fallback_search: false,
    })
}

/// Resolves a UI genre label against fetched YouTube Music categories using
/// case-insensitive matching and Spanish/English alias support.
pub fn resolve_genre_params(
    genre_label: &str,
    categories: &[MusicGenreCategory],
) -> Option<String> {
    let trimmed = genre_label.trim();
    if trimmed.is_empty() || categories.is_empty() {
        return None;
    }

    let norm_label = fold_ascii_lower(trimmed);
    let folded_categories: Vec<(String, &MusicGenreCategory)> = categories
        .iter()
        .map(|cat| (fold_ascii_lower(&cat.title), cat))
        .collect();

    // 1. Exact case-insensitive / accent-folded match.
    for (cat_norm, cat) in &folded_categories {
        if cat_norm == &norm_label || cat.title.trim().eq_ignore_ascii_case(trimmed) {
            return Some(cat.params.clone());
        }
    }

    // 2. Spanish/English alias rules in priority order.
    const ALIAS_RULES: &[(&[&str], &[&str])] = &[
        (
            &["latina", "latino", "reggaeton", "urbano"],
            &["latin", "reggaeton", "urbano latino", "musica latina"],
        ),
        (
            &["electronica", "electronic", "dance"],
            &["dance", "electronic", "edm"],
        ),
        (
            &["entrenamiento", "workout"],
            &["workout", "fitness", "gym"],
        ),
        (
            &["relax", "relajacion", "relajar", "lo-fi", "lofi", "chill"],
            &["chill", "feel good", "focus", "lo-fi"],
        ),
        (&["baladas", "romance"], &["romance", "latin"]),
        (
            &["indie", "alternativo", "alternative"],
            &["indie", "alternative"],
        ),
        (
            &["hip-hop", "hip hop", "rap"],
            &["hip-hop", "hip hop", "rap"],
        ),
        (&["r&b", "soul"], &["r&b", "soul"]),
        (&["pop"], &["pop"]),
        (&["rock"], &["rock"]),
        (&["focus"], &["focus"]),
        (&["jazz"], &["jazz"]),
    ];

    for (triggers, targets) in ALIAS_RULES {
        if triggers.iter().any(|trigger| norm_label.contains(trigger)) {
            for target in *targets {
                if let Some((_, cat)) = folded_categories
                    .iter()
                    .find(|(cat_norm, _)| cat_norm.contains(target))
                {
                    return Some(cat.params.clone());
                }
            }
        }
    }

    // 3. Fallback token containment match.
    for token in norm_label
        .split(|ch: char| ch == '/' || ch.is_whitespace())
        .map(str::trim)
        .filter(|tok| tok.len() >= 3)
    {
        if let Some((_, cat)) = folded_categories
            .iter()
            .find(|(cat_norm, _)| cat_norm.contains(token))
        {
            return Some(cat.params.clone());
        }
    }

    None
}

#[derive(Clone)]
struct CachedCategories {
    items: Vec<MusicGenreCategory>,
    expires_at_epoch_ms: u64,
}

#[derive(Clone)]
struct CachedGenreBrowse {
    result: GenreBrowseResult,
    expires_at_epoch_ms: u64,
    inserted_at_epoch_ms: u64,
}

/// Resolves YouTube Music Moods & Genres hub categories and category contents via
/// `WEB_REMIX` `/youtubei/v1/browse`, with bounded 30-minute TTL caching and clean fallback
/// to [`MusicSearchResolver::search_music`].
pub struct MusicGenresResolver {
    http: Arc<dyn HttpClient>,
    audio_source: Arc<dyn AudioSourceProvider>,
    music_base_url: String,
    clock: Arc<dyn Clock>,
    categories_cache: Mutex<Option<CachedCategories>>,
    browse_cache: Mutex<HashMap<String, CachedGenreBrowse>>,
}

impl MusicGenresResolver {
    /// Creates a [`MusicGenresResolver`] targeting [`YOUTUBE_MUSIC_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>, audio_source: Arc<dyn AudioSourceProvider>) -> Self {
        Self::with_base_url(http, audio_source, YOUTUBE_MUSIC_BASE_URL)
    }

    /// Creates a [`MusicGenresResolver`] targeting a custom `music_base_url`.
    pub fn with_base_url(
        http: Arc<dyn HttpClient>,
        audio_source: Arc<dyn AudioSourceProvider>,
        music_base_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            audio_source,
            music_base_url: music_base_url.into().trim_end_matches('/').to_string(),
            clock: Arc::new(SystemClock {}),
            categories_cache: Mutex::new(None),
            browse_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Overrides the clock used for TTL cache expiry (intended for tests).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Fetches Moods & Genres categories from `FEmusic_moods_and_genres` using a 30-minute TTL cache.
    pub fn list_genres(&self) -> Result<Vec<MusicGenreCategory>, PlaybackError> {
        let now_ms = self.clock.now_epoch_ms();
        {
            let guard = self
                .categories_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(ref cached) = *guard {
                if now_ms < cached.expires_at_epoch_ms {
                    return Ok(cached.items.clone());
                }
            }
        }

        let payload = build_moods_and_genres_payload();
        let request = build_innertube_request(
            &self.music_base_url,
            INNERTUBE_BROWSE_PATH,
            InnerTubeClient::WebRemix,
            payload,
        )
        .with_timeouts(DEFAULT_GENRES_TIMEOUT_MS, DEFAULT_GENRES_TIMEOUT_MS);

        let response = self.http.send(&request)?;
        let categories = match response.status {
            429 => return Err(rate_limited_error(ProviderId::YouTube, &response)),
            200 => parse_moods_and_genres_response(&response.body)?,
            status => return Err(browse_http_error(status, &response)),
        };

        let store_now_ms = self.clock.now_epoch_ms();
        {
            let mut guard = self
                .categories_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(CachedCategories {
                items: categories.clone(),
                expires_at_epoch_ms: store_now_ms.saturating_add(DEFAULT_GENRES_CACHE_TTL_MS),
            });
        }

        Ok(categories)
    }

    /// Browses a genre category using explicit `params` or resolved category `params`,
    /// falling back to `"{genre_label} hits playlist"` search when unmapped or browse fails.
    pub fn browse_genre(
        &self,
        genre_label: &str,
        params: Option<&str>,
    ) -> Result<GenreBrowseResult, PlaybackError> {
        let trimmed_label = genre_label.trim();
        let explicit_params = params.map(str::trim).filter(|p| !p.is_empty());

        let resolved_params = if let Some(p) = explicit_params {
            Some(p.to_string())
        } else {
            match self.list_genres() {
                Ok(categories) => resolve_genre_params(trimmed_label, &categories),
                Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
                Err(_) => None,
            }
        };

        if let Some(ref category_params) = resolved_params {
            let now_ms = self.clock.now_epoch_ms();
            {
                let mut guard = self
                    .browse_cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(entry) = guard.get(category_params) {
                    if now_ms < entry.expires_at_epoch_ms {
                        return Ok(entry.result.clone());
                    }
                }
                guard.remove(category_params);
            }

            let payload = build_genre_category_payload(category_params);
            let request = build_innertube_request(
                &self.music_base_url,
                INNERTUBE_BROWSE_PATH,
                InnerTubeClient::WebRemix,
                payload,
            )
            .with_timeouts(DEFAULT_GENRES_TIMEOUT_MS, DEFAULT_GENRES_TIMEOUT_MS);

            match self.http.send(&request) {
                Ok(response) if response.status == 429 => {
                    return Err(rate_limited_error(ProviderId::YouTube, &response));
                }
                Ok(response) if response.status == 200 => {
                    if let Ok(result) = parse_genre_category_response(&response.body, trimmed_label)
                    {
                        if has_genre_browse_content(&result) {
                            self.cache_browse_result(category_params, &result);
                            return Ok(result);
                        }
                    }
                }
                Ok(_) | Err(_) => {}
            }
        }

        if trimmed_label.is_empty() {
            return Ok(GenreBrowseResult {
                title: String::new(),
                playlists: Vec::new(),
                albums: Vec::new(),
                songs: Vec::new(),
                used_fallback_search: false,
            });
        }

        let search_query = format!("{trimmed_label} hits playlist");
        let search_resolver = MusicSearchResolver::with_base_url(
            Arc::clone(&self.http),
            Arc::clone(&self.audio_source),
            &self.music_base_url,
        );
        let search_result = search_resolver.search_music(&search_query, MusicSearchFilter::All)?;

        Ok(GenreBrowseResult {
            title: trimmed_label.to_string(),
            playlists: Vec::new(),
            albums: search_result.albums,
            songs: search_result.songs,
            used_fallback_search: true,
        })
    }

    fn cache_browse_result(&self, params: &str, result: &GenreBrowseResult) {
        let now_ms = self.clock.now_epoch_ms();
        let mut guard = self
            .browse_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|_, entry| now_ms < entry.expires_at_epoch_ms);
        while guard.len() >= MAX_GENRE_CACHE_ENTRIES && !guard.contains_key(params) {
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
            params.to_string(),
            CachedGenreBrowse {
                result: result.clone(),
                expires_at_epoch_ms: now_ms.saturating_add(DEFAULT_GENRES_CACHE_TTL_MS),
                inserted_at_epoch_ms: now_ms,
            },
        );
    }
}

fn has_genre_browse_content(result: &GenreBrowseResult) -> bool {
    !result.playlists.is_empty() || !result.albums.is_empty() || !result.songs.is_empty()
}

fn fold_ascii_lower(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_was_space = true;
    for ch in input.trim().chars() {
        let mapped = match ch {
            'á' | 'à' | 'ä' | 'â' | 'Á' | 'À' | 'Ä' | 'Â' => 'a',
            'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'Ó' | 'Ò' | 'Ö' | 'Ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
            'ñ' | 'Ñ' => 'n',
            _ => ch.to_ascii_lowercase(),
        };
        if mapped.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(mapped);
            last_was_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn collect_navigation_buttons(
    value: &Value,
    categories: &mut Vec<MusicGenreCategory>,
    seen_params: &mut HashSet<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(btn) = map
                .get("musicNavigationButtonRenderer")
                .and_then(Value::as_object)
            {
                if let Some(cat) = parse_navigation_button(btn) {
                    if seen_params.insert(cat.params.clone()) {
                        categories.push(cat);
                    }
                }
            }
            for child in map.values() {
                collect_navigation_buttons(child, categories, seen_params);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_navigation_buttons(item, categories, seen_params);
            }
        }
        _ => {}
    }
}

fn parse_navigation_button(btn: &serde_json::Map<String, Value>) -> Option<MusicGenreCategory> {
    let title = btn
        .get("buttonText")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;
    let params = btn
        .get("clickCommand")
        .and_then(|c| c.get("browseEndpoint"))
        .and_then(|b| b.get("params"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())?
        .to_string();

    let color_val = btn
        .get("solid")
        .and_then(|s| s.get("leftStripeColor"))
        .or_else(|| {
            btn.get("colorStyle")
                .and_then(|c| c.get("solid"))
                .and_then(|s| s.get("leftStripeColor"))
        });

    let color_argb = color_val.and_then(|v| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .or_else(|| v.as_i64().map(|n| n as u32))
    });

    Some(MusicGenreCategory {
        title,
        params,
        color_argb,
    })
}

fn find_music_header_title(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(header) = map.get("musicHeaderRenderer").and_then(Value::as_object) {
                if let Some(title) = header.get("title").and_then(extract_text) {
                    if !title.is_empty() {
                        return Some(title);
                    }
                }
            }
            for child in map.values() {
                if let Some(found) = find_music_header_title(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_music_header_title(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

#[derive(Default)]
struct CategoryParseState {
    playlists: Vec<GenrePlaylistItem>,
    seen_playlist_ids: HashSet<String>,
    albums: Vec<AlbumSearchItem>,
    seen_album_ids: HashSet<String>,
    songs: Vec<Track>,
    seen_song_ids: HashSet<String>,
}

fn collect_category_items(value: &Value, state: &mut CategoryParseState) {
    match value {
        Value::Object(map) => {
            if let Some(two_row) = map
                .get("musicTwoRowItemRenderer")
                .and_then(Value::as_object)
            {
                parse_category_two_row_item(two_row, state);
                return;
            }
            if let Some(responsive) = map
                .get("musicResponsiveListItemRenderer")
                .and_then(Value::as_object)
            {
                parse_category_responsive_item(responsive, state);
                return;
            }
            for child in map.values() {
                collect_category_items(child, state);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_category_items(item, state);
            }
        }
        _ => {}
    }
}

fn parse_category_two_row_item(
    renderer: &serde_json::Map<String, Value>,
    state: &mut CategoryParseState,
) {
    let Some(title) = renderer
        .get("title")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())
    else {
        return;
    };
    let subtitle = renderer
        .get("subtitle")
        .and_then(extract_text)
        .unwrap_or_default();

    let nav_browse_id = renderer
        .get("navigationEndpoint")
        .and_then(|n| n.get("browseEndpoint"))
        .and_then(|b| b.get("browseId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let play_ep = renderer.get("thumbnailOverlay").and_then(|o| {
        o.pointer(
            "/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint",
        )
    });
    let watch_playlist_id = play_ep
        .and_then(|ep| {
            ep.pointer("/watchPlaylistEndpoint/playlistId")
                .or_else(|| ep.pointer("/watchEndpoint/playlistId"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let artwork_url = renderer
        .get("thumbnailRenderer")
        .or_else(|| renderer.get("thumbnail"))
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    if let Some(browse_id) = nav_browse_id {
        if browse_id.starts_with("VL")
            || browse_id.starts_with("RDCLAK")
            || browse_id.starts_with("PL")
        {
            if state.seen_playlist_ids.insert(browse_id.clone()) {
                let playlist_id = watch_playlist_id.or_else(|| {
                    Some(
                        browse_id
                            .strip_prefix("VL")
                            .unwrap_or(&browse_id)
                            .to_string(),
                    )
                });
                state.playlists.push(GenrePlaylistItem {
                    browse_id,
                    playlist_id,
                    title,
                    subtitle,
                    artwork_url,
                });
            }
            return;
        }
        if browse_id.starts_with("MPREb_") || browse_id.starts_with("OLAK") {
            if state.seen_album_ids.insert(browse_id.clone()) {
                let (artist, year, is_single) = parse_album_subtitle_metadata(&subtitle, "");
                state.albums.push(AlbumSearchItem {
                    browse_id,
                    title,
                    artist,
                    year,
                    artwork_url,
                    is_single,
                });
            }
            return;
        }
    }

    if let Some(pl_id) = watch_playlist_id {
        if pl_id.starts_with("RDCLAK") || pl_id.starts_with("PL") {
            let browse_id = format!("VL{pl_id}");
            if state.seen_playlist_ids.insert(browse_id.clone()) {
                state.playlists.push(GenrePlaylistItem {
                    browse_id,
                    playlist_id: Some(pl_id),
                    title,
                    subtitle,
                    artwork_url,
                });
            }
        }
    }
}

fn parse_category_responsive_item(
    renderer: &serde_json::Map<String, Value>,
    state: &mut CategoryParseState,
) {
    let Some(video_id) = extract_music_item_video_id(renderer) else {
        return;
    };
    let Some(flex_cols) = renderer.get("flexColumns").and_then(Value::as_array) else {
        return;
    };
    let Some(title) = flex_cols
        .first()
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
        .filter(|t| !t.is_empty())
    else {
        return;
    };

    if !state.seen_song_ids.insert(video_id.clone()) {
        return;
    }

    let col1_text = flex_column_text(flex_cols, 1).unwrap_or_default();
    let col2_text = flex_column_text(flex_cols, 2).unwrap_or_default();
    let artwork_url = renderer
        .get("thumbnail")
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    let track = build_track_from_responsive(
        renderer,
        flex_cols,
        video_id,
        title,
        &col1_text,
        &col2_text,
        artwork_url,
        true,
    );
    state.songs.push(track);
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::domain::{ProviderId, SearchResult, TrackId};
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

    struct StubAudioSource {
        tracks: Vec<Track>,
    }

    impl AudioSourceProvider for StubAudioSource {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }

        fn search(&self, _query: &str) -> Result<SearchResult, PlaybackError> {
            Ok(SearchResult {
                tracks: self.tracks.clone(),
                artists: Vec::new(),
                albums: Vec::new(),
            })
        }

        fn resolve_stream(
            &self,
            _track_id: &TrackId,
        ) -> Result<crate::domain::StreamSource, PlaybackError> {
            unreachable!("not used in genres tests")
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

    fn moods_and_genres_json() -> String {
        r#"{
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "gridRenderer": {
                                            "items": [
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Latin"}]},
                                                        "solid": {"leftStripeColor": 4294927999},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX1lMbVZ"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Latin"}]},
                                                        "solid": {"leftStripeColor": 4294927999},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX1lMbVZ"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Dance & Electronic"}]},
                                                        "solid": {"leftStripeColor": 4278238420},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX2RhbmNl"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Workout"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX3dvcmtvdXQ%3D"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Chill"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX2NoaWxs"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Romance"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX3JvbWFuY2U%3D"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Indie & Alternative"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX2luZGll"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Hip-Hop"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX2hpcGhvcA%3D%3D"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "R&B & Soul"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX3JuYg%3D%3D"}}
                                                    }
                                                },
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": {"runs": [{"text": "Pop"}]},
                                                        "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": "ggMPOg1uX3BvcA%3D%3D"}}
                                                    }
                                                }
                                            ]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        }"#.to_string()
    }

    fn genre_category_json(title: &str) -> String {
        format!(
            r#"{{
                "header": {{
                    "musicHeaderRenderer": {{
                        "title": {{"runs": [{{"text": "{title}"}}]}}
                    }}
                }},
                "contents": {{
                    "singleColumnBrowseResultsRenderer": {{
                        "tabs": [{{
                            "tabRenderer": {{
                                "content": {{
                                    "sectionListRenderer": {{
                                        "contents": [
                                            {{
                                                "musicCarouselShelfRenderer": {{
                                                    "contents": [
                                                        {{
                                                            "musicTwoRowItemRenderer": {{
                                                                "title": {{"runs": [{{"text": "Viva Latino"}}]}},
                                                                "subtitle": {{"runs": [{{"text": "YouTube Music"}}]}},
                                                                "navigationEndpoint": {{"browseEndpoint": {{"browseId": "VLRDCLAK5uy_viva"}}}},
                                                                "thumbnailRenderer": {{
                                                                    "musicThumbnailRenderer": {{
                                                                        "thumbnail": {{"thumbnails": [{{"url": "https://lh3.googleusercontent.com/pl1=w226-h226-l90-rj"}}]}}
                                                                    }}
                                                                }}
                                                            }}
                                                        }},
                                                        {{
                                                            "musicTwoRowItemRenderer": {{
                                                                "title": {{"runs": [{{"text": "Viva Latino"}}]}},
                                                                "subtitle": {{"runs": [{{"text": "Duplicate"}}]}},
                                                                "navigationEndpoint": {{"browseEndpoint": {{"browseId": "VLRDCLAK5uy_viva"}}}}
                                                            }}
                                                        }},
                                                        {{
                                                            "musicTwoRowItemRenderer": {{
                                                                "title": {{"runs": [{{"text": "Un Verano Sin Ti"}}]}},
                                                                "subtitle": {{"runs": [{{"text": "Album • Bad Bunny • 2022"}}]}},
                                                                "navigationEndpoint": {{"browseEndpoint": {{"browseId": "MPREb_uvst"}}}},
                                                                "thumbnailRenderer": {{
                                                                    "musicThumbnailRenderer": {{
                                                                        "thumbnail": {{"thumbnails": [{{"url": "https://lh3.googleusercontent.com/alb1=w120-h120-l90-rj"}}]}}
                                                                    }}
                                                                }}
                                                            }}
                                                        }}
                                                    ]
                                                }}
                                            }},
                                            {{
                                                "musicShelfRenderer": {{
                                                    "contents": [
                                                        {{
                                                            "musicResponsiveListItemRenderer": {{
                                                                "playlistItemData": {{"videoId": "song-1"}},
                                                                "flexColumns": [
                                                                    {{"musicResponsiveListItemFlexColumnRenderer": {{"text": {{"simpleText": "Tití Me Preguntó"}}}}}},
                                                                    {{"musicResponsiveListItemFlexColumnRenderer": {{"text": {{"simpleText": "Bad Bunny • Un Verano Sin Ti • 4:03"}}}}}}
                                                                ],
                                                                "thumbnail": {{
                                                                    "musicThumbnailRenderer": {{
                                                                        "thumbnail": {{"thumbnails": [{{"url": "https://lh3.googleusercontent.com/s1=w120-h120-l90-rj"}}]}}
                                                                    }}
                                                                }}
                                                            }}
                                                        }},
                                                        {{
                                                            "musicResponsiveListItemRenderer": {{
                                                                "playlistItemData": {{"videoId": "song-1"}},
                                                                "flexColumns": [
                                                                    {{"musicResponsiveListItemFlexColumnRenderer": {{"text": {{"simpleText": "Duplicate Song"}}}}}}
                                                                ]
                                                            }}
                                                        }}
                                                    ]
                                                }}
                                            }}
                                        ]
                                    }}
                                }}
                            }}
                        }}]
                    }}
                }}
            }}"#
        )
    }

    #[test]
    fn builds_payloads_and_parses_hub_and_category_responses() {
        let hub_payload: Value = serde_json::from_str(&build_moods_and_genres_payload()).unwrap();
        assert_eq!(hub_payload["browseId"], MOODS_AND_GENRES_BROWSE_ID);
        assert_eq!(hub_payload["context"]["client"]["clientName"], "WEB_REMIX");

        let cat_payload: Value =
            serde_json::from_str(&build_genre_category_payload(" ggMPOg1uX1lMbVZ ")).unwrap();
        assert_eq!(cat_payload["browseId"], MOODS_AND_GENRES_CATEGORY_BROWSE_ID);
        assert_eq!(cat_payload["params"], "ggMPOg1uX1lMbVZ");

        let cats = parse_moods_and_genres_response(&moods_and_genres_json()).unwrap();
        assert_eq!(cats.len(), 9);
        assert_eq!(cats[0].title, "Latin");
        assert_eq!(cats[0].params, "ggMPOg1uX1lMbVZ");
        assert_eq!(cats[0].color_argb, Some(4294927999));
        assert_eq!(cats[2].color_argb, None);

        let parsed =
            parse_genre_category_response(&genre_category_json("Latin"), "Fallback").unwrap();
        assert_eq!(parsed.title, "Latin");
        assert!(!parsed.used_fallback_search);
        assert_eq!(parsed.playlists.len(), 1);
        assert_eq!(parsed.playlists[0].browse_id, "VLRDCLAK5uy_viva");
        assert_eq!(
            parsed.playlists[0].playlist_id.as_deref(),
            Some("RDCLAK5uy_viva")
        );
        assert_eq!(
            parsed.playlists[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/pl1=w600-h600-l90-rj")
        );
        assert_eq!(parsed.albums.len(), 1);
        assert_eq!(parsed.albums[0].browse_id, "MPREb_uvst");
        assert_eq!(parsed.albums[0].artist, "Bad Bunny");
        assert_eq!(parsed.albums[0].year.as_deref(), Some("2022"));
        assert_eq!(parsed.songs.len(), 1);
        assert_eq!(parsed.songs[0].id.external_id, "song-1");
        assert_eq!(parsed.songs[0].duration_ms, 243_000);

        assert!(matches!(
            parse_moods_and_genres_response("{bad"),
            Err(PlaybackError::SourceResolutionFailed { .. })
        ));
        assert!(matches!(
            parse_genre_category_response("{bad", "X"),
            Err(PlaybackError::SourceResolutionFailed { .. })
        ));
    }

    #[test]
    fn resolves_spanish_and_english_genre_aliases() {
        let cats = parse_moods_and_genres_response(&moods_and_genres_json()).unwrap();

        assert_eq!(
            resolve_genre_params("Latina / Reggaetón", &cats).as_deref(),
            Some("ggMPOg1uX1lMbVZ")
        );
        assert_eq!(
            resolve_genre_params("Electrónica", &cats).as_deref(),
            Some("ggMPOg1uX2RhbmNl")
        );
        assert_eq!(
            resolve_genre_params("Entrenamiento", &cats).as_deref(),
            Some("ggMPOg1uX3dvcmtvdXQ%3D")
        );
        assert_eq!(
            resolve_genre_params("Relax / Lo-fi", &cats).as_deref(),
            Some("ggMPOg1uX2NoaWxs")
        );
        assert_eq!(
            resolve_genre_params("Baladas", &cats).as_deref(),
            Some("ggMPOg1uX3JvbWFuY2U%3D")
        );
        assert_eq!(
            resolve_genre_params("Indie / Alternativo", &cats).as_deref(),
            Some("ggMPOg1uX2luZGll")
        );
        assert_eq!(
            resolve_genre_params("Hip-Hop / Rap", &cats).as_deref(),
            Some("ggMPOg1uX2hpcGhvcA%3D%3D")
        );
        assert_eq!(
            resolve_genre_params("R&B / Soul", &cats).as_deref(),
            Some("ggMPOg1uX3JuYg%3D%3D")
        );
        assert_eq!(
            resolve_genre_params("pop", &cats).as_deref(),
            Some("ggMPOg1uX3BvcA%3D%3D")
        );
        assert_eq!(resolve_genre_params("Unknown Niche Genre", &cats), None);
        assert_eq!(resolve_genre_params("Pop", &[]), None);
    }

    #[test]
    fn resolver_caches_hub_and_categories_and_falls_back_cleanly() {
        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(&moods_and_genres_json()),
            ok_json(&genre_category_json("Latin")),
            // After TTL expiry: hub re-fetch
            ok_json(&moods_and_genres_json()),
            // Unmapped genre -> MusicSearchResolver hits /search (All + Songs in parallel -> fallback to StubAudioSource)
            ok_json(r#"{"contents":{}}"#),
            ok_json(r#"{"contents":{}}"#),
        ]));
        let stub_audio = Arc::new(StubAudioSource {
            tracks: vec![Track {
                id: TrackId {
                    provider: ProviderId::YouTube,
                    external_id: "fb-1".to_string(),
                },
                title: "Fallback Song".to_string(),
                artist: "Fallback Artist".to_string(),
                album: None,
                duration_ms: 200_000,
                artwork_url: None,
                explicit: false,
            }],
        });
        let clock = Arc::new(ManualClock::new(100_000));
        let resolver = MusicGenresResolver::new(http.clone(), stub_audio).with_clock(clock.clone());

        // 1. First list_genres fetches hub
        let cats1 = resolver.list_genres().unwrap();
        assert_eq!(cats1.len(), 9);
        assert_eq!(http.recorded_requests().len(), 1);

        // 2. browse_genre hits cached hub + fetches category
        let res1 = resolver.browse_genre("Latina / Reggaetón", None).unwrap();
        assert_eq!(res1.title, "Latin");
        assert!(!res1.used_fallback_search);
        assert_eq!(res1.playlists.len(), 1);
        assert_eq!(http.recorded_requests().len(), 2);

        // 3. Second browse_genre within 30m TTL hits both caches (0 new requests!)
        clock.advance(DEFAULT_GENRES_CACHE_TTL_MS - 1_000);
        let res2 = resolver
            .browse_genre("Latina / Reggaetón", Some("ggMPOg1uX1lMbVZ"))
            .unwrap();
        assert_eq!(res2, res1);
        assert_eq!(http.recorded_requests().len(), 2);

        // 4. After TTL expiry, hub re-fetches and unmapped genre falls back to search
        clock.advance(2_000);
        let fallback_res = resolver.browse_genre("Cumbia Villera", None).unwrap();
        assert!(fallback_res.used_fallback_search);
        assert_eq!(fallback_res.title, "Cumbia Villera");
        assert_eq!(fallback_res.songs.len(), 1);
        assert_eq!(fallback_res.songs[0].id.external_id, "fb-1");
        assert_eq!(http.recorded_requests().len(), 5);
    }

    #[test]
    fn resolver_propagates_429_and_falls_back_on_500() {
        let stub_audio = Arc::new(StubAudioSource {
            tracks: vec![Track {
                id: TrackId {
                    provider: ProviderId::YouTube,
                    external_id: "fb-500".to_string(),
                },
                title: "Recovered Song".to_string(),
                artist: "Artist".to_string(),
                album: None,
                duration_ms: 180_000,
                artwork_url: None,
                explicit: false,
            }],
        });

        // 429 on list_genres propagates immediately
        let http_429 = Arc::new(MockHttpClient::with_responses(vec![status_response(429)]));
        let resolver_429 = MusicGenresResolver::new(http_429, stub_audio.clone());
        assert!(matches!(
            resolver_429.list_genres().unwrap_err(),
            PlaybackError::RateLimited { .. }
        ));

        // 429 on explicit category browse propagates immediately
        let http_cat_429 = Arc::new(MockHttpClient::with_responses(vec![status_response(429)]));
        let resolver_cat_429 = MusicGenresResolver::new(http_cat_429, stub_audio.clone());
        assert!(matches!(
            resolver_cat_429
                .browse_genre("Pop", Some("param-pop"))
                .unwrap_err(),
            PlaybackError::RateLimited { .. }
        ));

        // 500 on category browse falls back cleanly to search (All + Songs in parallel)
        let http_500_fallback = Arc::new(MockHttpClient::with_responses(vec![
            status_response(500),
            ok_json(r#"{"contents":{}}"#),
            ok_json(r#"{"contents":{}}"#),
        ]));
        let resolver_500 = MusicGenresResolver::new(http_500_fallback, stub_audio.clone());
        let recovered = resolver_500
            .browse_genre("Rock", Some("param-rock"))
            .unwrap();
        assert!(recovered.used_fallback_search);
        assert_eq!(recovered.songs[0].id.external_id, "fb-500");

        // Edge cases: colorStyle/solid/leftStripeColor, watchPlaylistEndpoint fallback, token resolution,
        // empty label, and bounded cache eviction at MAX_GENRE_CACHE_ENTRIES.
        let alt_hub = r#"{"items":[
            {"musicNavigationButtonRenderer":{
                "buttonText":{"simpleText":"Acoustic Folk"},
                "colorStyle":{"solid":{"leftStripeColor":4280000000}},
                "clickCommand":{"browseEndpoint":{"params":"p_folk"}}
            }}
        ]}"#;
        let alt_cats = parse_moods_and_genres_response(alt_hub).unwrap();
        assert_eq!(alt_cats.len(), 1);
        assert_eq!(alt_cats[0].color_argb, Some(4280000000));
        assert_eq!(
            resolve_genre_params("Indie / Folk", &alt_cats).as_deref(),
            Some("p_folk")
        );

        let watch_pl_cat = r#"{"contents":{"items":[{"musicTwoRowItemRenderer":{
            "title":{"simpleText":"Watch Playlist"},
            "subtitle":{"simpleText":"Curated"},
            "thumbnailOverlay":{"musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{"playNavigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"RDCLAK5uy_watch"}}}}}}
        }}]}}"#;
        let parsed_watch = parse_genre_category_response(watch_pl_cat, "FallbackTitle").unwrap();
        assert_eq!(parsed_watch.title, "FallbackTitle");
        assert_eq!(parsed_watch.playlists.len(), 1);
        assert_eq!(parsed_watch.playlists[0].browse_id, "VLRDCLAK5uy_watch");
    }

    #[test]
    fn resolver_handles_empty_label_and_caps_browse_cache() {
        let stub_audio = Arc::new(StubAudioSource { tracks: Vec::new() });
        let mut responses = vec![ok_json(&moods_and_genres_json())];
        for idx in 0..=MAX_GENRE_CACHE_ENTRIES {
            responses.push(ok_json(&genre_category_json(&format!("Cap-{idx}"))));
        }
        let http = Arc::new(MockHttpClient::with_responses(responses));
        let clock = Arc::new(ManualClock::new(50_000));
        let resolver = MusicGenresResolver::new(http, stub_audio).with_clock(clock.clone());

        let empty = resolver.browse_genre("   ", None).unwrap();
        assert!(empty.title.is_empty());
        assert!(!empty.used_fallback_search);

        for idx in 0..=MAX_GENRE_CACHE_ENTRIES {
            clock.advance(10);
            let res = resolver
                .browse_genre("Genre", Some(&format!("p-{idx}")))
                .unwrap();
            assert_eq!(res.title, format!("Cap-{idx}"));
        }
        assert_eq!(
            resolver.browse_cache.lock().unwrap().len(),
            MAX_GENRE_CACHE_ENTRIES
        );
    }

    #[test]
    fn resolve_genre_params_maps_spanish_aliases_and_exact_titles() {
        let categories = vec![
            MusicGenreCategory {
                title: "Pop".to_string(),
                params: "ggMPOg1uX1pop".to_string(),
                color_argb: None,
            },
            MusicGenreCategory {
                title: "Latin".to_string(),
                params: "ggMPOg1uX1latin".to_string(),
                color_argb: None,
            },
            MusicGenreCategory {
                title: "Dance & Electronic".to_string(),
                params: "ggMPOg1uX1edm".to_string(),
                color_argb: None,
            },
            MusicGenreCategory {
                title: "Chill".to_string(),
                params: "ggMPOg1uX1chill".to_string(),
                color_argb: None,
            },
        ];

        assert_eq!(
            resolve_genre_params("Pop", &categories).as_deref(),
            Some("ggMPOg1uX1pop")
        );
        assert_eq!(
            resolve_genre_params("Latino", &categories).as_deref(),
            Some("ggMPOg1uX1latin")
        );
        assert_eq!(
            resolve_genre_params("Urbano", &categories).as_deref(),
            Some("ggMPOg1uX1latin")
        );
        assert_eq!(
            resolve_genre_params("Electrónica", &categories).as_deref(),
            Some("ggMPOg1uX1edm")
        );
        assert_eq!(
            resolve_genre_params("Relajación", &categories).as_deref(),
            Some("ggMPOg1uX1chill")
        );
    }
}
