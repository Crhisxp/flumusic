use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::domain::{ArtistAlbum, ArtistDetail, PlaybackError, ProviderId, Track, TrackId};
use crate::providers::artwork::upgrade_square_artwork_url;
use crate::providers::http::{HttpClient, HttpResponse};
use crate::providers::playlist_import::INNERTUBE_BROWSE_PATH;

use super::innertube::{
    build_innertube_request, extract_text, parse_duration_text_ms, InnerTubeClient,
    INNERTUBE_SEARCH_PATH,
};
use super::radio::{canonical_track_key, is_blocked_combined_title, YOUTUBE_MUSIC_BASE_URL};
use super::resilience::rate_limited_error;
use super::AudioSourceProvider;

/// InnerTube YouTube Music search `params` filter targeting artist channels.
pub const ARTIST_SEARCH_PARAMS: &str = "EgWKAQIgAWoKEAkQChADEAUQBA%3D%3D";

/// Short connect/read timeout (4 seconds) for artist detail InnerTube requests.
pub const DEFAULT_ARTIST_TIMEOUT_MS: u64 = 4_000;

/// Builds an InnerTube `WEB_REMIX` `/search` JSON payload filtered for artists.
pub fn build_artist_search_payload(artist_name: &str) -> String {
    let client = InnerTubeClient::WebRemix;
    json!({
        "query": artist_name.trim(),
        "params": ARTIST_SEARCH_PARAMS,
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

/// Builds an InnerTube `WEB_REMIX` `/browse` JSON payload for an artist channel (`UC...`).
pub fn build_artist_browse_payload(browse_id: &str) -> String {
    let client = InnerTubeClient::WebRemix;
    json!({
        "browseId": browse_id.trim(),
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

/// Extracts the first artist `browseId` starting with `"UC"` from a YouTube Music `/search` response.
pub fn parse_artist_search_browse_id(body: &str) -> Option<String> {
    let root: Value = serde_json::from_str(body).ok()?;
    find_artist_browse_id_in_value(&root)
}

/// Parses a YouTube Music InnerTube `/browse` JSON response into [`ArtistDetail`].
pub fn parse_artist_browse_response(
    body: &str,
    fallback_name: &str,
    browse_id: Option<&str>,
) -> Result<ArtistDetail, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse artist /browse JSON: {err}"),
            recoverable: true,
        })?;

    let mut header = ArtistHeaderInfo::default();
    if let Some(header_val) = root.get("header") {
        extract_header_from_value(header_val, &mut header);
    }
    if header.name.is_none() && header.avatar_url.is_none() && header.banner_url.is_none() {
        extract_header_from_value(&root, &mut header);
    }
    if header.avatar_url.is_none() {
        header.avatar_url = extract_microformat_avatar(&root);
    }

    let resolved_name = header
        .name
        .filter(|n| !n.is_empty())
        .or_else(|| {
            let trimmed = fallback_name.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let normalized_browse_id = browse_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string);

    let mut top_tracks = Vec::new();
    let mut seen_track_ids = HashSet::new();
    let mut albums = Vec::new();
    let mut seen_album_ids = HashSet::new();
    let mut videos = Vec::new();
    let mut seen_video_ids = HashSet::new();

    collect_artist_sections(
        &root,
        &resolved_name,
        &mut top_tracks,
        &mut seen_track_ids,
        &mut albums,
        &mut seen_album_ids,
        &mut videos,
        &mut seen_video_ids,
    );

    Ok(ArtistDetail {
        name: resolved_name,
        browse_id: normalized_browse_id,
        avatar_url: header.avatar_url,
        banner_url: header.banner_url,
        top_tracks,
        albums,
        videos,
    })
}

/// Resolves artist detail metadata, top tracks, albums/singles, and videos via InnerTube `browse`,
/// with clean fallback to [`AudioSourceProvider::search`] when `browse` is unavailable or yields no tracks.
pub struct ArtistDetailResolver {
    http: Arc<dyn HttpClient>,
    audio_source: Arc<dyn AudioSourceProvider>,
    music_base_url: String,
}

impl ArtistDetailResolver {
    /// Creates an [`ArtistDetailResolver`] targeting [`YOUTUBE_MUSIC_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>, audio_source: Arc<dyn AudioSourceProvider>) -> Self {
        Self::with_base_url(http, audio_source, YOUTUBE_MUSIC_BASE_URL)
    }

    /// Creates an [`ArtistDetailResolver`] targeting a custom `music_base_url`.
    pub fn with_base_url(
        http: Arc<dyn HttpClient>,
        audio_source: Arc<dyn AudioSourceProvider>,
        music_base_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            audio_source,
            music_base_url: music_base_url.into().trim_end_matches('/').to_string(),
        }
    }

    /// Fetches artist details for `artist_name` / optional `browse_id`.
    pub fn fetch_artist_detail(
        &self,
        artist_name: &str,
        browse_id: Option<&str>,
    ) -> Result<ArtistDetail, PlaybackError> {
        let trimmed_name = artist_name.trim();
        let provided_browse_id = browse_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToString::to_string);

        if trimmed_name.is_empty() && provided_browse_id.is_none() {
            return Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: "artist_name or browse_id must not be empty".to_string(),
                recoverable: true,
            });
        }

        let resolved_browse_id = match provided_browse_id {
            Some(id) => Some(id),
            None => self.resolve_artist_browse_id(trimmed_name),
        };

        if let Some(ref bid) = resolved_browse_id {
            match self.fetch_artist_browse(bid, trimmed_name) {
                Ok(mut detail) => {
                    if detail.top_tracks.is_empty() && !trimmed_name.is_empty() {
                        match self.fallback_top_tracks(trimmed_name) {
                            Ok(tracks) => {
                                detail.top_tracks = tracks;
                            }
                            Err(err) => {
                                if !has_any_browse_content(&detail) {
                                    return Err(err);
                                }
                            }
                        }
                    }
                    return Ok(detail);
                }
                Err(browse_err) => {
                    if trimmed_name.is_empty() {
                        return Err(browse_err);
                    }
                }
            }
        }

        let top_tracks = self.fallback_top_tracks(trimmed_name)?;
        Ok(ArtistDetail {
            name: trimmed_name.to_string(),
            browse_id: resolved_browse_id,
            avatar_url: None,
            banner_url: None,
            top_tracks,
            albums: Vec::new(),
            videos: Vec::new(),
        })
    }

    fn resolve_artist_browse_id(&self, artist_name: &str) -> Option<String> {
        if artist_name.is_empty() {
            return None;
        }
        let payload = build_artist_search_payload(artist_name);
        let request = build_innertube_request(
            &self.music_base_url,
            INNERTUBE_SEARCH_PATH,
            InnerTubeClient::WebRemix,
            payload,
        )
        .with_timeouts(DEFAULT_ARTIST_TIMEOUT_MS, DEFAULT_ARTIST_TIMEOUT_MS);

        let response = self.http.send(&request).ok()?;
        if response.status != 200 {
            return None;
        }
        parse_artist_search_browse_id(&response.body)
    }

    fn fetch_artist_browse(
        &self,
        browse_id: &str,
        fallback_name: &str,
    ) -> Result<ArtistDetail, PlaybackError> {
        let payload = build_artist_browse_payload(browse_id);
        let request = build_innertube_request(
            &self.music_base_url,
            INNERTUBE_BROWSE_PATH,
            InnerTubeClient::WebRemix,
            payload,
        )
        .with_timeouts(DEFAULT_ARTIST_TIMEOUT_MS, DEFAULT_ARTIST_TIMEOUT_MS);

        let response = self.http.send(&request)?;
        match response.status {
            429 => Err(rate_limited_error(ProviderId::YouTube, &response)),
            200 => parse_artist_browse_response(&response.body, fallback_name, Some(browse_id)),
            status => Err(browse_http_error(status, &response)),
        }
    }

    fn fallback_top_tracks(&self, artist_name: &str) -> Result<Vec<Track>, PlaybackError> {
        let search_result = self.audio_source.search(artist_name)?;
        let mut seen_ids = HashSet::new();
        let mut seen_keys = HashSet::new();
        let mut tracks = Vec::new();

        for mut track in search_result.tracks {
            let vid = track.id.external_id.trim().to_string();
            if vid.is_empty() || is_blocked_combined_title(&track.title) {
                continue;
            }
            let key = canonical_track_key(&track);
            if !seen_ids.insert(vid) || !seen_keys.insert(key) {
                continue;
            }
            track.artwork_url = track.artwork_url.map(upgrade_if_square);
            tracks.push(track);
        }

        Ok(tracks)
    }
}

pub(crate) fn browse_http_error(status: u16, _response: &HttpResponse) -> PlaybackError {
    if matches!(status, 403 | 404) {
        PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("YouTube Music /browse returned HTTP {status}"),
            recoverable: true,
        }
    } else {
        PlaybackError::NetworkUnavailable {
            detail: format!("YouTube Music /browse returned HTTP {status}"),
            recoverable: true,
        }
    }
}

fn has_any_browse_content(detail: &ArtistDetail) -> bool {
    !detail.top_tracks.is_empty()
        || !detail.albums.is_empty()
        || !detail.videos.is_empty()
        || detail.avatar_url.is_some()
        || detail.banner_url.is_some()
}

fn find_artist_browse_id_in_value(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map.get("musicCardShelfRenderer").and_then(Value::as_object) {
                if let Some(id) = extract_browse_id_from_card_shelf(renderer) {
                    return Some(id);
                }
            }
            if let Some(renderer) = map
                .get("musicResponsiveListItemRenderer")
                .and_then(Value::as_object)
            {
                if let Some(id) = extract_browse_id_from_responsive_item(renderer) {
                    return Some(id);
                }
            }
            if let Some(renderer) = map.get("channelRenderer").and_then(Value::as_object) {
                if let Some(id) = extract_browse_id_from_channel_renderer(renderer) {
                    return Some(id);
                }
            }
            for child in map.values() {
                if let Some(found) = find_artist_browse_id_in_value(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_artist_browse_id_in_value(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_browse_id_from_card_shelf(renderer: &serde_json::Map<String, Value>) -> Option<String> {
    if let Some(id) = renderer
        .get("onTap")
        .and_then(extract_uc_browse_id)
        .or_else(|| {
            renderer
                .get("header")
                .and_then(|h| h.get("musicCardShelfHeaderBasicRenderer"))
                .and_then(|h| h.get("title"))
                .and_then(extract_uc_browse_id_from_runs)
        })
        .or_else(|| {
            renderer
                .get("title")
                .and_then(extract_uc_browse_id_from_runs)
        })
    {
        return Some(id);
    }

    if let Some(contents) = renderer.get("contents") {
        return find_artist_browse_id_in_value(contents);
    }
    None
}

fn extract_browse_id_from_responsive_item(
    renderer: &serde_json::Map<String, Value>,
) -> Option<String> {
    if let Some(id) = renderer
        .get("navigationEndpoint")
        .and_then(extract_uc_browse_id)
    {
        return Some(id);
    }

    let flex_cols = renderer.get("flexColumns").and_then(Value::as_array)?;
    for col in flex_cols {
        if let Some(id) = col
            .get("musicResponsiveListItemFlexColumnRenderer")
            .and_then(|r| r.get("text"))
            .and_then(extract_uc_browse_id_from_runs)
        {
            return Some(id);
        }
    }
    None
}

fn extract_browse_id_from_channel_renderer(
    renderer: &serde_json::Map<String, Value>,
) -> Option<String> {
    renderer
        .get("channelId")
        .and_then(Value::as_str)
        .and_then(normalize_uc_browse_id)
        .or_else(|| {
            renderer
                .get("navigationEndpoint")
                .and_then(extract_uc_browse_id)
        })
}

fn extract_uc_browse_id_from_runs(text_obj: &Value) -> Option<String> {
    let runs = text_obj.get("runs").and_then(Value::as_array)?;
    for run in runs {
        if let Some(id) = run.get("navigationEndpoint").and_then(extract_uc_browse_id) {
            return Some(id);
        }
    }
    None
}

pub(crate) fn extract_uc_browse_id(endpoint: &Value) -> Option<String> {
    endpoint
        .get("browseEndpoint")
        .and_then(|b| b.get("browseId"))
        .and_then(Value::as_str)
        .and_then(normalize_uc_browse_id)
}

pub(crate) fn normalize_uc_browse_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("UC") && trimmed.len() > 2 {
        Some(trimmed.to_string())
    } else {
        None
    }
}

#[derive(Default)]
struct ArtistHeaderInfo {
    name: Option<String>,
    avatar_url: Option<String>,
    banner_url: Option<String>,
}

fn extract_header_from_value(value: &Value, header: &mut ArtistHeaderInfo) {
    match value {
        Value::Object(map) => {
            if let Some(r) = map
                .get("musicImmersiveHeaderRenderer")
                .and_then(Value::as_object)
            {
                apply_immersive_header(r, header);
                return;
            }
            if let Some(r) = map
                .get("musicVisualHeaderRenderer")
                .and_then(Value::as_object)
            {
                apply_visual_header(r, header);
                return;
            }
            if let Some(r) = map.get("c4TabbedHeaderRenderer").and_then(Value::as_object) {
                apply_c4_header(r, header);
                return;
            }
            for (key, child) in map {
                if key == "sectionListRenderer" {
                    continue;
                }
                extract_header_from_value(child, header);
                if header.name.is_some()
                    && (header.avatar_url.is_some() || header.banner_url.is_some())
                {
                    return;
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                extract_header_from_value(item, header);
                if header.name.is_some()
                    && (header.avatar_url.is_some() || header.banner_url.is_some())
                {
                    return;
                }
            }
        }
        _ => {}
    }
}

fn apply_immersive_header(
    renderer: &serde_json::Map<String, Value>,
    header: &mut ArtistHeaderInfo,
) {
    if header.name.is_none() {
        header.name = renderer
            .get("title")
            .and_then(extract_text_or_str)
            .filter(|s| !s.is_empty());
    }
    if header.avatar_url.is_none() {
        header.avatar_url = renderer
            .get("foregroundThumbnail")
            .and_then(extract_thumbnail_url)
            .map(upgrade_if_square);
    }
    if let Some((url, is_square)) = renderer
        .get("thumbnail")
        .and_then(extract_thumbnail_url_with_shape)
    {
        if is_square && header.avatar_url.is_none() {
            header.avatar_url = Some(upgrade_if_square(url));
        } else if header.banner_url.is_none() {
            header.banner_url = Some(url);
        }
    }
}

fn apply_visual_header(renderer: &serde_json::Map<String, Value>, header: &mut ArtistHeaderInfo) {
    if header.name.is_none() {
        header.name = renderer
            .get("title")
            .and_then(extract_text_or_str)
            .filter(|s| !s.is_empty());
    }
    if header.avatar_url.is_none() {
        header.avatar_url = renderer
            .get("foregroundThumbnail")
            .and_then(extract_thumbnail_url)
            .map(upgrade_if_square);
    }
    if let Some((url, is_square)) = renderer
        .get("thumbnail")
        .and_then(extract_thumbnail_url_with_shape)
    {
        if is_square && header.avatar_url.is_none() {
            header.avatar_url = Some(upgrade_if_square(url));
        } else if header.banner_url.is_none() {
            header.banner_url = Some(upgrade_if_square(url));
        }
    }
}

fn apply_c4_header(renderer: &serde_json::Map<String, Value>, header: &mut ArtistHeaderInfo) {
    if header.name.is_none() {
        header.name = renderer
            .get("title")
            .and_then(extract_text_or_str)
            .filter(|s| !s.is_empty());
    }
    if header.avatar_url.is_none() {
        header.avatar_url = renderer
            .get("avatar")
            .and_then(extract_thumbnail_url)
            .map(upgrade_if_square);
    }
    if header.banner_url.is_none() {
        header.banner_url = renderer
            .get("banner")
            .or_else(|| renderer.get("mobileBanner"))
            .or_else(|| renderer.get("tvBanner"))
            .and_then(extract_thumbnail_url)
            .map(upgrade_if_square);
    }
}

fn extract_microformat_avatar(root: &Value) -> Option<String> {
    root.pointer("/microformat/microformatDataRenderer/thumbnail")
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square)
}

#[allow(clippy::too_many_arguments)]
fn collect_artist_sections(
    value: &Value,
    artist_name: &str,
    top_tracks: &mut Vec<Track>,
    seen_track_ids: &mut HashSet<String>,
    albums: &mut Vec<ArtistAlbum>,
    seen_album_ids: &mut HashSet<String>,
    videos: &mut Vec<Track>,
    seen_video_ids: &mut HashSet<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicShelfRenderer").and_then(Value::as_object) {
                parse_music_shelf(shelf, artist_name, top_tracks, seen_track_ids);
            }
            if let Some(carousel) = map
                .get("musicCarouselShelfRenderer")
                .and_then(Value::as_object)
            {
                parse_music_carousel_shelf(
                    carousel,
                    artist_name,
                    albums,
                    seen_album_ids,
                    videos,
                    seen_video_ids,
                );
            }
            if let Some(video_renderer) = map.get("videoRenderer").and_then(Value::as_object) {
                if let Some(video) = parse_video_renderer_with_artist(video_renderer, artist_name) {
                    push_unique_track(video, videos, seen_video_ids);
                }
            }
            for (key, child) in map {
                if matches!(
                    key.as_str(),
                    "musicShelfRenderer" | "musicCarouselShelfRenderer" | "videoRenderer"
                ) {
                    continue;
                }
                collect_artist_sections(
                    child,
                    artist_name,
                    top_tracks,
                    seen_track_ids,
                    albums,
                    seen_album_ids,
                    videos,
                    seen_video_ids,
                );
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_artist_sections(
                    item,
                    artist_name,
                    top_tracks,
                    seen_track_ids,
                    albums,
                    seen_album_ids,
                    videos,
                    seen_video_ids,
                );
            }
        }
        _ => {}
    }
}

fn parse_music_shelf(
    shelf: &serde_json::Map<String, Value>,
    artist_name: &str,
    top_tracks: &mut Vec<Track>,
    seen_track_ids: &mut HashSet<String>,
) {
    let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
        return;
    };
    for item in contents {
        if let Some(renderer) = item
            .get("musicResponsiveListItemRenderer")
            .and_then(Value::as_object)
        {
            if let Some(track) = parse_responsive_track(renderer, artist_name) {
                push_unique_track(track, top_tracks, seen_track_ids);
            }
        }
    }
}

fn parse_music_carousel_shelf(
    carousel: &serde_json::Map<String, Value>,
    artist_name: &str,
    albums: &mut Vec<ArtistAlbum>,
    seen_album_ids: &mut HashSet<String>,
    videos: &mut Vec<Track>,
    seen_video_ids: &mut HashSet<String>,
) {
    let section_title = carousel
        .get("header")
        .and_then(|h| h.get("musicCarouselShelfBasicHeaderRenderer"))
        .and_then(|h| h.get("title"))
        .and_then(extract_text)
        .unwrap_or_default();

    let Some(contents) = carousel.get("contents").and_then(Value::as_array) else {
        return;
    };

    if is_related_artists_section(&section_title) {
        return;
    }

    let is_video_section = is_videos_section(&section_title);
    for item in contents {
        if let Some(video_renderer) = item.get("videoRenderer").and_then(Value::as_object) {
            if let Some(video) = parse_video_renderer_with_artist(video_renderer, artist_name) {
                push_unique_track(video, videos, seen_video_ids);
            }
            continue;
        }
        if let Some(two_row) = item
            .get("musicTwoRowItemRenderer")
            .and_then(Value::as_object)
        {
            if is_video_section || has_watch_endpoint(two_row) {
                if let Some(video) = parse_video_from_two_row(two_row, artist_name) {
                    push_unique_track(video, videos, seen_video_ids);
                }
                continue;
            }
            if let Some(album) = parse_album_from_two_row(two_row, &section_title) {
                if seen_album_ids.insert(album.id.clone()) {
                    albums.push(album);
                }
            }
        }
    }
}

fn parse_responsive_track(
    renderer: &serde_json::Map<String, Value>,
    fallback_artist: &str,
) -> Option<Track> {
    let external_id = extract_music_item_video_id(renderer)?;
    let flex_columns = renderer.get("flexColumns").and_then(Value::as_array)?;

    let title = flex_columns
        .first()
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let col1_text = flex_columns
        .get(1)
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
        .unwrap_or_default();

    let mut artist: Option<String> = None;
    let mut album: Option<String> = None;
    let mut duration_ms = 0u64;

    for segment in col1_text
        .split(" • ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(ms) = parse_duration_text_ms(segment) {
            duration_ms = ms;
        } else if is_stats_segment(segment) {
            continue;
        } else if artist.is_none() {
            artist = Some(segment.to_string());
        } else if album.is_none() {
            album = Some(segment.to_string());
        }
    }

    if album.is_none() {
        if let Some(col2_text) = flex_columns
            .get(2)
            .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
            .and_then(|r| r.get("text"))
            .and_then(extract_text)
        {
            for segment in col2_text
                .split(" • ")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some(ms) = parse_duration_text_ms(segment) {
                    if duration_ms == 0 {
                        duration_ms = ms;
                    }
                } else if !is_stats_segment(segment) && album.is_none() {
                    album = Some(segment.to_string());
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

    let resolved_artist = artist
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| fallback_artist.to_string());

    let artwork_url = renderer
        .get("thumbnail")
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    let explicit = has_explicit_badge(renderer);

    Some(Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id,
        },
        title,
        artist: resolved_artist,
        album,
        duration_ms,
        artwork_url,
        explicit,
    })
}

fn parse_album_from_two_row(
    renderer: &serde_json::Map<String, Value>,
    section_title: &str,
) -> Option<ArtistAlbum> {
    let browse_endpoint = renderer
        .get("navigationEndpoint")
        .and_then(|n| n.get("browseEndpoint"))?;
    let id = browse_endpoint
        .get("browseId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_string();

    if id.starts_with("UC") {
        return None;
    }

    let page_type = browse_endpoint
        .get("browseEndpointContextSupportedConfigs")
        .and_then(|c| c.get("browseEndpointContextMusicConfig"))
        .and_then(|m| m.get("pageType"))
        .and_then(Value::as_str);

    if matches!(
        page_type,
        Some(
            "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" | "MUSIC_PAGE_TYPE_PLAYLIST"
        )
    ) {
        return None;
    }

    let title = renderer
        .get("title")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let subtitle = renderer
        .get("subtitle")
        .and_then(extract_text)
        .unwrap_or_default();

    let year = extract_year_from_subtitle(&subtitle);
    let is_single = indicates_single_or_ep(section_title) || indicates_single_or_ep(&subtitle);

    let artwork_url = renderer
        .get("thumbnailRenderer")
        .or_else(|| renderer.get("thumbnail"))
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    Some(ArtistAlbum {
        id,
        title,
        year,
        artwork_url,
        is_single,
    })
}

fn parse_video_from_two_row(
    renderer: &serde_json::Map<String, Value>,
    fallback_artist: &str,
) -> Option<Track> {
    let external_id = extract_two_row_video_id(renderer)?;
    let title = renderer
        .get("title")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let subtitle = renderer
        .get("subtitle")
        .and_then(extract_text)
        .unwrap_or_default();

    let mut artist: Option<String> = None;
    let mut duration_ms = 0u64;
    for segment in subtitle
        .split(" • ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(ms) = parse_duration_text_ms(segment) {
            duration_ms = ms;
        } else if !is_stats_segment(segment) && artist.is_none() {
            artist = Some(segment.to_string());
        }
    }

    let artwork_url = renderer
        .get("thumbnailRenderer")
        .or_else(|| renderer.get("thumbnail"))
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    Some(Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id,
        },
        title,
        artist: artist.unwrap_or_else(|| fallback_artist.to_string()),
        album: None,
        duration_ms,
        artwork_url,
        explicit: false,
    })
}

fn parse_video_renderer_with_artist(
    renderer: &serde_json::Map<String, Value>,
    fallback_artist: &str,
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

    let artist = renderer
        .get("ownerText")
        .and_then(extract_text)
        .or_else(|| renderer.get("shortBylineText").and_then(extract_text))
        .or_else(|| renderer.get("longBylineText").and_then(extract_text))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| fallback_artist.to_string());

    let duration_ms = renderer
        .get("lengthText")
        .and_then(extract_text)
        .and_then(|s| parse_duration_text_ms(&s))
        .unwrap_or(0);

    let artwork_url = renderer
        .get("thumbnail")
        .and_then(extract_thumbnail_url)
        .map(upgrade_if_square);

    Some(Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id,
        },
        title,
        artist,
        album: None,
        duration_ms,
        artwork_url,
        explicit: has_explicit_badge(renderer),
    })
}

pub(crate) fn extract_music_item_video_id(
    renderer: &serde_json::Map<String, Value>,
) -> Option<String> {
    let direct = renderer
        .get("playlistItemData")
        .and_then(|d| d.get("videoId"))
        .and_then(Value::as_str);
    let overlay = renderer
        .get("overlay")
        .and_then(|o| o.get("musicItemThumbnailOverlayRenderer"))
        .and_then(|o| o.get("content"))
        .and_then(|c| c.get("musicPlayButtonRenderer"))
        .and_then(|b| b.get("playNavigationEndpoint"))
        .and_then(|n| n.get("watchEndpoint"))
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str);
    let nav = renderer
        .get("navigationEndpoint")
        .and_then(|n| n.get("watchEndpoint"))
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str);
    let flex_nav = renderer
        .get("flexColumns")
        .and_then(Value::as_array)
        .and_then(|cols| cols.first())
        .and_then(|c| c.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(|t| t.get("runs"))
        .and_then(Value::as_array)
        .and_then(|runs| runs.first())
        .and_then(|run| run.get("navigationEndpoint"))
        .and_then(|n| n.get("watchEndpoint"))
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str);

    direct
        .or(overlay)
        .or(nav)
        .or(flex_nav)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string)
}

fn extract_two_row_video_id(renderer: &serde_json::Map<String, Value>) -> Option<String> {
    let nav = renderer
        .get("navigationEndpoint")
        .and_then(|n| n.get("watchEndpoint"))
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str);
    let overlay = renderer
        .get("thumbnailOverlay")
        .and_then(|o| o.get("musicItemThumbnailOverlayRenderer"))
        .and_then(|o| o.get("content"))
        .and_then(|c| c.get("musicPlayButtonRenderer"))
        .and_then(|b| b.get("playNavigationEndpoint"))
        .and_then(|n| n.get("watchEndpoint"))
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str);

    nav.or(overlay)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string)
}

fn has_watch_endpoint(renderer: &serde_json::Map<String, Value>) -> bool {
    extract_two_row_video_id(renderer).is_some()
}

pub(crate) fn extract_text_or_str(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| extract_text(value))
}

pub(crate) fn extract_thumbnail_url(value: &Value) -> Option<String> {
    extract_thumbnail_url_with_shape(value).map(|(url, _)| url)
}

fn extract_thumbnail_url_with_shape(value: &Value) -> Option<(String, bool)> {
    let thumbnails = value
        .get("musicThumbnailRenderer")
        .and_then(|m| m.get("thumbnail"))
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
        .or_else(|| value.get("thumbnails").and_then(Value::as_array))?;

    let best = thumbnails.iter().max_by_key(|thumb| {
        let w = thumb.get("width").and_then(Value::as_u64).unwrap_or(0);
        let h = thumb.get("height").and_then(Value::as_u64).unwrap_or(0);
        w.saturating_mul(h)
    })?;
    let url = best
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| !u.is_empty())?
        .to_string();

    let is_square = match (
        best.get("width").and_then(Value::as_u64),
        best.get("height").and_then(Value::as_u64),
    ) {
        (Some(w), Some(h)) if w > 0 && h > 0 => w == h,
        _ => upgrade_square_artwork_url(&url).is_some(),
    };

    Some((url, is_square))
}

pub(crate) fn upgrade_if_square(url: String) -> String {
    upgrade_square_artwork_url(&url).unwrap_or(url)
}

pub(crate) fn has_explicit_badge(renderer: &serde_json::Map<String, Value>) -> bool {
    renderer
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
        })
}

pub(crate) fn is_stats_segment(segment: &str) -> bool {
    let lower = segment.trim().to_ascii_lowercase();
    lower.ends_with(" plays")
        || lower.ends_with(" play")
        || lower.ends_with(" views")
        || lower.ends_with(" view")
        || lower.ends_with(" reproducciones")
        || lower.ends_with(" vistas")
        || lower.ends_with(" subscribers")
}

pub(crate) fn is_videos_section(section_title: &str) -> bool {
    let lower = section_title.to_ascii_lowercase();
    lower.contains("video") || lower.contains("vídeo")
}

fn is_related_artists_section(section_title: &str) -> bool {
    let lower = section_title.to_ascii_lowercase();
    lower.contains("fans might also like")
        || lower.contains("similar artist")
        || lower.contains("related artist")
        || lower.contains("artistas similares")
}

pub(crate) fn indicates_single_or_ep(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .any(|tok| {
            tok.eq_ignore_ascii_case("single")
                || tok.eq_ignore_ascii_case("singles")
                || tok.eq_ignore_ascii_case("ep")
                || tok.eq_ignore_ascii_case("eps")
                || tok.eq_ignore_ascii_case("sencillo")
                || tok.eq_ignore_ascii_case("sencillos")
        })
}

pub(crate) fn extract_year_from_subtitle(subtitle: &str) -> Option<String> {
    for segment in subtitle.split(" • ").map(str::trim) {
        if segment.len() == 4 && segment.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(year_num) = segment.parse::<u32>() {
                if (1900..=2100).contains(&year_num) {
                    return Some(segment.to_string());
                }
            }
        }
    }
    None
}

fn push_unique_track(track: Track, target: &mut Vec<Track>, seen_ids: &mut HashSet<String>) {
    let vid = track.id.external_id.trim().to_string();
    if !vid.is_empty() && seen_ids.insert(vid) {
        target.push(track);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use crate::domain::{SearchResult, StreamSource};
    use crate::providers::http::HttpRequest;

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
        search_result: Mutex<Result<SearchResult, PlaybackError>>,
        queries: Mutex<Vec<String>>,
    }

    impl StubAudioSource {
        fn with_result(result: Result<SearchResult, PlaybackError>) -> Self {
            Self {
                search_result: Mutex::new(result),
                queries: Mutex::new(Vec::new()),
            }
        }

        fn recorded_queries(&self) -> Vec<String> {
            self.queries.lock().unwrap().clone()
        }
    }

    impl AudioSourceProvider for StubAudioSource {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }

        fn search(&self, query: &str) -> Result<SearchResult, PlaybackError> {
            self.queries.lock().unwrap().push(query.to_string());
            self.search_result.lock().unwrap().clone()
        }

        fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            Err(PlaybackError::StreamExpired {
                track_id: track_id.clone(),
                recoverable: true,
            })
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

    fn sample_track(id: &str, title: &str, artist: &str) -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: id.to_string(),
            },
            title: title.to_string(),
            artist: artist.to_string(),
            album: Some("Album".to_string()),
            duration_ms: 210_000,
            artwork_url: Some("https://lh3.googleusercontent.com/t=w120-h120-l90-rj".to_string()),
            explicit: false,
        }
    }

    #[test]
    fn parses_artist_search_browse_id_across_supported_renderers() {
        let responsive = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "contents": [{
                        "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": {
                                "browseEndpoint": {"browseId": "UC_daft_punk"}
                            }
                        }
                    }]
                }
            }
        }"#;
        assert_eq!(
            parse_artist_search_browse_id(responsive),
            Some("UC_daft_punk".to_string())
        );

        let card_shelf = r#"{
            "contents": {
                "musicCardShelfRenderer": {
                    "onTap": {
                        "browseEndpoint": {"browseId": "UC_card_artist"}
                    }
                }
            }
        }"#;
        assert_eq!(
            parse_artist_search_browse_id(card_shelf),
            Some("UC_card_artist".to_string())
        );

        let channel_renderer = r#"{
            "contents": [{
                "channelRenderer": {
                    "channelId": "UC_channel_artist"
                }
            }]
        }"#;
        assert_eq!(
            parse_artist_search_browse_id(channel_renderer),
            Some("UC_channel_artist".to_string())
        );

        let non_uc = r#"{
            "contents": [{
                "musicResponsiveListItemRenderer": {
                    "navigationEndpoint": {
                        "browseEndpoint": {"browseId": "VL_playlist_only"}
                    }
                }
            }]
        }"#;
        assert_eq!(parse_artist_search_browse_id(non_uc), None);
        assert_eq!(parse_artist_search_browse_id("{bad json"), None);
    }

    #[test]
    fn parses_full_artist_browse_with_top_tracks_albums_singles_and_videos() {
        let browse_json = r#"{
            "header": {
                "musicVisualHeaderRenderer": {
                    "title": {"runs": [{"text": "Daft Punk"}]},
                    "foregroundThumbnail": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {
                                "thumbnails": [{"url": "https://lh3.googleusercontent.com/avatar=w120-h120-l90-rj"}]
                            }
                        }
                    },
                    "thumbnail": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {
                                "thumbnails": [{"url": "https://lh3.googleusercontent.com/banner=w1280-h533-l90-rj"}]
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
                                    "contents": [
                                        {
                                            "musicShelfRenderer": {
                                                "title": {"runs": [{"text": "Top songs"}]},
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": {"videoId": "vid-top-1"},
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Instant Crush"}]}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Daft Punk • Random Access Memories • 5:37"}]}}}
                                                            ],
                                                            "thumbnail": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/song1=w120-h120-l90-rj"}]}
                                                                }
                                                            },
                                                            "badges": [{"musicInlineBadgeRenderer": {"icon": {"iconType": "MUSIC_EXPLICIT_BADGE"}}}]
                                                        }
                                                    },
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "overlay": {
                                                                "musicItemThumbnailOverlayRenderer": {
                                                                    "content": {
                                                                        "musicPlayButtonRenderer": {
                                                                            "playNavigationEndpoint": {"watchEndpoint": {"videoId": "vid-top-2"}}
                                                                        }
                                                                    }
                                                                }
                                                            },
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "One More Time"}]}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "1.2B plays"}]}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Discovery"}]}}}
                                                            ],
                                                            "fixedColumns": [
                                                                {"musicResponsiveListItemFixedColumnRenderer": {"text": {"simpleText": "5:20"}}}
                                                            ]
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"runs": [{"text": "Albums"}]}}},
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": {"runs": [{"text": "Random Access Memories"}]},
                                                            "subtitle": {"runs": [{"text": "Album • 2013"}]},
                                                            "navigationEndpoint": {
                                                                "browseEndpoint": {
                                                                    "browseId": "MPREb_ram",
                                                                    "browseEndpointContextSupportedConfigs": {
                                                                        "browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ALBUM"}
                                                                    }
                                                                }
                                                            },
                                                            "thumbnailRenderer": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/ram=w226-h226-l90-rj"}]}
                                                                }
                                                            }
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"runs": [{"text": "Singles & EPs"}]}}},
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": {"runs": [{"text": "Get Lucky (Radio Edit)"}]},
                                                            "subtitle": {"runs": [{"text": "Single • 2013"}]},
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_lucky"}},
                                                            "thumbnailRenderer": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/lucky=w226-h226-l90-rj"}]}
                                                                }
                                                            }
                                                        }
                                                    },
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": {"runs": [{"text": "Infinity Repeating"}]},
                                                            "subtitle": {"runs": [{"text": "EP • 2023"}]},
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_ep"}}
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"runs": [{"text": "Videos"}]}}},
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": {"runs": [{"text": "Around the World (Official Video)"}]},
                                                            "subtitle": {"runs": [{"text": "Daft Punk • 450M views • 4:02"}]},
                                                            "navigationEndpoint": {"watchEndpoint": {"videoId": "vid-mv-1"}},
                                                            "thumbnailRenderer": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {"thumbnails": [{"url": "https://i.ytimg.com/vi/vid-mv-1/hqdefault.jpg"}]}
                                                                }
                                                            }
                                                        }
                                                    },
                                                    {
                                                        "videoRenderer": {
                                                            "videoId": "vid-mv-2",
                                                            "title": {"simpleText": "Harder Better Faster Stronger"},
                                                            "lengthText": {"simpleText": "3:44"}
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"runs": [{"text": "Fans might also like"}]}}},
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": {"runs": [{"text": "Justice"}]},
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_justice"}}
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        }"#;

        let detail =
            parse_artist_browse_response(browse_json, "Fallback Name", Some("UC_daft")).unwrap();
        assert_eq!(detail.name, "Daft Punk");
        assert_eq!(detail.browse_id.as_deref(), Some("UC_daft"));
        assert_eq!(
            detail.avatar_url.as_deref(),
            Some("https://lh3.googleusercontent.com/avatar=w600-h600-l90-rj")
        );
        assert_eq!(
            detail.banner_url.as_deref(),
            Some("https://lh3.googleusercontent.com/banner=w1280-h533-l90-rj")
        );

        assert_eq!(detail.top_tracks.len(), 2);
        assert_eq!(detail.top_tracks[0].id.external_id, "vid-top-1");
        assert_eq!(detail.top_tracks[0].title, "Instant Crush");
        assert_eq!(detail.top_tracks[0].artist, "Daft Punk");
        assert_eq!(
            detail.top_tracks[0].album.as_deref(),
            Some("Random Access Memories")
        );
        assert_eq!(detail.top_tracks[0].duration_ms, 337_000);
        assert!(detail.top_tracks[0].explicit);
        assert_eq!(
            detail.top_tracks[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/song1=w600-h600-l90-rj")
        );

        assert_eq!(detail.top_tracks[1].id.external_id, "vid-top-2");
        assert_eq!(detail.top_tracks[1].artist, "Daft Punk");
        assert_eq!(detail.top_tracks[1].album.as_deref(), Some("Discovery"));
        assert_eq!(detail.top_tracks[1].duration_ms, 320_000);

        assert_eq!(detail.albums.len(), 3);
        assert_eq!(detail.albums[0].id, "MPREb_ram");
        assert_eq!(detail.albums[0].year.as_deref(), Some("2013"));
        assert!(!detail.albums[0].is_single);
        assert_eq!(
            detail.albums[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/ram=w600-h600-l90-rj")
        );
        assert!(detail.albums[1].is_single);
        assert_eq!(detail.albums[1].year.as_deref(), Some("2013"));
        assert!(detail.albums[2].is_single);
        assert_eq!(detail.albums[2].year.as_deref(), Some("2023"));

        assert_eq!(detail.videos.len(), 2);
        assert_eq!(detail.videos[0].id.external_id, "vid-mv-1");
        assert_eq!(detail.videos[0].duration_ms, 242_000);
        assert_eq!(detail.videos[1].id.external_id, "vid-mv-2");
        assert_eq!(detail.videos[1].artist, "Daft Punk");
    }

    #[test]
    fn resolves_browse_id_via_search_then_fetches_browse_and_handles_empty_sections() {
        let search_body = r#"{
            "contents": {
                "musicCardShelfRenderer": {
                    "header": {
                        "musicCardShelfHeaderBasicRenderer": {
                            "title": {
                                "runs": [{
                                    "text": "The Weeknd",
                                    "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_weeknd"}}
                                }]
                            }
                        }
                    }
                }
            }
        }"#;
        let browse_body = r#"{
            "header": {
                "musicImmersiveHeaderRenderer": {
                    "title": {"runs": [{"text": "The Weeknd"}]},
                    "thumbnail": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/wknd=w544-h544-l90-rj"}]}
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
                                                    "playlistItemData": {"videoId": "blinding-1"},
                                                    "flexColumns": [
                                                        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Blinding Lights"}]}}},
                                                        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "The Weeknd • 3:20"}]}}}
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

        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(search_body),
            ok_json(browse_body),
        ]));
        let audio = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
        })));

        let resolver =
            ArtistDetailResolver::with_base_url(http.clone(), audio.clone(), "https://music.test/");
        let detail = resolver.fetch_artist_detail("The Weeknd", None).unwrap();
        assert_eq!(detail.name, "The Weeknd");
        assert_eq!(detail.browse_id.as_deref(), Some("UC_weeknd"));
        assert_eq!(
            detail.avatar_url.as_deref(),
            Some("https://lh3.googleusercontent.com/wknd=w600-h600-l90-rj")
        );
        assert_eq!(detail.top_tracks.len(), 1);
        assert!(detail.albums.is_empty());
        assert!(detail.videos.is_empty());
        assert!(audio.recorded_queries().is_empty());

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].url, "https://music.test/youtubei/v1/search");
        assert!(reqs[0]
            .body
            .as_deref()
            .unwrap()
            .contains(ARTIST_SEARCH_PARAMS));
        assert_eq!(reqs[1].url, "https://music.test/youtubei/v1/browse");
        assert!(reqs[1].body.as_deref().unwrap().contains("UC_weeknd"));
    }

    #[test]
    fn falls_back_to_audio_source_search_when_browse_fails_or_top_tracks_empty() {
        // 1. Browse ID not found -> clean fallback to audio_source.search (deduplicating & filtering mixes)
        let http_no_id = Arc::new(MockHttpClient::with_responses(vec![ok_json("{}")]));
        let audio1 = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: vec![
                sample_track("t-1", "Song A", "Artist X"),
                sample_track("t-1", "Song A", "Artist X"),
                sample_track("t-dup", "Song A (Official Video)", "Artist X - Topic"),
                sample_track("t-mix", "Artist X MegaMix 2025", "Artist X"),
                sample_track("t-2", "Song B", "Artist X"),
            ],
            artists: Vec::new(),
            albums: Vec::new(),
        })));
        let resolver1 = ArtistDetailResolver::new(http_no_id, audio1.clone());
        let detail1 = resolver1.fetch_artist_detail("Artist X", None).unwrap();
        assert_eq!(detail1.name, "Artist X");
        assert_eq!(detail1.browse_id, None);
        assert_eq!(detail1.top_tracks.len(), 2);
        assert_eq!(detail1.top_tracks[0].id.external_id, "t-1");
        assert_eq!(
            detail1.top_tracks[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/t=w600-h600-l90-rj")
        );
        assert_eq!(detail1.top_tracks[1].id.external_id, "t-2");
        assert_eq!(audio1.recorded_queries(), vec!["Artist X"]);

        // 2. Browse succeeds with albums + header, but empty top_tracks -> populates top_tracks from search
        let browse_no_tracks = r#"{
            "header": {
                "c4TabbedHeaderRenderer": {
                    "title": "Artist Y",
                    "avatar": {"thumbnails": [{"url": "https://yt3.ggpht.com/av=s176-c"}]},
                    "banner": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/bn=w1200-h300"}]}
                }
            },
            "contents": {
                "musicCarouselShelfRenderer": {
                    "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"simpleText": "Albums"}}},
                    "contents": [{
                        "musicTwoRowItemRenderer": {
                            "title": {"simpleText": "Debut Album"},
                            "subtitle": {"simpleText": "2020"},
                            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_debut"}}
                        }
                    }]
                }
            }
        }"#;
        let http_albums_only = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            browse_no_tracks,
        )]));
        let audio2 = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: vec![sample_track("s-1", "Fallback Track", "Artist Y")],
            artists: Vec::new(),
            albums: Vec::new(),
        })));
        let resolver2 = ArtistDetailResolver::new(http_albums_only, audio2);
        let detail2 = resolver2
            .fetch_artist_detail("Artist Y", Some("UC_artist_y"))
            .unwrap();
        assert_eq!(detail2.name, "Artist Y");
        assert_eq!(
            detail2.avatar_url.as_deref(),
            Some("https://yt3.ggpht.com/av=s600")
        );
        assert_eq!(detail2.albums.len(), 1);
        assert_eq!(detail2.top_tracks.len(), 1);
        assert_eq!(detail2.top_tracks[0].id.external_id, "s-1");

        // 3. Browse HTTP 500 -> clean fallback to audio_source.search
        let http_err = Arc::new(MockHttpClient::with_responses(vec![status_response(500)]));
        let audio3 = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: vec![sample_track("f-1", "Rescued", "Artist Z")],
            artists: Vec::new(),
            albums: Vec::new(),
        })));
        let resolver3 = ArtistDetailResolver::new(http_err, audio3);
        let detail3 = resolver3
            .fetch_artist_detail("Artist Z", Some("UC_z"))
            .unwrap();
        assert_eq!(detail3.top_tracks.len(), 1);
        assert_eq!(detail3.top_tracks[0].id.external_id, "f-1");

        // 4. Validation and total failure when both browse and search fail
        let http_both_fail = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404),
            Err(PlaybackError::NetworkUnavailable {
                detail: "offline".to_string(),
                recoverable: true,
            }),
        ]));
        let audio_fail = Arc::new(StubAudioSource::with_result(Err(
            PlaybackError::NetworkUnavailable {
                detail: "search offline".to_string(),
                recoverable: true,
            },
        )));
        let resolver_fail = ArtistDetailResolver::new(http_both_fail, audio_fail);
        assert!(resolver_fail.fetch_artist_detail("   ", None).is_err());
        assert!(resolver_fail
            .fetch_artist_detail("Artist Fail", None)
            .is_err());
    }

    #[test]
    fn covers_edge_renderers_http_errors_and_microformat_fallbacks() {
        // 1. Search browseId via flexColumns, card shelf contents, and channel navigationEndpoint
        let via_flex = r#"{"contents":{"musicResponsiveListItemRenderer":{"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC_flex"}}}]}}}]}}}"#;
        assert_eq!(
            parse_artist_search_browse_id(via_flex),
            Some("UC_flex".to_string())
        );

        let via_card_contents = r#"{"contents":{"musicCardShelfRenderer":{"contents":[{"musicResponsiveListItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"UC_nested_card"}}}}]}}}"#;
        assert_eq!(
            parse_artist_search_browse_id(via_card_contents),
            Some("UC_nested_card".to_string())
        );

        let via_channel_nav = r#"{"contents":[{"channelRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"UC_chan_nav"}}}}]}"#;
        assert_eq!(
            parse_artist_search_browse_id(via_channel_nav),
            Some("UC_chan_nav".to_string())
        );

        // 2. Immersive header with foregroundThumbnail + wide banner + microformat fallback + standalone videoRenderer + non-album browseId filtering
        let browse_variants = r#"{
            "header": {
                "musicImmersiveHeaderRenderer": {
                    "title": {"simpleText": "Immersive Artist"},
                    "foregroundThumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/fg=w120-h120-l90-rj"}]}}},
                    "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/wide=w1440-h600-l90-rj", "width": 1440, "height": 600}]}}}
                }
            },
            "contents": {
                "musicShelfRenderer": {
                    "contents": [
                        {
                            "musicResponsiveListItemRenderer": {
                                "navigationEndpoint": {"watchEndpoint": {"videoId": "vid-nav"}},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Track Nav"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "10M plays"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Album Two • 4:10"}}}
                                ],
                                "badges": [{"metadataBadgeRenderer": {"label": "Explicit"}}]
                            }
                        },
                        {
                            "musicResponsiveListItemRenderer": {
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Track Flex", "navigationEndpoint": {"watchEndpoint": {"videoId": "vid-flex"}}}]}}}
                                ],
                                "badges": [{"musicInlineBadgeRenderer": {"accessibilityData": {"accessibilityData": {"label": "Explicit"}}}}]
                            }
                        }
                    ]
                },
                "musicCarouselShelfRenderer": {
                    "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"simpleText": "Discography"}}},
                    "contents": [
                        {
                            "musicTwoRowItemRenderer": {
                                "title": {"simpleText": "Ignored Channel"},
                                "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_ignored"}}
                            }
                        },
                        {
                            "musicTwoRowItemRenderer": {
                                "title": {"simpleText": "Ignored Playlist"},
                                "navigationEndpoint": {
                                    "browseEndpoint": {
                                        "browseId": "VL_pl",
                                        "browseEndpointContextSupportedConfigs": {
                                            "browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_PLAYLIST"}
                                        }
                                    }
                                }
                            }
                        },
                        {
                            "musicTwoRowItemRenderer": {
                                "title": {"simpleText": "Overlay Video"},
                                "thumbnailOverlay": {
                                    "musicItemThumbnailOverlayRenderer": {
                                        "content": {
                                            "musicPlayButtonRenderer": {
                                                "playNavigationEndpoint": {"watchEndpoint": {"videoId": "vid-overlay"}}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    ]
                },
                "standalone": {
                    "videoRenderer": {
                        "videoId": "vid-standalone",
                        "title": {"simpleText": "Standalone Video"}
                    }
                }
            }
        }"#;
        let parsed = parse_artist_browse_response(browse_variants, "", Some("UC_imp")).unwrap();
        assert_eq!(parsed.name, "Immersive Artist");
        assert_eq!(
            parsed.avatar_url.as_deref(),
            Some("https://lh3.googleusercontent.com/fg=w600-h600-l90-rj")
        );
        assert_eq!(
            parsed.banner_url.as_deref(),
            Some("https://lh3.googleusercontent.com/wide=w1440-h600-l90-rj")
        );
        assert_eq!(parsed.top_tracks.len(), 2);
        assert_eq!(parsed.top_tracks[0].duration_ms, 250_000);
        assert!(parsed.top_tracks[0].explicit);
        assert!(parsed.top_tracks[1].explicit);
        assert!(parsed.albums.is_empty());
        assert_eq!(parsed.videos.len(), 2);
        assert_eq!(parsed.videos[0].id.external_id, "vid-overlay");
        assert_eq!(parsed.videos[1].id.external_id, "vid-standalone");

        // Microformat avatar + fallback name when header missing
        let micro_json = r#"{
            "microformat": {
                "microformatDataRenderer": {
                    "thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/mf=s176"}]}
                }
            }
        }"#;
        let micro_detail = parse_artist_browse_response(micro_json, "Fallback Name", None).unwrap();
        assert_eq!(micro_detail.name, "Fallback Name");
        assert_eq!(
            micro_detail.avatar_url.as_deref(),
            Some("https://lh3.googleusercontent.com/mf=s600")
        );

        // Browse-id-only fails cleanly on 429, 403, and invalid JSON
        let http_429 = Arc::new(MockHttpClient::with_responses(vec![
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".to_string(), "12".to_string())],
                body: String::new(),
            }),
            status_response(403),
            ok_json("{bad"),
        ]));
        let audio_ok = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
        })));
        let resolver_errs = ArtistDetailResolver::new(http_429, audio_ok);
        assert!(matches!(
            resolver_errs.fetch_artist_detail("", Some("UC_1")),
            Err(PlaybackError::RateLimited {
                retry_after_ms: Some(12_000),
                ..
            })
        ));
        assert!(matches!(
            resolver_errs.fetch_artist_detail("", Some("UC_1")),
            Err(PlaybackError::SourceResolutionFailed { .. })
        ));
        assert!(matches!(
            resolver_errs.fetch_artist_detail("", Some("UC_1")),
            Err(PlaybackError::SourceResolutionFailed { .. })
        ));
    }
}
