use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::{PlaybackError, PlaylistImportReport, ProviderId, Track, TrackId};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};
use crate::providers::lyrics::normalize::{
    canonical_lyrics_cache_key, fallback_non_empty, normalize_artist_for_lyrics,
    normalize_title_for_lyrics, text_similarity_score,
};
use crate::providers::youtube::innertube::{
    build_innertube_request_with_options, extract_text, parse_duration_text_ms, InnerTubeClient,
};
use crate::providers::youtube::radio::{
    is_blocked_combined_title, parse_playlist_panel_video_renderer, INNERTUBE_NEXT_PATH,
};
use crate::providers::youtube::resilience::parse_retry_after_ms;
use crate::providers::youtube::AudioSourceProvider;
use crate::storage::MetadataSyncProvider;

/// Default base URL for YouTube playlist InnerTube endpoints.
pub const YOUTUBE_PLAYLIST_BASE_URL: &str = "https://www.youtube.com";

/// Default base URL for public Spotify playlist embed pages.
pub const SPOTIFY_OPEN_BASE_URL: &str = "https://open.spotify.com";

/// InnerTube `/browse` endpoint path.
pub const INNERTUBE_BROWSE_PATH: &str = "/youtubei/v1/browse";

/// Maximum duration tolerance (ms) when matching external playlist tracks on YouTube Music.
pub const PLAYLIST_IMPORT_DURATION_TOLERANCE_MS: u64 = 15_000;

const SPOTIFY_BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

static IMPORT_PLAYLIST_SEQ: AtomicU64 = AtomicU64::new(1);

/// Parsed public playlist URL source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaylistUrlSource {
    YouTube { list_id: String },
    Spotify { playlist_id: String },
}

#[derive(Deserialize)]
struct SpotifyNextData {
    props: Option<SpotifyProps>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpotifyProps {
    page_props: Option<SpotifyPageProps>,
}

#[derive(Deserialize)]
struct SpotifyPageProps {
    state: Option<SpotifyState>,
}

#[derive(Deserialize)]
struct SpotifyState {
    data: Option<SpotifyData>,
}

#[derive(Deserialize)]
struct SpotifyData {
    entity: Option<SpotifyEntity>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpotifyEntity {
    name: Option<String>,
    track_list: Option<Vec<SpotifyTrackItem>>,
}

#[derive(Deserialize)]
struct SpotifyTrackItem {
    title: Option<String>,
    subtitle: Option<String>,
    duration: Option<u64>,
}

struct ExternalTrackCandidate {
    title: String,
    artist: String,
    duration_ms: u64,
}

/// Parses a public YouTube, YouTube Music, or Spotify playlist URL into a [`PlaylistUrlSource`].
pub fn parse_playlist_url(raw_url: &str) -> Result<PlaylistUrlSource, PlaybackError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(invalid_url_error("playlist URL must not be empty"));
    }

    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let (scheme, after_scheme) = without_fragment
        .split_once("://")
        .ok_or_else(|| invalid_url_error("playlist URL must include http:// or https://"))?;

    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(invalid_url_error("unsupported URL scheme"));
    }

    let (authority, path_and_query) = match after_scheme.find('/') {
        Some(idx) => (
            after_scheme.get(..idx).unwrap_or(""),
            after_scheme.get(idx..).unwrap_or("/"),
        ),
        None => (after_scheme, "/"),
    };

    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };

    if is_youtube_host(&host) {
        let list_id = query
            .and_then(|q| extract_query_param(q, "list"))
            .map(str::trim)
            .filter(|id| is_valid_playlist_id(id))
            .ok_or_else(|| invalid_url_error("YouTube URL does not contain a valid 'list' ID"))?;
        return Ok(PlaylistUrlSource::YouTube {
            list_id: list_id.to_string(),
        });
    }

    if is_spotify_host(&host) {
        let playlist_id = extract_spotify_playlist_id(path)
            .filter(|id| is_valid_playlist_id(id))
            .ok_or_else(|| invalid_url_error("Spotify URL does not point to a valid playlist"))?;
        return Ok(PlaylistUrlSource::Spotify {
            playlist_id: playlist_id.to_string(),
        });
    }

    Err(invalid_url_error(
        "unsupported playlist URL; expected a public YouTube, YouTube Music, or Spotify playlist URL",
    ))
}

/// Imports public playlists from YouTube, YouTube Music, or Spotify URLs into SQLite.
pub struct PublicPlaylistImporter {
    http: Arc<dyn HttpClient>,
    audio_source: Arc<dyn AudioSourceProvider>,
    store: Arc<dyn MetadataSyncProvider>,
    youtube_base_url: String,
    spotify_base_url: String,
}

impl PublicPlaylistImporter {
    pub fn new(
        http: Arc<dyn HttpClient>,
        audio_source: Arc<dyn AudioSourceProvider>,
        store: Arc<dyn MetadataSyncProvider>,
    ) -> Self {
        Self::with_base_urls(
            http,
            audio_source,
            store,
            YOUTUBE_PLAYLIST_BASE_URL,
            SPOTIFY_OPEN_BASE_URL,
        )
    }

    pub fn with_base_urls(
        http: Arc<dyn HttpClient>,
        audio_source: Arc<dyn AudioSourceProvider>,
        store: Arc<dyn MetadataSyncProvider>,
        youtube_base_url: impl Into<String>,
        spotify_base_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            audio_source,
            store,
            youtube_base_url: youtube_base_url.into().trim_end_matches('/').to_string(),
            spotify_base_url: spotify_base_url.into().trim_end_matches('/').to_string(),
        }
    }

    /// Parses `raw_url`, fetches its public track list, resolves tracks if needed,
    /// deduplicates, persists the imported playlist in SQLite, and returns a [`PlaylistImportReport`].
    pub fn import_url(
        &self,
        raw_url: &str,
        now_epoch_ms: u64,
    ) -> Result<PlaylistImportReport, PlaybackError> {
        match parse_playlist_url(raw_url)? {
            PlaylistUrlSource::YouTube { list_id } => self.import_youtube(&list_id, now_epoch_ms),
            PlaylistUrlSource::Spotify { playlist_id } => {
                self.import_spotify(&playlist_id, now_epoch_ms)
            }
        }
    }

    fn import_youtube(
        &self,
        list_id: &str,
        now_epoch_ms: u64,
    ) -> Result<PlaylistImportReport, PlaybackError> {
        let (playlist_name, raw_tracks) = self.fetch_youtube_playlist(list_id)?;
        let total_found = u32::try_from(raw_tracks.len()).unwrap_or(u32::MAX);

        let mut seen_ids = HashSet::new();
        let mut seen_keys = HashSet::new();
        let mut tracks_to_save = Vec::new();
        let mut skipped_count: u32 = 0;

        for track in raw_tracks {
            let ext_id = track.id.external_id.trim().to_string();
            let canonical_key =
                canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);
            if ext_id.is_empty() || seen_ids.contains(&ext_id) || seen_keys.contains(&canonical_key)
            {
                skipped_count = skipped_count.saturating_add(1);
                continue;
            }
            seen_ids.insert(ext_id);
            seen_keys.insert(canonical_key);
            tracks_to_save.push(track);
        }

        let imported_count = u32::try_from(tracks_to_save.len()).unwrap_or(u32::MAX);
        let playlist = self.persist_playlist(&playlist_name, &tracks_to_save, now_epoch_ms)?;

        Ok(PlaylistImportReport {
            playlist,
            source_name: "YouTube".to_string(),
            total_found,
            imported_count,
            skipped_count,
            not_found_count: 0,
            not_found_titles: Vec::new(),
        })
    }

    fn import_spotify(
        &self,
        playlist_id: &str,
        now_epoch_ms: u64,
    ) -> Result<PlaylistImportReport, PlaybackError> {
        let (playlist_name, candidates) = self.fetch_spotify_playlist(playlist_id)?;
        let total_found = u32::try_from(candidates.len()).unwrap_or(u32::MAX);

        let mut seen_ids = HashSet::new();
        let mut seen_keys = HashSet::new();
        let mut tracks_to_save = Vec::new();
        let mut skipped_count: u32 = 0;
        let mut not_found_count: u32 = 0;
        let mut not_found_titles = Vec::new();

        for cand in candidates {
            let input_key = canonical_lyrics_cache_key(&cand.title, &cand.artist, cand.duration_ms);
            if seen_keys.contains(&input_key) {
                skipped_count = skipped_count.saturating_add(1);
                continue;
            }

            let norm_title =
                fallback_non_empty(&normalize_title_for_lyrics(&cand.title), &cand.title);
            let norm_artist =
                fallback_non_empty(&normalize_artist_for_lyrics(&cand.artist), &cand.artist);
            let query = if norm_artist.is_empty() {
                norm_title.clone()
            } else {
                format!("{norm_artist} {norm_title}")
            };

            let search_res = match self.audio_source.search(&query) {
                Ok(res) => res,
                Err(err @ PlaybackError::RateLimited { .. })
                | Err(err @ PlaybackError::NetworkUnavailable { .. }) => return Err(err),
                Err(_) => {
                    seen_keys.insert(input_key);
                    not_found_count = not_found_count.saturating_add(1);
                    not_found_titles.push(format_display_title(&cand));
                    continue;
                }
            };

            if let Some(matched) = select_best_youtube_match(
                &search_res.tracks,
                &norm_title,
                &norm_artist,
                cand.duration_ms,
            ) {
                let matched_id = matched.id.external_id.trim().to_string();
                let matched_key = canonical_lyrics_cache_key(
                    &matched.title,
                    &matched.artist,
                    matched.duration_ms,
                );
                if seen_ids.contains(&matched_id) || seen_keys.contains(&matched_key) {
                    seen_keys.insert(input_key);
                    skipped_count = skipped_count.saturating_add(1);
                    continue;
                }
                seen_ids.insert(matched_id);
                seen_keys.insert(input_key);
                seen_keys.insert(matched_key);
                tracks_to_save.push(matched);
            } else {
                seen_keys.insert(input_key);
                not_found_count = not_found_count.saturating_add(1);
                not_found_titles.push(format_display_title(&cand));
            }
        }

        let imported_count = u32::try_from(tracks_to_save.len()).unwrap_or(u32::MAX);
        let playlist = self.persist_playlist(&playlist_name, &tracks_to_save, now_epoch_ms)?;

        Ok(PlaylistImportReport {
            playlist,
            source_name: "Spotify".to_string(),
            total_found,
            imported_count,
            skipped_count,
            not_found_count,
            not_found_titles,
        })
    }

    fn persist_playlist(
        &self,
        name: &str,
        tracks: &[Track],
        now_epoch_ms: u64,
    ) -> Result<crate::domain::Playlist, PlaybackError> {
        let seq = IMPORT_PLAYLIST_SEQ.fetch_add(1, Ordering::Relaxed);
        let playlist_id = format!("pl-import-{now_epoch_ms}-{seq}");
        let mut playlist = self
            .store
            .create_playlist(&playlist_id, name, now_epoch_ms)?;
        for track in tracks {
            playlist = self
                .store
                .add_track_to_playlist(&playlist.id, track, now_epoch_ms)?;
        }
        Ok(playlist)
    }

    fn fetch_youtube_playlist(&self, list_id: &str) -> Result<(String, Vec<Track>), PlaybackError> {
        let browse_id = if list_id.starts_with("VL") {
            list_id.to_string()
        } else {
            format!("VL{list_id}")
        };
        let browse_body = build_innertube_browse_payload(&browse_id);
        let browse_req = build_innertube_request_with_options(
            &self.youtube_base_url,
            INNERTUBE_BROWSE_PATH,
            InnerTubeClient::Web,
            browse_body,
            None,
            None,
        );

        let mut browse_err: Option<PlaybackError> = None;
        match self.http.send(&browse_req) {
            Ok(resp) if resp.status == 429 => {
                return Err(rate_limited_youtube(&resp));
            }
            Ok(resp) if resp.status == 200 => match parse_youtube_playlist_response(&resp.body) {
                Ok((title, tracks)) if !tracks.is_empty() => {
                    return Ok((
                        title.unwrap_or_else(|| "Imported YouTube Playlist".to_string()),
                        tracks,
                    ));
                }
                Ok(_) => {}
                Err(err) => {
                    browse_err = Some(err);
                }
            },
            Ok(resp) => {
                browse_err = Some(youtube_http_error(resp.status, "browse"));
            }
            Err(err) => {
                browse_err = Some(err);
            }
        }

        let clean_playlist_id = list_id.strip_prefix("VL").unwrap_or(list_id);
        let next_body = build_innertube_playlist_next_payload(clean_playlist_id);
        let next_req = build_innertube_request_with_options(
            &self.youtube_base_url,
            INNERTUBE_NEXT_PATH,
            InnerTubeClient::Web,
            next_body,
            None,
            None,
        );

        match self.http.send(&next_req) {
            Ok(resp) if resp.status == 429 => Err(rate_limited_youtube(&resp)),
            Ok(resp) if resp.status == 200 => {
                let (title, tracks) = parse_youtube_playlist_response(&resp.body)?;
                if tracks.is_empty() {
                    if let Some(err) = browse_err {
                        return Err(err);
                    }
                    return Err(PlaybackError::SourceResolutionFailed {
                        provider: ProviderId::YouTube,
                        detail: format!(
                            "YouTube playlist '{list_id}' is empty, private, or unavailable"
                        ),
                        recoverable: true,
                    });
                }
                Ok((
                    title.unwrap_or_else(|| "Imported YouTube Playlist".to_string()),
                    tracks,
                ))
            }
            Ok(resp) => Err(youtube_http_error(resp.status, "next")),
            Err(err) => Err(browse_err.unwrap_or(err)),
        }
    }

    fn fetch_spotify_playlist(
        &self,
        playlist_id: &str,
    ) -> Result<(String, Vec<ExternalTrackCandidate>), PlaybackError> {
        let url = format!("{}/embed/playlist/{playlist_id}", self.spotify_base_url);
        let request = HttpRequest::get(url).with_header("User-Agent", SPOTIFY_BROWSER_USER_AGENT);
        let response = self.http.get(&request)?;

        match response.status {
            429 => Err(PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: parse_retry_after_ms(&response),
                recoverable: true,
            }),
            403 | 404 => Err(PlaybackError::SourceResolutionFailed {
                provider: ProviderId::YouTube,
                detail: format!(
                    "Spotify playlist '{playlist_id}' appears private or is not publicly available (HTTP {})",
                    response.status
                ),
                recoverable: true,
            }),
            200 => parse_spotify_embed_html(&response.body, playlist_id),
            status => Err(PlaybackError::NetworkUnavailable {
                detail: format!("Spotify embed returned HTTP {status}"),
                recoverable: true,
            }),
        }
    }
}

fn parse_spotify_embed_html(
    html: &str,
    playlist_id: &str,
) -> Result<(String, Vec<ExternalTrackCandidate>), PlaybackError> {
    let json_raw =
        extract_next_data_json(html).ok_or_else(|| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!(
                "Spotify playlist '{playlist_id}' appears private or is not publicly available"
            ),
            recoverable: true,
        })?;

    let parsed: SpotifyNextData =
        serde_json::from_str(json_raw).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse Spotify playlist metadata: {err}"),
            recoverable: true,
        })?;

    let entity = parsed
        .props
        .and_then(|p| p.page_props)
        .and_then(|pp| pp.state)
        .and_then(|s| s.data)
        .and_then(|d| d.entity)
        .ok_or_else(|| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!(
                "Spotify playlist '{playlist_id}' appears private or is not publicly available"
            ),
            recoverable: true,
        })?;

    let playlist_name = entity
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("Imported Spotify Playlist")
        .to_string();

    let tracks = entity
        .track_list
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| {
            let title = item.title?.trim().to_string();
            if title.is_empty() {
                return None;
            }
            let artist = item.subtitle.unwrap_or_default().trim().to_string();
            let duration_ms = item.duration.unwrap_or(0);
            Some(ExternalTrackCandidate {
                title,
                artist,
                duration_ms,
            })
        })
        .collect();

    Ok((playlist_name, tracks))
}

fn extract_next_data_json(html: &str) -> Option<&str> {
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(tail) = lower.get(cursor..) {
        let rel_script = tail.find("<script")?;
        let script_start = cursor + rel_script;
        let after_script = html.get(script_start..)?;
        let open_end = after_script.find('>')?;
        let open_tag = after_script.get(..open_end)?;
        let open_tag_lower = open_tag.to_ascii_lowercase();
        let has_next_data_id = open_tag_lower.contains("id=\"__next_data__\"")
            || open_tag_lower.contains("id='__next_data__'");

        let content_start = script_start + open_end + 1;
        if has_next_data_id {
            let close_rel = lower.get(content_start..)?.find("</script>")?;
            let json_str = html.get(content_start..content_start + close_rel)?.trim();
            if !json_str.is_empty() {
                return Some(json_str);
            }
        }
        cursor = content_start;
    }
    None
}

fn select_best_youtube_match(
    candidates: &[Track],
    target_title: &str,
    target_artist: &str,
    target_duration_ms: u64,
) -> Option<Track> {
    let target_title_lower = target_title.to_lowercase();
    let target_artist_lower = target_artist.to_lowercase();
    let mut best: Option<(Track, i64)> = None;

    for cand in candidates {
        if cand.id.external_id.trim().is_empty() || is_blocked_combined_title(&cand.title) {
            continue;
        }
        if target_duration_ms > 0
            && cand.duration_ms > 0
            && target_duration_ms.abs_diff(cand.duration_ms) > PLAYLIST_IMPORT_DURATION_TOLERANCE_MS
        {
            continue;
        }

        let cand_title = normalize_title_for_lyrics(&cand.title).to_lowercase();
        let title_score = text_similarity_score(&target_title_lower, &cand_title);
        if title_score <= 0 {
            continue;
        }

        let cand_artist = normalize_artist_for_lyrics(&cand.artist).to_lowercase();
        let artist_score = if target_artist_lower.is_empty() {
            0
        } else {
            let score = text_similarity_score(&target_artist_lower, &cand_artist);
            if score <= 0 {
                continue;
            }
            score
        };

        let duration_bonus = if target_duration_ms > 0 && cand.duration_ms > 0 {
            let diff = target_duration_ms.abs_diff(cand.duration_ms);
            i64::try_from((PLAYLIST_IMPORT_DURATION_TOLERANCE_MS - diff) / 1_000).unwrap_or(0)
        } else {
            0
        };

        let total_score = title_score * 2 + artist_score + duration_bonus;
        if best
            .as_ref()
            .is_none_or(|(_, best_score)| total_score > *best_score)
        {
            best = Some((cand.clone(), total_score));
        }
    }

    best.map(|(track, _)| track)
}

fn build_innertube_browse_payload(browse_id: &str) -> String {
    let client = InnerTubeClient::Web;
    json!({
        "browseId": browse_id,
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

fn build_innertube_playlist_next_payload(playlist_id: &str) -> String {
    let client = InnerTubeClient::Web;
    json!({
        "playlistId": playlist_id,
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

fn parse_youtube_playlist_response(
    body: &str,
) -> Result<(Option<String>, Vec<Track>), PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse YouTube playlist JSON: {err}"),
            recoverable: true,
        })?;

    let title = extract_youtube_playlist_title(&root);
    let mut tracks = Vec::new();
    collect_youtube_playlist_tracks(&root, &mut tracks);
    Ok((title, tracks))
}

fn extract_youtube_playlist_title(root: &Value) -> Option<String> {
    let header_candidates = [
        root.pointer("/header/playlistHeaderRenderer/title"),
        root.pointer("/header/musicDetailHeaderRenderer/title"),
        root.pointer(
            "/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer/title",
        ),
        root.pointer("/metadata/playlistMetadataRenderer/title"),
        root.pointer("/contents/twoColumnWatchNextResults/playlist/playlist/title"),
    ];

    for cand in header_candidates.into_iter().flatten() {
        if let Some(s) = cand.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        if let Some(s) = extract_text(cand).filter(|s| !s.is_empty()) {
            return Some(s);
        }
    }
    None
}

fn collect_youtube_playlist_tracks(value: &Value, tracks: &mut Vec<Track>) {
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map.get("playlistVideoRenderer").and_then(Value::as_object) {
                if let Some(track) = parse_playlist_video_renderer(renderer) {
                    tracks.push(track);
                }
                return;
            }
            if let Some(renderer) = map
                .get("musicResponsiveListItemRenderer")
                .and_then(Value::as_object)
            {
                if let Some(track) = parse_music_responsive_list_item_renderer(renderer) {
                    tracks.push(track);
                }
                return;
            }
            if let Some(renderer) = map
                .get("playlistPanelVideoRenderer")
                .and_then(Value::as_object)
            {
                if let Some(track) = parse_playlist_panel_video_renderer(renderer) {
                    tracks.push(track);
                }
                return;
            }
            for child in map.values() {
                collect_youtube_playlist_tracks(child, tracks);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_youtube_playlist_tracks(item, tracks);
            }
        }
        _ => {}
    }
}

fn parse_playlist_video_renderer(renderer: &serde_json::Map<String, Value>) -> Option<Track> {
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
        .get("shortBylineText")
        .and_then(extract_text)
        .or_else(|| renderer.get("longBylineText").and_then(extract_text))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let duration_ms = renderer
        .get("lengthSeconds")
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|s| s.saturating_mul(1_000))
        .or_else(|| {
            renderer
                .get("lengthText")
                .and_then(extract_text)
                .and_then(|s| parse_duration_text_ms(&s))
        })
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
        explicit: false,
    })
}

fn parse_music_responsive_list_item_renderer(
    renderer: &serde_json::Map<String, Value>,
) -> Option<Track> {
    let external_id = extract_music_item_video_id(renderer)?;

    let flex_columns = renderer.get("flexColumns").and_then(Value::as_array)?;
    let title = flex_columns
        .first()
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;

    let subtitle = flex_columns
        .get(1)
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
        .unwrap_or_default();

    let mut artist = String::new();
    let mut duration_ms = 0u64;
    for segment in subtitle
        .split(" • ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(ms) = parse_duration_text_ms(segment) {
            duration_ms = ms;
        } else if artist.is_empty() {
            artist = segment.to_string();
        }
    }
    if artist.is_empty() {
        artist = "Unknown Artist".to_string();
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
        .and_then(|t| t.get("musicThumbnailRenderer"))
        .and_then(|m| m.get("thumbnail"))
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|list| list.last())
        .and_then(|item| item.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToString::to_string);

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
        explicit: false,
    })
}

fn extract_music_item_video_id(renderer: &serde_json::Map<String, Value>) -> Option<String> {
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

fn format_display_title(cand: &ExternalTrackCandidate) -> String {
    if cand.artist.is_empty() {
        cand.title.clone()
    } else {
        format!("{} - {}", cand.artist, cand.title)
    }
}

fn rate_limited_youtube(response: &HttpResponse) -> PlaybackError {
    PlaybackError::RateLimited {
        provider: ProviderId::YouTube,
        retry_after_ms: parse_retry_after_ms(response),
        recoverable: true,
    }
}

fn youtube_http_error(status: u16, endpoint: &str) -> PlaybackError {
    if matches!(status, 403 | 404) {
        PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("YouTube /{endpoint} returned HTTP {status}"),
            recoverable: true,
        }
    } else {
        PlaybackError::NetworkUnavailable {
            detail: format!("YouTube /{endpoint} returned HTTP {status}"),
            recoverable: true,
        }
    }
}

fn invalid_url_error(detail: &str) -> PlaybackError {
    PlaybackError::SourceResolutionFailed {
        provider: ProviderId::YouTube,
        detail: detail.to_string(),
        recoverable: true,
    }
}

fn is_youtube_host(host: &str) -> bool {
    matches!(
        host,
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com"
    )
}

fn is_spotify_host(host: &str) -> bool {
    host == "open.spotify.com"
}

fn extract_query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn extract_spotify_playlist_id(path: &str) -> Option<&str> {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match segments.as_slice() {
        ["playlist", id] => Some(id),
        ["embed", "playlist", id] => Some(id),
        [intl, "playlist", id] if intl.starts_with("intl-") => Some(id),
        _ => None,
    }
}

fn is_valid_playlist_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    use crate::domain::{SearchResult, StreamSource};
    use crate::storage::SqliteMetadataStore;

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
        fn get(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra HTTP GET")
        }

        fn post(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra HTTP POST")
        }
    }

    struct StubAudioSource {
        results: HashMap<String, Vec<Track>>,
    }

    impl StubAudioSource {
        fn new(results: HashMap<String, Vec<Track>>) -> Self {
            Self { results }
        }
    }

    impl AudioSourceProvider for StubAudioSource {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }

        fn search(&self, query: &str) -> Result<SearchResult, PlaybackError> {
            let key = query.to_lowercase();
            let tracks = self.results.get(&key).cloned().unwrap_or_default();
            Ok(SearchResult {
                tracks,
                artists: Vec::new(),
                albums: Vec::new(),
            })
        }

        fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            Err(PlaybackError::StreamExpired {
                track_id: track_id.clone(),
                recoverable: true,
            })
        }
    }

    fn yt_track(id: &str, title: &str, artist: &str, duration_ms: u64) -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: id.to_string(),
            },
            title: title.to_string(),
            artist: artist.to_string(),
            album: None,
            duration_ms,
            artwork_url: None,
            explicit: false,
        }
    }

    fn ok_response(body: &str) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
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
    fn parse_playlist_url_supports_youtube_music_watch_and_spotify_variants() {
        assert_eq!(
            parse_playlist_url("https://www.youtube.com/playlist?list=PL123_abc").unwrap(),
            PlaylistUrlSource::YouTube {
                list_id: "PL123_abc".to_string()
            }
        );
        assert_eq!(
            parse_playlist_url("https://music.youtube.com/playlist?list=OLAK5uy_xyz&si=1").unwrap(),
            PlaylistUrlSource::YouTube {
                list_id: "OLAK5uy_xyz".to_string()
            }
        );
        assert_eq!(
            parse_playlist_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDPL999").unwrap(),
            PlaylistUrlSource::YouTube {
                list_id: "RDPL999".to_string()
            }
        );
        assert_eq!(
            parse_playlist_url("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc")
                .unwrap(),
            PlaylistUrlSource::Spotify {
                playlist_id: "37i9dQZF1DXcBWIGoYBM5M".to_string()
            }
        );
        assert_eq!(
            parse_playlist_url(
                "https://open.spotify.com/intl-es/playlist/37i9dQZF1DXcBWIGoYBM5M?si=xyz"
            )
            .unwrap(),
            PlaylistUrlSource::Spotify {
                playlist_id: "37i9dQZF1DXcBWIGoYBM5M".to_string()
            }
        );

        assert!(parse_playlist_url("").is_err());
        assert!(parse_playlist_url("ftp://youtube.com/playlist?list=PL1").is_err());
        assert!(parse_playlist_url("https://example.com/playlist?list=PL1").is_err());
        assert!(parse_playlist_url("https://open.spotify.com/track/123").is_err());
        assert!(parse_playlist_url("https://www.youtube.com/playlist").is_err());
    }

    #[test]
    fn imports_youtube_browse_and_falls_back_to_next_with_dedup() {
        let store = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let audio = Arc::new(StubAudioSource::new(HashMap::new()));

        let browse_json = r#"{
            "header": {
                "playlistHeaderRenderer": {
                    "title": {"simpleText": "My YouTube Mix"}
                }
            },
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "playlistVideoRenderer": {
                                            "videoId": "v1",
                                            "title": {"runs": [{"text": "Song One"}]},
                                            "shortBylineText": {"runs": [{"text": "Artist A"}]},
                                            "lengthSeconds": "180",
                                            "thumbnail": {"thumbnails": [{"url": "https://img/1.jpg"}]}
                                        }
                                    }, {
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": {"videoId": "v2"},
                                            "flexColumns": [
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Song Two"}]}}},
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Artist B • 3:30"}]}}}
                                            ]
                                        }
                                    }, {
                                        "playlistVideoRenderer": {
                                            "videoId": "v1",
                                            "title": {"simpleText": "Song One (Duplicate)"},
                                            "shortBylineText": {"simpleText": "Artist A"}
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        }"#;

        let http_browse = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            browse_json,
        )]));
        let importer = PublicPlaylistImporter::with_base_urls(
            http_browse.clone(),
            audio.clone(),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );

        let report = importer
            .import_url("https://www.youtube.com/playlist?list=PL_ABC", 1_000)
            .unwrap();
        assert_eq!(report.source_name, "YouTube");
        assert_eq!(report.playlist.name, "My YouTube Mix");
        assert_eq!(report.total_found, 3);
        assert_eq!(report.imported_count, 2);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.not_found_count, 0);
        assert_eq!(report.playlist.track_ids.len(), 2);

        let reqs = http_browse.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].url, "https://yt.test/youtubei/v1/browse");

        // Fallback to /next when /browse fails
        let next_json = r#"{
            "contents": {
                "twoColumnWatchNextResults": {
                    "playlist": {
                        "playlist": {
                            "title": "Next Fallback Playlist",
                            "contents": [{
                                "playlistPanelVideoRenderer": {
                                    "videoId": "v3",
                                    "title": {"simpleText": "Panel Song"},
                                    "longBylineText": {"runs": [{"text": "Artist C • Album C • 2024"}]},
                                    "lengthText": {"simpleText": "4:00"}
                                }
                            }]
                        }
                    }
                }
            }
        }"#;
        let http_next = Arc::new(MockHttpClient::with_responses(vec![
            status_response(404),
            ok_response(next_json),
        ]));
        let importer_next = PublicPlaylistImporter::with_base_urls(
            http_next.clone(),
            audio,
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );
        let report_next = importer_next
            .import_url("https://music.youtube.com/playlist?list=PL_NEXT", 2_000)
            .unwrap();
        assert_eq!(report_next.playlist.name, "Next Fallback Playlist");
        assert_eq!(report_next.imported_count, 1);
        assert_eq!(http_next.recorded_requests().len(), 2);
        assert_eq!(
            http_next.recorded_requests()[1].url,
            "https://yt.test/youtubei/v1/next"
        );
        assert_eq!(store.list_playlists().unwrap().len(), 2);
    }

    #[test]
    fn imports_spotify_public_embed_matches_deduplicates_and_reports_not_found_and_private() {
        let store = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let mut search_map = HashMap::new();
        search_map.insert(
            "daft punk instant crush".to_string(),
            vec![
                yt_track("mix-1", "Instant Crush Megamix", "Daft Punk", 337_000),
                yt_track(
                    "yt-ic",
                    "Instant Crush (Official Video)",
                    "Daft Punk - Topic",
                    337_000,
                ),
            ],
        );
        search_map.insert(
            "unknown artist missing track".to_string(),
            vec![yt_track(
                "wrong-dur",
                "Missing Track",
                "Unknown Artist",
                60_000,
            )],
        );
        let audio = Arc::new(StubAudioSource::new(search_map));

        let embed_html = r#"<html><head></head><body>
            <script id="__NEXT_DATA__" type="application/json">
            {
                "props": {
                    "pageProps": {
                        "state": {
                            "data": {
                                "entity": {
                                    "name": "Electronic Favorites",
                                    "trackList": [
                                        {"title": "Instant Crush", "subtitle": "Daft Punk", "duration": 337000},
                                        {"title": "Instant Crush (Remastered)", "subtitle": "Daft Punk", "duration": 337000},
                                        {"title": "Missing Track", "subtitle": "Unknown Artist", "duration": 200000}
                                    ]
                                }
                            }
                        }
                    }
                }
            }
            </script>
        </body></html>"#;

        let http_ok = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            embed_html,
        )]));
        let importer = PublicPlaylistImporter::with_base_urls(
            http_ok.clone(),
            audio.clone(),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );

        let report = importer
            .import_url("https://open.spotify.com/playlist/SP123?si=xyz", 3_000)
            .unwrap();
        assert_eq!(report.source_name, "Spotify");
        assert_eq!(report.playlist.name, "Electronic Favorites");
        assert_eq!(report.total_found, 3);
        assert_eq!(report.imported_count, 1);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.not_found_count, 1);
        assert_eq!(
            report.not_found_titles,
            vec!["Unknown Artist - Missing Track".to_string()]
        );
        assert_eq!(report.playlist.track_ids.len(), 1);
        assert_eq!(report.playlist.track_ids[0].external_id, "yt-ic");
        assert_eq!(
            http_ok.recorded_requests()[0].url,
            "https://spotify.test/embed/playlist/SP123"
        );

        // Private / unavailable Spotify playlist returns clear SourceResolutionFailed
        let http_private = Arc::new(MockHttpClient::with_responses(vec![status_response(404)]));
        let importer_private = PublicPlaylistImporter::with_base_urls(
            http_private,
            audio.clone(),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );
        let err = importer_private
            .import_url("https://open.spotify.com/playlist/PRIVATE1", 4_000)
            .unwrap_err();
        match err {
            PlaybackError::SourceResolutionFailed { detail, .. } => {
                assert!(detail.to_lowercase().contains("private"));
            }
            other => panic!("expected SourceResolutionFailed, got {other:?}"),
        }

        // Spotify embed missing __NEXT_DATA__ or missing entity -> SourceResolutionFailed
        let http_no_next = Arc::new(MockHttpClient::with_responses(vec![
            ok_response("<html><body>No script</body></html>"),
            ok_response(
                r#"<html><script id="__NEXT_DATA__">{"props":{"pageProps":{}}}</script></html>"#,
            ),
            ok_response(r#"<html><script id="__NEXT_DATA__">{not json</script></html>"#),
            status_response(429),
            status_response(503),
        ]));
        let importer_edge = PublicPlaylistImporter::with_base_urls(
            http_no_next,
            audio,
            store,
            "https://yt.test",
            "https://spotify.test",
        );
        for _ in 0..3 {
            assert!(matches!(
                importer_edge.import_url("https://open.spotify.com/embed/playlist/SP999", 5_000),
                Err(PlaybackError::SourceResolutionFailed { .. })
            ));
        }
        assert!(matches!(
            importer_edge.import_url("https://open.spotify.com/playlist/SP999", 5_000),
            Err(PlaybackError::RateLimited { .. })
        ));
        assert!(matches!(
            importer_edge.import_url("https://open.spotify.com/playlist/SP999", 5_000),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));
    }

    struct FailingSearchAudioSource {
        err: PlaybackError,
    }

    impl AudioSourceProvider for FailingSearchAudioSource {
        fn provider_id(&self) -> ProviderId {
            ProviderId::YouTube
        }
        fn search(&self, _query: &str) -> Result<SearchResult, PlaybackError> {
            Err(self.err.clone())
        }
        fn resolve_stream(&self, track_id: &TrackId) -> Result<StreamSource, PlaybackError> {
            Err(PlaybackError::StreamExpired {
                track_id: track_id.clone(),
                recoverable: true,
            })
        }
    }

    #[test]
    fn covers_youtube_error_paths_renderers_and_spotify_search_edge_cases() {
        let store = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());

        // Exercise PublicPlaylistImporter::new
        let _default_importer = PublicPlaylistImporter::new(
            Arc::new(MockHttpClient::with_responses(Vec::new())),
            Arc::new(StubAudioSource::new(HashMap::new())),
            store.clone(),
        );

        // musicResponsiveListItemRenderer with overlay videoId + fixedColumns + musicDetailHeaderRenderer
        let yt_music_json = r#"{
            "header": {
                "musicEditablePlaylistDetailHeaderRenderer": {
                    "header": {
                        "musicDetailHeaderRenderer": {
                            "title": {"runs": [{"text": "YTM Edited"}]}
                        }
                    }
                }
            },
            "contents": [{
                "musicResponsiveListItemRenderer": {
                    "overlay": {"musicItemThumbnailOverlayRenderer": {"content": {"musicPlayButtonRenderer": {"playNavigationEndpoint": {"watchEndpoint": {"videoId": "ytm-1"}}}}}},
                    "flexColumns": [
                        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Alpha Song"}]}}},
                        {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Alpha Artist"}]}}}
                    ],
                    "fixedColumns": [
                        {"musicResponsiveListItemFixedColumnRenderer": {"text": {"simpleText": "2:45"}}}
                    ],
                    "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/a=w120-h120"}]}}}
                }
            }]
        }"#;
        let http_ytm = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            yt_music_json,
        )]));
        let imp_ytm = PublicPlaylistImporter::with_base_urls(
            http_ytm,
            Arc::new(StubAudioSource::new(HashMap::new())),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );
        let rep_ytm = imp_ytm
            .import_url("https://music.youtube.com/playlist?list=VL_PL1", 6_000)
            .unwrap();
        assert_eq!(rep_ytm.playlist.name, "YTM Edited");
        assert_eq!(rep_ytm.imported_count, 1);

        // Empty playlist on both /browse and /next -> SourceResolutionFailed; 429 on /browse -> RateLimited; 500 on both -> NetworkUnavailable
        let http_yt_errs = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(r#"{"contents":{}}"#),
            ok_response(r#"{"contents":{}}"#),
            status_response(429),
            status_response(500),
            status_response(502),
        ]));
        let imp_yt_errs = PublicPlaylistImporter::with_base_urls(
            http_yt_errs,
            Arc::new(StubAudioSource::new(HashMap::new())),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );
        assert!(matches!(
            imp_yt_errs.import_url("https://www.youtube.com/playlist?list=EMPTY1", 6_100),
            Err(PlaybackError::SourceResolutionFailed { .. })
        ));
        assert!(matches!(
            imp_yt_errs.import_url("https://www.youtube.com/playlist?list=RL1", 6_200),
            Err(PlaybackError::RateLimited { .. })
        ));
        assert!(matches!(
            imp_yt_errs.import_url("https://www.youtube.com/playlist?list=ERR500", 6_300),
            Err(PlaybackError::NetworkUnavailable { .. })
        ));

        // Spotify search returning same matched YouTube ID for two different track titles -> skipped_count = 1
        // plus Search SourceResolutionFailed -> not_found_count = 1
        let mut search_map = HashMap::new();
        let shared_match = yt_track("shared-yt", "First Version", "Artist X", 200_000);
        search_map.insert(
            "artist x first version".to_string(),
            vec![shared_match.clone()],
        );
        search_map.insert(
            "artist x first version acoustic".to_string(),
            vec![shared_match],
        );
        let embed_dup_match = r#"<html><script id="__NEXT_DATA__">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Dup Match","trackList":[{"title":"First Version","subtitle":"Artist X","duration":200000},{"title":"First Version Acoustic","subtitle":"Artist X","duration":200000},{"title":"No Artist Match","subtitle":"","duration":0}]}}}}}}</script></html>"#;
        let http_sp = Arc::new(MockHttpClient::with_responses(vec![
            ok_response(embed_dup_match),
            ok_response(embed_dup_match),
        ]));
        let imp_sp = PublicPlaylistImporter::with_base_urls(
            http_sp.clone(),
            Arc::new(StubAudioSource::new(search_map)),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );
        let rep_sp = imp_sp
            .import_url("https://open.spotify.com/playlist/SPDUP", 7_000)
            .unwrap();
        assert_eq!(rep_sp.imported_count, 1);
        assert_eq!(rep_sp.skipped_count, 1);
        assert_eq!(rep_sp.not_found_count, 1);
        assert_eq!(rep_sp.not_found_titles, vec!["No Artist Match".to_string()]);

        // Search returning SourceResolutionFailed counts as not_found, whereas RateLimited propagates
        let imp_sp_src_fail = PublicPlaylistImporter::with_base_urls(
            http_sp,
            Arc::new(FailingSearchAudioSource {
                err: PlaybackError::SourceResolutionFailed {
                    provider: ProviderId::YouTube,
                    detail: "no results".to_string(),
                    recoverable: true,
                },
            }),
            store.clone(),
            "https://yt.test",
            "https://spotify.test",
        );
        let rep_nf = imp_sp_src_fail
            .import_url("https://open.spotify.com/playlist/SPNF", 7_100)
            .unwrap();
        assert_eq!(rep_nf.not_found_count, 3);

        let http_sp_rl = Arc::new(MockHttpClient::with_responses(vec![ok_response(
            embed_dup_match,
        )]));
        let imp_sp_rl = PublicPlaylistImporter::with_base_urls(
            http_sp_rl,
            Arc::new(FailingSearchAudioSource {
                err: PlaybackError::RateLimited {
                    provider: ProviderId::YouTube,
                    retry_after_ms: Some(1_000),
                    recoverable: true,
                },
            }),
            store,
            "https://yt.test",
            "https://spotify.test",
        );
        assert!(matches!(
            imp_sp_rl.import_url("https://open.spotify.com/playlist/SPRL", 7_200),
            Err(PlaybackError::RateLimited { .. })
        ));
    }
}
