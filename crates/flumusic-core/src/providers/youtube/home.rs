use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::domain::{
    HomeFeed, HomePlaylistItem, MusicSearchFilter, PlaybackError, ProviderId, Track, TrackId,
};
use crate::providers::http::HttpClient;
use crate::providers::playlist_import::INNERTUBE_BROWSE_PATH;
use crate::storage::MetadataSyncProvider;

use super::artist::{extract_music_item_video_id, extract_thumbnail_url, upgrade_if_square};
use super::auth::{YouTubeAuthSession, YOUTUBE_MUSIC_ORIGIN};
use super::innertube::{build_innertube_request, extract_text, InnerTubeClient};
use super::music_search::{build_track_from_responsive, flex_column_text, MusicSearchResolver};
use super::radio::{
    build_music_next_payload, build_music_next_request, canonical_track_key,
    parse_music_next_candidates, YOUTUBE_MUSIC_BASE_URL,
};
use super::resilience::{Clock, SystemClock};
use super::AudioSourceProvider;

/// Default country/region ISO code when the device does not provide one.
pub const DEFAULT_HOME_COUNTRY_CODE: &str = "PE";

/// InnerTube `WEB_REMIX` browseId for the personalized / anonymous Home feed.
pub const HOME_BROWSE_ID: &str = "FEmusic_home";

/// InnerTube `WEB_REMIX` browseId for regional music charts / trending tracks.
pub const CHARTS_BROWSE_ID: &str = "FEmusic_charts";

/// InnerTube `WEB_REMIX` browseId for the authenticated user's playlists library.
pub const LIKED_PLAYLISTS_BROWSE_ID: &str = "FEmusic_liked_playlists";

/// In-memory TTL (15 minutes) for resolved Home feed snapshots.
pub const DEFAULT_HOME_MEMORY_TTL_MS: u64 = 15 * 60 * 1_000;

/// Persistent SQLite offline fallback TTL (6 hours) for Home feed snapshots.
pub const DEFAULT_HOME_SQLITE_TTL_MS: u64 = 6 * 60 * 60 * 1_000;

/// Short timeout (4.5 seconds) per InnerTube request during Home loading.
pub const DEFAULT_HOME_TIMEOUT_MS: u64 = 4_500;

const MAX_BASED_ON_TRACKS: usize = 12;
const MAX_TRENDING_TRACKS: usize = 12;
const MAX_RECOMMENDED_COLLECTIONS: usize = 12;
const MAX_USER_PLAYLISTS: usize = 12;
const MAX_HOME_MEMORY_ENTRIES: usize = 8;

/// Normalizes an optional region code to a valid 2-letter uppercase ISO country code,
/// defaulting to [`DEFAULT_HOME_COUNTRY_CODE`] (`"PE"`).
pub fn normalize_country_code(raw: Option<&str>) -> String {
    let Some(candidate) = raw.map(str::trim) else {
        return DEFAULT_HOME_COUNTRY_CODE.to_string();
    };
    let upper = candidate.to_ascii_uppercase();
    if upper.len() == 2 && upper.bytes().all(|b| b.is_ascii_alphabetic()) {
        upper
    } else {
        DEFAULT_HOME_COUNTRY_CODE.to_string()
    }
}

/// Builds an InnerTube `WEB_REMIX` `/youtubei/v1/browse` payload for Home/Charts/Library
/// localized to `country_code`.
pub fn build_home_browse_payload(browse_id: &str, country_code: &str) -> String {
    let client = InnerTubeClient::WebRemix;
    let gl = normalize_country_code(Some(country_code));
    json!({
        "browseId": browse_id.trim(),
        "context": {
            "client": {
                "clientName": client.client_name(),
                "clientVersion": client.client_version(),
                "hl": "es",
                "gl": gl
            }
        }
    })
    .to_string()
}

/// Parsed elements extracted from a `FEmusic_home` or `FEmusic_charts` `/browse` payload.
#[derive(Debug, Default)]
pub struct ParsedBrowseHome {
    pub tracks: Vec<Track>,
    pub collections: Vec<HomePlaylistItem>,
}

/// Parses a `FEmusic_home`, `FEmusic_charts`, or `FEmusic_liked_playlists` JSON response into
/// deduplicated tracks and album/playlist collections.
pub fn parse_home_browse_response(body: &str) -> Result<ParsedBrowseHome, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse home /browse JSON: {err}"),
            recoverable: true,
        })?;

    let mut out = ParsedBrowseHome::default();
    let mut seen_tracks = HashSet::new();
    let mut seen_collections = HashSet::new();
    collect_home_nodes(&root, &mut out, &mut seen_tracks, &mut seen_collections);
    Ok(out)
}

#[derive(Clone)]
struct CachedHomeFeed {
    feed: HomeFeed,
    cached_at_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackDto {
    external_id: String,
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: u64,
    artwork_url: Option<String>,
    explicit: bool,
}

impl From<&Track> for TrackDto {
    fn from(t: &Track) -> Self {
        Self {
            external_id: t.id.external_id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            duration_ms: t.duration_ms,
            artwork_url: t.artwork_url.clone(),
            explicit: t.explicit,
        }
    }
}

impl From<TrackDto> for Track {
    fn from(d: TrackDto) -> Self {
        Self {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: d.external_id,
            },
            title: d.title,
            artist: d.artist,
            album: d.album,
            duration_ms: d.duration_ms,
            artwork_url: d.artwork_url,
            explicit: d.explicit,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct HomePlaylistItemDto {
    browse_id: String,
    playlist_id: Option<String>,
    title: String,
    subtitle: String,
    artwork_url: Option<String>,
    is_album: bool,
}

impl From<&HomePlaylistItem> for HomePlaylistItemDto {
    fn from(item: &HomePlaylistItem) -> Self {
        Self {
            browse_id: item.browse_id.clone(),
            playlist_id: item.playlist_id.clone(),
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            artwork_url: item.artwork_url.clone(),
            is_album: item.is_album,
        }
    }
}

impl From<HomePlaylistItemDto> for HomePlaylistItem {
    fn from(d: HomePlaylistItemDto) -> Self {
        Self {
            browse_id: d.browse_id,
            playlist_id: d.playlist_id,
            title: d.title,
            subtitle: d.subtitle,
            artwork_url: d.artwork_url,
            is_album: d.is_album,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct HomeFeedDto {
    country_code: String,
    personalized: bool,
    based_on_seed_title: Option<String>,
    based_on_tracks: Vec<TrackDto>,
    trending_tracks: Vec<TrackDto>,
    recommended_collections: Vec<HomePlaylistItemDto>,
    user_playlists: Vec<HomePlaylistItemDto>,
}

impl From<&HomeFeed> for HomeFeedDto {
    fn from(feed: &HomeFeed) -> Self {
        Self {
            country_code: feed.country_code.clone(),
            personalized: feed.personalized,
            based_on_seed_title: feed.based_on_seed_title.clone(),
            based_on_tracks: feed.based_on_tracks.iter().map(TrackDto::from).collect(),
            trending_tracks: feed.trending_tracks.iter().map(TrackDto::from).collect(),
            recommended_collections: feed
                .recommended_collections
                .iter()
                .map(HomePlaylistItemDto::from)
                .collect(),
            user_playlists: feed
                .user_playlists
                .iter()
                .map(HomePlaylistItemDto::from)
                .collect(),
        }
    }
}

impl From<HomeFeedDto> for HomeFeed {
    fn from(dto: HomeFeedDto) -> Self {
        Self {
            country_code: dto.country_code,
            personalized: dto.personalized,
            based_on_seed_title: dto.based_on_seed_title,
            based_on_tracks: dto.based_on_tracks.into_iter().map(Track::from).collect(),
            trending_tracks: dto.trending_tracks.into_iter().map(Track::from).collect(),
            recommended_collections: dto
                .recommended_collections
                .into_iter()
                .map(HomePlaylistItem::from)
                .collect(),
            user_playlists: dto
                .user_playlists
                .into_iter()
                .map(HomePlaylistItem::from)
                .collect(),
        }
    }
}

/// Resolves YouTube Music Home sections (`Basado en lo que escuchas`, `Top del país`,
/// `Álbumes y Playlists recomendadas`, and optional signed-in `user_playlists`) with
/// in-memory + SQLite caching and silent offline degradation.
pub struct HomeFeedResolver {
    http: Arc<dyn HttpClient>,
    audio_source: Arc<dyn AudioSourceProvider>,
    store: Option<Arc<dyn MetadataSyncProvider>>,
    base_url: String,
    clock: Arc<dyn Clock>,
    memory_ttl_ms: u64,
    sqlite_ttl_ms: u64,
    timeout_ms: u64,
    cache: Mutex<HashMap<String, CachedHomeFeed>>,
}

impl HomeFeedResolver {
    pub fn new(
        http: Arc<dyn HttpClient>,
        audio_source: Arc<dyn AudioSourceProvider>,
        store: Option<Arc<dyn MetadataSyncProvider>>,
    ) -> Self {
        Self {
            http,
            audio_source,
            store,
            base_url: YOUTUBE_MUSIC_BASE_URL.to_string(),
            clock: Arc::new(SystemClock {}),
            memory_ttl_ms: DEFAULT_HOME_MEMORY_TTL_MS,
            sqlite_ttl_ms: DEFAULT_HOME_SQLITE_TTL_MS,
            timeout_ms: DEFAULT_HOME_TIMEOUT_MS,
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn with_memory_ttl_ms(mut self, ttl_ms: u64) -> Self {
        self.memory_ttl_ms = ttl_ms;
        self
    }

    /// Clears all in-memory cached Home feeds (e.g. immediately after login or logout).
    pub fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            guard.clear();
        }
    }

    /// Fetches Home recommendations with silent network-error handling so Home never
    /// blocks `Recently Played` when offline or partially degraded.
    pub fn fetch_home_feed(
        &self,
        country_code: Option<&str>,
        seed_track: Option<&Track>,
        auth: Option<&YouTubeAuthSession>,
        force_refresh: bool,
    ) -> HomeFeed {
        let gl = normalize_country_code(country_code);
        let personalized = auth.is_some();
        let seed_id = seed_track.map(|t| t.id.external_id.trim()).unwrap_or("");
        let cache_key = format!("home:v1:{gl}:{personalized}:{seed_id}");
        let now_ms = self.clock.now_epoch_ms();

        if !force_refresh {
            if let Some(cached) = self.read_memory_cache(&cache_key, now_ms) {
                return cached;
            }
        }

        // 1. Based on what you listen to (prioritizing ATV studio tracks).
        let (mut based_on_tracks, mut based_on_seed_title) = match seed_track {
            Some(seed) => {
                let tracks = self.fetch_based_on_tracks(seed, auth, now_ms);
                let label = if !seed.artist.trim().is_empty() {
                    Some(seed.artist.trim().to_string())
                } else {
                    Some(seed.title.trim().to_string())
                };
                (tracks, label)
            }
            None => (Vec::new(), None),
        };

        // 2. Home browse (albums, playlists, and Quick Picks when no seed history yet).
        let home_parsed = self
            .browse_home_endpoint(HOME_BROWSE_ID, &gl, auth, now_ms)
            .unwrap_or_default();

        if based_on_tracks.is_empty() && !home_parsed.tracks.is_empty() {
            based_on_tracks = home_parsed
                .tracks
                .iter()
                .take(MAX_BASED_ON_TRACKS)
                .cloned()
                .collect();
            if personalized {
                based_on_seed_title = Some("Tu actividad en YouTube Music".to_string());
            }
        }

        let mut recommended_collections: Vec<HomePlaylistItem> = home_parsed
            .collections
            .into_iter()
            .take(MAX_RECOMMENDED_COLLECTIONS)
            .collect();

        // 3. Regional top / trending tracks via FEmusic_charts (with search fallback).
        let charts_parsed = self
            .browse_home_endpoint(CHARTS_BROWSE_ID, &gl, auth, now_ms)
            .unwrap_or_default();

        let mut trending_tracks: Vec<Track> = charts_parsed
            .tracks
            .into_iter()
            .take(MAX_TRENDING_TRACKS)
            .collect();

        if recommended_collections.is_empty() && !charts_parsed.collections.is_empty() {
            recommended_collections = charts_parsed
                .collections
                .into_iter()
                .take(MAX_RECOMMENDED_COLLECTIONS)
                .collect();
        }

        if trending_tracks.is_empty() {
            trending_tracks = self.fallback_trending_search(&gl);
        }

        // 4. Signed-in user's YouTube Music playlists (when cookies with SAPISID are active).
        let user_playlists = if auth.is_some() {
            self.browse_home_endpoint(LIKED_PLAYLISTS_BROWSE_ID, &gl, auth, now_ms)
                .map(|parsed| {
                    parsed
                        .collections
                        .into_iter()
                        .filter(|c| !c.is_album)
                        .take(MAX_USER_PLAYLISTS)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let feed = HomeFeed {
            country_code: gl,
            personalized,
            based_on_seed_title,
            based_on_tracks,
            trending_tracks,
            recommended_collections,
            user_playlists,
        };

        let has_any_content = !feed.based_on_tracks.is_empty()
            || !feed.trending_tracks.is_empty()
            || !feed.recommended_collections.is_empty()
            || !feed.user_playlists.is_empty();

        if has_any_content {
            self.write_memory_cache(&cache_key, feed.clone(), now_ms);
            self.write_sqlite_cache(&cache_key, &feed, now_ms);
            return feed;
        }

        // Network completely unavailable -> return last cached SQLite feed if still valid.
        if let Some(offline_cached) = self.read_sqlite_cache(&cache_key, now_ms) {
            return offline_cached;
        }

        feed
    }

    fn browse_home_endpoint(
        &self,
        browse_id: &str,
        country_code: &str,
        auth: Option<&YouTubeAuthSession>,
        now_ms: u64,
    ) -> Option<ParsedBrowseHome> {
        let payload = build_home_browse_payload(browse_id, country_code);
        let mut req = build_innertube_request(
            &self.base_url,
            INNERTUBE_BROWSE_PATH,
            InnerTubeClient::WebRemix,
            payload,
        )
        .with_timeouts(self.timeout_ms, self.timeout_ms);

        if let Some(session) = auth {
            session.apply_headers(&mut req, YOUTUBE_MUSIC_ORIGIN, now_ms / 1_000);
        }

        let resp = self.http.send(&req).ok()?;
        if !(200..300).contains(&resp.status) {
            return None;
        }
        parse_home_browse_response(&resp.body).ok()
    }

    fn fetch_based_on_tracks(
        &self,
        seed: &Track,
        auth: Option<&YouTubeAuthSession>,
        now_ms: u64,
    ) -> Vec<Track> {
        let seed_key = canonical_track_key(seed);
        let seed_id = seed.id.external_id.trim();

        // Primary path: YouTube Music RDAMVM radio mix (already ATV-prioritized in radio.rs).
        if !seed_id.is_empty() {
            let payload = build_music_next_payload(seed_id, None);
            let mut req = build_music_next_request(&self.base_url, payload, None, None)
                .with_timeouts(self.timeout_ms, self.timeout_ms);
            if let Some(session) = auth {
                session.apply_headers(&mut req, YOUTUBE_MUSIC_ORIGIN, now_ms / 1_000);
            }
            if let Ok(resp) = self.http.send(&req) {
                if (200..300).contains(&resp.status) {
                    if let Ok(candidates) = parse_music_next_candidates(&resp.body) {
                        let filtered: Vec<Track> = candidates
                            .into_iter()
                            .map(|c| c.track)
                            .filter(|t| {
                                t.id.external_id != seed_id && canonical_track_key(t) != seed_key
                            })
                            .take(MAX_BASED_ON_TRACKS)
                            .collect();
                        if !filtered.is_empty() {
                            return filtered;
                        }
                    }
                }
            }
        }

        // Fallback: YouTube Music Songs search (ATV-prioritized) for the seed artist.
        let query = if !seed.artist.trim().is_empty() {
            seed.artist.trim().to_string()
        } else {
            seed.title.trim().to_string()
        };
        if query.is_empty() {
            return Vec::new();
        }
        let search_resolver = MusicSearchResolver::with_base_url(
            Arc::clone(&self.http),
            Arc::clone(&self.audio_source),
            self.base_url.clone(),
        );

        search_resolver
            .search_music(&query, MusicSearchFilter::Songs)
            .map(|res| {
                res.songs
                    .into_iter()
                    .filter(|t| t.id.external_id != seed_id && canonical_track_key(t) != seed_key)
                    .take(MAX_BASED_ON_TRACKS)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn fallback_trending_search(&self, country_code: &str) -> Vec<Track> {
        let country_label = match country_code {
            "PE" => "Peru",
            "MX" => "Mexico",
            "CO" => "Colombia",
            "AR" => "Argentina",
            "CL" => "Chile",
            "ES" => "Espana",
            "US" => "USA",
            other => other,
        };
        let query = format!("Top {country_label} hits");
        let search_resolver = MusicSearchResolver::with_base_url(
            Arc::clone(&self.http),
            Arc::clone(&self.audio_source),
            self.base_url.clone(),
        );

        search_resolver
            .search_music(&query, MusicSearchFilter::Songs)
            .map(|res| res.songs.into_iter().take(MAX_TRENDING_TRACKS).collect())
            .unwrap_or_default()
    }

    fn read_memory_cache(&self, key: &str, now_ms: u64) -> Option<HomeFeed> {
        let guard = self.cache.lock().ok()?;
        let entry = guard.get(key)?;
        if now_ms.saturating_sub(entry.cached_at_ms) < self.memory_ttl_ms {
            Some(entry.feed.clone())
        } else {
            None
        }
    }

    fn write_memory_cache(&self, key: &str, feed: HomeFeed, now_ms: u64) {
        if let Ok(mut guard) = self.cache.lock() {
            if guard.len() >= MAX_HOME_MEMORY_ENTRIES && !guard.contains_key(key) {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.cached_at_ms)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(
                key.to_string(),
                CachedHomeFeed {
                    feed,
                    cached_at_ms: now_ms,
                },
            );
        }
    }

    fn read_sqlite_cache(&self, key: &str, now_ms: u64) -> Option<HomeFeed> {
        let store = self.store.as_ref()?;
        let json = store.load_home_feed_cache(key, now_ms).ok()??;
        serde_json::from_str::<HomeFeedDto>(&json)
            .ok()
            .map(HomeFeed::from)
    }

    fn write_sqlite_cache(&self, key: &str, feed: &HomeFeed, now_ms: u64) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        if let Ok(json) = serde_json::to_string(&HomeFeedDto::from(feed)) {
            let _ = store.save_home_feed_cache(key, &json, now_ms, self.sqlite_ttl_ms);
        }
    }
}

fn collect_home_nodes(
    node: &Value,
    out: &mut ParsedBrowseHome,
    seen_tracks: &mut HashSet<String>,
    seen_collections: &mut HashSet<String>,
) {
    match node {
        Value::Object(map) => {
            if let Some(responsive) = map
                .get("musicResponsiveListItemRenderer")
                .and_then(Value::as_object)
            {
                if let Some(track) = parse_responsive_home_track(responsive) {
                    if seen_tracks.insert(track.id.external_id.clone()) {
                        out.tracks.push(track);
                    }
                }
            }
            if let Some(two_row) = map.get("musicTwoRowItemRenderer") {
                parse_two_row_home_item(two_row, out, seen_tracks, seen_collections);
            }
            for (k, v) in map {
                if k == "musicResponsiveListItemRenderer" || k == "musicTwoRowItemRenderer" {
                    continue;
                }
                collect_home_nodes(v, out, seen_tracks, seen_collections);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_home_nodes(item, out, seen_tracks, seen_collections);
            }
        }
        _ => {}
    }
}

fn parse_two_row_home_item(
    renderer: &Value,
    out: &mut ParsedBrowseHome,
    seen_tracks: &mut HashSet<String>,
    seen_collections: &mut HashSet<String>,
) {
    let title = renderer
        .get("title")
        .and_then(extract_text)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if title.is_empty() {
        return;
    }

    let subtitle = renderer
        .get("subtitle")
        .and_then(extract_text)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let artwork_url = renderer
        .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail")
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    // 1. Direct track / video card.
    if let Some(video_id) = renderer.as_object().and_then(extract_music_item_video_id) {
        if seen_tracks.insert(video_id.clone()) {
            let artist = extract_artist_from_subtitle(&subtitle);
            out.tracks.push(Track {
                id: TrackId {
                    provider: ProviderId::YouTube,
                    external_id: video_id,
                },
                title,
                artist,
                album: None,
                duration_ms: 0,
                artwork_url,
                explicit: false,
            });
        }
        return;
    }

    // 2. Album or Playlist card via browseEndpoint.
    let browse_id = renderer
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .or_else(|| {
            renderer
                .pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId")
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .unwrap_or("");

    let playlist_id = renderer
        .pointer("/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchPlaylistEndpoint/playlistId")
        .and_then(Value::as_str)
        .or_else(|| {
            renderer
                .pointer("/navigationEndpoint/watchPlaylistEndpoint/playlistId")
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let effective_browse_id = if !browse_id.is_empty() {
        browse_id.to_string()
    } else if let Some(ref pid) = playlist_id {
        if pid.starts_with("VL") {
            pid.clone()
        } else {
            format!("VL{pid}")
        }
    } else {
        return;
    };

    let page_type = renderer
        .pointer(
            "/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType",
        )
        .and_then(Value::as_str)
        .unwrap_or("");

    let is_album = effective_browse_id.starts_with("MPREb_")
        || effective_browse_id.starts_with("OLAK")
        || page_type == "MUSIC_PAGE_TYPE_ALBUM";
    let is_playlist = effective_browse_id.starts_with("VL")
        || effective_browse_id.starts_with("PL")
        || effective_browse_id.starts_with("RDCLAK")
        || effective_browse_id == "LM"
        || page_type == "MUSIC_PAGE_TYPE_PLAYLIST";

    if !is_album && !is_playlist {
        return;
    }

    if seen_collections.insert(effective_browse_id.clone()) {
        out.collections.push(HomePlaylistItem {
            browse_id: effective_browse_id,
            playlist_id,
            title,
            subtitle,
            artwork_url,
            is_album,
        });
    }
}

fn parse_responsive_home_track(renderer: &serde_json::Map<String, Value>) -> Option<Track> {
    let video_id = extract_music_item_video_id(renderer)?;
    let flex_cols = renderer
        .get("flexColumns")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let title = flex_column_text(flex_cols, 0)?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let col1_text = flex_column_text(flex_cols, 1).unwrap_or_default();
    let col2_text = flex_column_text(flex_cols, 2).unwrap_or_default();
    let artwork_url = renderer
        .get("thumbnail")
        .and_then(|t| t.pointer("/musicThumbnailRenderer/thumbnail"))
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    Some(build_track_from_responsive(
        renderer,
        flex_cols,
        video_id,
        title,
        &col1_text,
        &col2_text,
        artwork_url,
        true,
    ))
}

fn extract_artist_from_subtitle(subtitle: &str) -> String {
    let trimmed = subtitle.trim();
    if trimmed.is_empty() {
        return "YouTube Music".to_string();
    }
    for part in trimmed.split('•').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        if part.is_empty()
            || matches!(
                lower.as_str(),
                "song" | "canción" | "cancion" | "video" | "single" | "sencillo" | "ep" | "album"
            )
        {
            continue;
        }
        return part.to_string();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::domain::{SearchResult, StreamSource};
    use crate::providers::http::{HttpRequest, HttpResponse};
    use crate::storage::SqliteMetadataStore;

    struct FixedClock(u64);
    impl Clock for FixedClock {
        fn now_epoch_ms(&self) -> u64 {
            self.0
        }
    }

    struct StubAudioSource;
    impl AudioSourceProvider for StubAudioSource {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }
        fn search(&self, _query: &str) -> Result<SearchResult, PlaybackError> {
            Ok(SearchResult {
                tracks: Vec::new(),
                artists: Vec::new(),
                albums: Vec::new(),
            })
        }
        fn resolve_stream(&self, _track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            Err(PlaybackError::NetworkUnavailable {
                detail: "stub".to_string(),
                recoverable: true,
            })
        }
    }

    type HttpHandler =
        Box<dyn Fn(&HttpRequest) -> Result<HttpResponse, PlaybackError> + Send + Sync>;

    struct RecordingHttp {
        handler: HttpHandler,
        calls: AtomicUsize,
        seen_auth_headers: Mutex<Vec<bool>>,
    }

    impl RecordingHttp {
        fn new<F>(f: F) -> Self
        where
            F: Fn(&HttpRequest) -> Result<HttpResponse, PlaybackError> + Send + Sync + 'static,
        {
            Self {
                handler: Box::new(f),
                calls: AtomicUsize::new(0),
                seen_auth_headers: Mutex::new(Vec::new()),
            }
        }
    }

    impl HttpClient for RecordingHttp {
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.send(request)
        }

        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let has_sapisidhash = request.headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("authorization") && v.starts_with("SAPISIDHASH ")
            });
            if let Ok(mut guard) = self.seen_auth_headers.lock() {
                guard.push(has_sapisidhash);
            }
            (self.handler)(request)
        }
    }

    fn seed_track() -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "seed1111111".to_string(),
            },
            title: "Seed Song".to_string(),
            artist: "Soda Stereo".to_string(),
            album: Some("Signos".to_string()),
            duration_ms: 210_000,
            artwork_url: None,
            explicit: false,
        }
    }

    #[test]
    fn normalize_country_code_defaults_to_pe() {
        assert_eq!(normalize_country_code(None), "PE");
        assert_eq!(normalize_country_code(Some("")), "PE");
        assert_eq!(normalize_country_code(Some("peru")), "PE");
        assert_eq!(normalize_country_code(Some("mx")), "MX");
        assert_eq!(normalize_country_code(Some(" PE ")), "PE");
    }

    #[test]
    fn fetch_home_feed_prioritizes_atv_and_parses_charts_home_and_user_playlists() {
        let radio_json = json!({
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
                                                                "videoId": "omv_1234567",
                                                                "title": {"runs": [{"text": "Video Cut"}]},
                                                                "longBylineText": {"runs": [{"text": "Artist A"}]},
                                                                "lengthText": {"runs": [{"text": "3:20"}]},
                                                                "navigationEndpoint": {
                                                                    "watchEndpoint": {
                                                                        "videoId": "omv_1234567",
                                                                        "watchEndpointMusicSupportedConfigs": {
                                                                            "watchEndpointMusicConfig": {
                                                                                "musicVideoType": "MUSIC_VIDEO_TYPE_OMV"
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "atv_7654321",
                                                                "title": {"runs": [{"text": "Studio Track"}]},
                                                                "longBylineText": {"runs": [{"text": "Artist B"}]},
                                                                "lengthText": {"runs": [{"text": "3:45"}]},
                                                                "navigationEndpoint": {
                                                                    "watchEndpoint": {
                                                                        "videoId": "atv_7654321",
                                                                        "watchEndpointMusicSupportedConfigs": {
                                                                            "watchEndpointMusicConfig": {
                                                                                "musicVideoType": "MUSIC_VIDEO_TYPE_ATV"
                                                                            }
                                                                        }
                                                                    }
                                                                }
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
        })
        .to_string();

        let home_json = json!({
            "contents": {
                "musicTwoRowItemRenderer": {
                    "title": {"runs": [{"text": "Mix Latino"}]},
                    "subtitle": {"runs": [{"text": "Playlist · YouTube Music"}]},
                    "navigationEndpoint": {
                        "browseEndpoint": {
                            "browseId": "VLRDCLAK5uy_latin",
                            "browseEndpointContextSupportedConfigs": {
                                "browseEndpointContextMusicConfig": {
                                    "pageType": "MUSIC_PAGE_TYPE_PLAYLIST"
                                }
                            }
                        }
                    },
                    "thumbnailRenderer": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {
                                "thumbnails": [{"url": "https://lh3.googleusercontent.com/mix=w120-h120", "width": 120, "height": 120}]
                            }
                        }
                    }
                }
            }
        })
        .to_string();

        let charts_json = json!({
            "contents": {
                "musicTwoRowItemRenderer": {
                    "title": {"runs": [{"text": "Top Peru Song"}]},
                    "subtitle": {"runs": [{"text": "Canción • Artista PE"}]},
                    "navigationEndpoint": {
                        "watchEndpoint": {"videoId": "trend_pe_01"}
                    },
                    "thumbnailRenderer": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {
                                "thumbnails": [{"url": "https://lh3.googleusercontent.com/pe=w226-h226", "width": 226, "height": 226}]
                            }
                        }
                    }
                }
            }
        })
        .to_string();

        let liked_playlists_json = json!({
            "contents": {
                "musicTwoRowItemRenderer": {
                    "title": {"runs": [{"text": "Mis Favoritas YTM"}]},
                    "subtitle": {"runs": [{"text": "Tu playlist · 42 canciones"}]},
                    "navigationEndpoint": {
                        "browseEndpoint": {
                            "browseId": "VLPL_user_123",
                            "browseEndpointContextSupportedConfigs": {
                                "browseEndpointContextMusicConfig": {
                                    "pageType": "MUSIC_PAGE_TYPE_PLAYLIST"
                                }
                            }
                        }
                    }
                }
            }
        })
        .to_string();

        let http = Arc::new(RecordingHttp::new(move |req| {
            let body = req.body.as_deref().unwrap_or("");
            if req.url.contains("/youtubei/v1/next") {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: radio_json.clone(),
                })
            } else if body.contains(CHARTS_BROWSE_ID) {
                assert!(body.contains("\"gl\":\"PE\""));
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: charts_json.clone(),
                })
            } else if body.contains(LIKED_PLAYLISTS_BROWSE_ID) {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: liked_playlists_json.clone(),
                })
            } else {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: home_json.clone(),
                })
            }
        }));

        let store = Arc::new(SqliteMetadataStore::open_in_memory().expect("sqlite"));
        let resolver = HomeFeedResolver::new(
            Arc::clone(&http) as Arc<dyn HttpClient>,
            Arc::new(StubAudioSource),
            Some(Arc::clone(&store) as Arc<dyn MetadataSyncProvider>),
        )
        .with_clock(Arc::new(FixedClock(1_700_000_000_000)));

        let auth = YouTubeAuthSession::parse("__Secure-3PAPISID=sap_live; SID=sid_live")
            .expect("valid auth");
        let seed = seed_track();

        let feed = resolver.fetch_home_feed(None, Some(&seed), Some(&auth), false);
        assert_eq!(feed.country_code, "PE");
        assert!(feed.personalized);
        assert_eq!(feed.based_on_seed_title.as_deref(), Some("Soda Stereo"));
        assert_eq!(feed.based_on_tracks.len(), 2);
        // ATV studio track must come before OMV!
        assert_eq!(feed.based_on_tracks[0].id.external_id, "atv_7654321");
        assert_eq!(feed.trending_tracks.len(), 1);
        assert_eq!(feed.trending_tracks[0].id.external_id, "trend_pe_01");
        assert_eq!(feed.recommended_collections.len(), 1);
        assert_eq!(
            feed.recommended_collections[0].browse_id,
            "VLRDCLAK5uy_latin"
        );
        assert_eq!(feed.user_playlists.len(), 1);
        assert_eq!(feed.user_playlists[0].browse_id, "VLPL_user_123");

        // All authenticated requests must have carried SAPISIDHASH.
        let auth_flags = http.seen_auth_headers.lock().expect("lock");
        assert!(!auth_flags.is_empty());
        assert!(auth_flags.iter().all(|&has| has));
        drop(auth_flags);

        // Second call within TTL hits memory cache (0 new HTTP calls).
        let calls_before = http.calls.load(Ordering::SeqCst);
        let cached = resolver.fetch_home_feed(None, Some(&seed), Some(&auth), false);
        assert_eq!(cached, feed);
        assert_eq!(http.calls.load(Ordering::SeqCst), calls_before);

        // Offline resolver sharing the same SQLite store falls back cleanly to SQLite cache.
        let offline_http = Arc::new(RecordingHttp::new(|_| {
            Err(PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            })
        }));
        let offline_resolver =
            HomeFeedResolver::new(offline_http, Arc::new(StubAudioSource), Some(store))
                .with_clock(Arc::new(FixedClock(1_700_000_100_000)));
        let offline_feed = offline_resolver.fetch_home_feed(None, Some(&seed), Some(&auth), false);
        assert_eq!(offline_feed.trending_tracks.len(), 1);
        assert_eq!(
            offline_feed.based_on_tracks[0].id.external_id,
            "atv_7654321"
        );
    }
}
