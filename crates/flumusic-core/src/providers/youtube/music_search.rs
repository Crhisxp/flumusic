use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::domain::{
    AlbumSearchItem, ArtistSearchItem, MusicSearchFilter, MusicSearchItemKind, MusicSearchResult,
    PlaybackError, PlaybackMediaMode, ProviderId, TopSearchResult, Track, TrackCounterpart,
    TrackId,
};
use crate::providers::artwork::{is_video_thumbnail_url, upgrade_square_artwork_url};
use crate::providers::http::HttpClient;
use crate::providers::lyrics::normalize::{
    fallback_non_empty, normalize_artist_for_lyrics, normalize_title_for_lyrics,
    text_similarity_score,
};

use super::artist::{
    browse_http_error, extract_music_item_video_id, extract_thumbnail_url,
    extract_year_from_subtitle, has_explicit_badge, indicates_single_or_ep, is_stats_segment,
    is_videos_section, upgrade_if_square,
};
use super::auth::{YouTubeAuthSession, YOUTUBE_MUSIC_ORIGIN};
use super::innertube::{
    build_innertube_request, extract_text, normalize_gl, normalize_hl, parse_duration_text_ms,
    InnerTubeClient, INNERTUBE_SEARCH_PATH,
};
use super::radio::{is_blocked_combined_title, YOUTUBE_MUSIC_BASE_URL};
use super::resilience::rate_limited_error;
use super::AudioSourceProvider;

/// InnerTube `WEB_REMIX` search `params` filter targeting songs.
pub const MUSIC_SEARCH_SONGS_PARAMS: &str = "EgWKAQIIAWoKEAkQChADEAUQBA%3D%3D";

/// InnerTube `WEB_REMIX` search `params` filter targeting artists.
pub const MUSIC_SEARCH_ARTISTS_PARAMS: &str = "EgWKAQIgAWoKEAkQChADEAUQBA%3D%3D";

/// InnerTube `WEB_REMIX` search `params` filter targeting albums.
pub const MUSIC_SEARCH_ALBUMS_PARAMS: &str = "EgWKAQIYAWoKEAkQChADEAUQBA%3D%3D";

/// InnerTube `WEB_REMIX` search `params` filter targeting videos.
pub const MUSIC_SEARCH_VIDEOS_PARAMS: &str = "EgWKAQIQAWoKEAkQChADEAUQBA%3D%3D";

/// Short connect/read timeout (4 seconds) for YouTube Music search requests.
pub const DEFAULT_MUSIC_SEARCH_TIMEOUT_MS: u64 = 4_000;

/// Default in-memory TTL (5 minutes) for cached YouTube Music search results.
pub const DEFAULT_MUSIC_SEARCH_CACHE_TTL_MS: u64 = 5 * 60 * 1_000;

/// Maximum number of search queries retained in the in-memory search cache.
pub const MAX_MUSIC_SEARCH_CACHE_ENTRIES: usize = 64;

/// Maximum duration delta (ms) accepted when matching a Song <-> Video counterpart.
pub const COUNTERPART_DURATION_TOLERANCE_MS: u64 = 45_000;

pub(crate) const MUSIC_VIDEO_TYPE_ATV: &str = "MUSIC_VIDEO_TYPE_ATV";
pub(crate) const MUSIC_VIDEO_TYPE_OMV: &str = "MUSIC_VIDEO_TYPE_OMV";
pub(crate) const MUSIC_VIDEO_TYPE_UGC: &str = "MUSIC_VIDEO_TYPE_UGC";
pub(crate) const MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC: &str =
    "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC";

const DEFAULT_SEARCH_HL: &str = "en";
const DEFAULT_SEARCH_GL: &str = "US";

/// Returns the InnerTube `WEB_REMIX` `/youtubei/v1/search` `params` value for `filter`.
pub fn music_search_params(filter: MusicSearchFilter) -> Option<&'static str> {
    match filter {
        MusicSearchFilter::All => None,
        MusicSearchFilter::Songs => Some(MUSIC_SEARCH_SONGS_PARAMS),
        MusicSearchFilter::Artists => Some(MUSIC_SEARCH_ARTISTS_PARAMS),
        MusicSearchFilter::Albums => Some(MUSIC_SEARCH_ALBUMS_PARAMS),
        MusicSearchFilter::Videos => Some(MUSIC_SEARCH_VIDEOS_PARAMS),
    }
}

/// Parses a POSIX/BCP-47 locale tag (e.g. `es_MX.UTF-8`, `en-US`, `pt_BR`) into a
/// consistent `(hl, gl)` pair (`2-letter lowercase language`, `2-letter uppercase region`).
fn parse_locale_hl_gl(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_encoding = trimmed.split(['.', '@']).next().unwrap_or("").trim();
    if without_encoding.is_empty()
        || without_encoding.eq_ignore_ascii_case("c")
        || without_encoding.eq_ignore_ascii_case("posix")
    {
        return None;
    }
    let mut parts = without_encoding.split(['_', '-']).filter(|p| !p.is_empty());
    let lang = parts.next()?;
    let region = parts.next()?;
    if lang.len() != 2
        || !lang.bytes().all(|b| b.is_ascii_alphabetic())
        || region.len() != 2
        || !region.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    Some((lang.to_ascii_lowercase(), region.to_ascii_uppercase()))
}

/// Resolves a consistent `(hl, gl)` pair from the process locale environment,
/// falling back cleanly to `("en", "US")` when unset or non-regional (`C`/`POSIX`).
fn resolve_search_locale() -> (String, String) {
    for var in ["FLUMUSIC_LOCALE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            if let Some(pair) = parse_locale_hl_gl(&val) {
                return pair;
            }
        }
    }
    (DEFAULT_SEARCH_HL.to_string(), DEFAULT_SEARCH_GL.to_string())
}

fn format_accept_language(hl: &str, gl: &str) -> String {
    if hl.eq_ignore_ascii_case("en") {
        format!("{hl}-{gl},{hl};q=0.9")
    } else {
        format!("{hl}-{gl},{hl};q=0.9,en;q=0.8")
    }
}

/// Builds an InnerTube `WEB_REMIX` `/youtubei/v1/search` JSON payload for `query` and `filter`
/// using a consistent regional `(hl, gl)` locale context.
pub fn build_music_search_payload(query: &str, filter: MusicSearchFilter) -> String {
    let (hl, gl) = resolve_search_locale();
    build_music_search_payload_with_locale(query, filter, &hl, &gl)
}

/// Builds an InnerTube `WEB_REMIX` `/youtubei/v1/search` JSON payload with explicit `hl` and `gl`.
pub fn build_music_search_payload_with_locale(
    query: &str,
    filter: MusicSearchFilter,
    hl: &str,
    gl: &str,
) -> String {
    let client = InnerTubeClient::WebRemix;
    let normalized_hl = normalize_hl(hl);
    let normalized_gl = normalize_gl(gl);

    let mut root = serde_json::Map::new();
    root.insert("query".to_string(), json!(query.trim()));
    if let Some(params) = music_search_params(filter) {
        root.insert("params".to_string(), json!(params));
    }
    root.insert(
        "context".to_string(),
        json!({
            "client": {
                "clientName": client.client_name(),
                "clientVersion": client.client_version(),
                "hl": normalized_hl,
                "gl": normalized_gl
            }
        }),
    );
    Value::Object(root).to_string()
}

/// Parses a YouTube Music InnerTube `WEB_REMIX` `/youtubei/v1/search` response into [`MusicSearchResult`].
pub fn parse_music_search_response(
    body: &str,
    filter: MusicSearchFilter,
) -> Result<MusicSearchResult, PlaybackError> {
    let mut parsed = parse_music_search_internal(body, filter)?;
    if matches!(filter, MusicSearchFilter::All | MusicSearchFilter::Songs) {
        sort_song_candidates_by_studio_priority(&mut parsed.song_candidates);
    }
    Ok(finalize_parsed_music_search(parsed, filter, None))
}

struct ParsedMusicSearch {
    top_result: Option<TopSearchResult>,
    top_result_music_video_type: Option<String>,
    song_candidates: Vec<SongSearchCandidate>,
    artists: Vec<ArtistSearchItem>,
    albums: Vec<AlbumSearchItem>,
    videos: Vec<Track>,
}

fn parse_music_search_internal(
    body: &str,
    filter: MusicSearchFilter,
) -> Result<ParsedMusicSearch, PlaybackError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| PlaybackError::SourceResolutionFailed {
            provider: ProviderId::YouTube,
            detail: format!("failed to parse music /search JSON: {err}"),
            recoverable: true,
        })?;

    let mut state = SearchParseState::default();
    collect_music_search_sections(&root, filter, &mut state);

    Ok(ParsedMusicSearch {
        top_result: state.top_result,
        top_result_music_video_type: state.top_result_music_video_type,
        song_candidates: state.songs,
        artists: state.artists,
        albums: state.albums,
        videos: state.videos,
    })
}

fn finalize_parsed_music_search(
    parsed: ParsedMusicSearch,
    filter: MusicSearchFilter,
    query: Option<&str>,
) -> MusicSearchResult {
    let top_result = if filter == MusicSearchFilter::All {
        select_smart_top_result(
            parsed.top_result,
            parsed.top_result_music_video_type.as_deref(),
            &parsed.song_candidates,
            &parsed.artists,
            query,
        )
    } else {
        parsed.top_result
    };

    let songs: Vec<Track> = parsed
        .song_candidates
        .into_iter()
        .map(|candidate| candidate.track)
        .collect();

    MusicSearchResult {
        top_result,
        songs,
        artists: parsed.artists,
        albums: parsed.albums,
        videos: parsed.videos,
    }
}

fn merge_all_and_songs_results(
    all_parsed: ParsedMusicSearch,
    songs_parsed: ParsedMusicSearch,
    query: &str,
) -> MusicSearchResult {
    let mut merged_candidates = Vec::with_capacity(
        songs_parsed
            .song_candidates
            .len()
            .saturating_add(all_parsed.song_candidates.len()),
    );
    let mut seen_song_ids = HashSet::new();

    // Filtered `Songs` is the primary source of studio tracks in `All` mode.
    for candidate in songs_parsed
        .song_candidates
        .into_iter()
        .chain(all_parsed.song_candidates)
    {
        let vid = candidate.track.id.external_id.trim().to_string();
        if !vid.is_empty() && seen_song_ids.insert(vid) {
            merged_candidates.push(candidate);
        }
    }

    sort_song_candidates_by_studio_priority(&mut merged_candidates);

    let merged = ParsedMusicSearch {
        top_result: all_parsed.top_result,
        top_result_music_video_type: all_parsed.top_result_music_video_type,
        song_candidates: merged_candidates,
        artists: all_parsed.artists,
        albums: all_parsed.albums,
        videos: all_parsed.videos,
    };

    finalize_parsed_music_search(merged, MusicSearchFilter::All, Some(query))
}

type MusicSearchCacheKey = (String, u8, String, String, bool);

struct CachedMusicSearchEntry {
    result: MusicSearchResult,
    expires_at_epoch_ms: u64,
    last_used_seq: u64,
}

/// Resolves YouTube Music searches (`WEB_REMIX`) with filters, artist avatars,
/// optional `SAPISIDHASH` authentication, dynamic `(hl, gl)` locale, bounded in-memory
/// caching, stale-generation dropping, clean fallback to [`AudioSourceProvider::search`],
/// and Song <-> Video counterpart matching.
pub struct MusicSearchResolver {
    http: Arc<dyn HttpClient>,
    audio_source: Arc<dyn AudioSourceProvider>,
    music_base_url: String,
    locale_override: RwLock<Option<(String, String)>>,
    cache: Mutex<HashMap<MusicSearchCacheKey, CachedMusicSearchEntry>>,
    cache_ttl_ms: u64,
    cache_seq: AtomicU64,
    search_generation: AtomicU64,
}

impl MusicSearchResolver {
    /// Creates a [`MusicSearchResolver`] targeting [`YOUTUBE_MUSIC_BASE_URL`].
    pub fn new(http: Arc<dyn HttpClient>, audio_source: Arc<dyn AudioSourceProvider>) -> Self {
        Self::with_base_url(http, audio_source, YOUTUBE_MUSIC_BASE_URL)
    }

    /// Creates a [`MusicSearchResolver`] targeting a custom `music_base_url`.
    pub fn with_base_url(
        http: Arc<dyn HttpClient>,
        audio_source: Arc<dyn AudioSourceProvider>,
        music_base_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            audio_source,
            music_base_url: music_base_url.into().trim_end_matches('/').to_string(),
            locale_override: RwLock::new(None),
            cache: Mutex::new(HashMap::new()),
            cache_ttl_ms: DEFAULT_MUSIC_SEARCH_CACHE_TTL_MS,
            cache_seq: AtomicU64::new(1),
            search_generation: AtomicU64::new(0),
        }
    }

    /// Overrides the `(hl, gl)` locale sent to InnerTube `/search`.
    pub fn with_locale(self, hl: impl Into<String>, gl: impl Into<String>) -> Self {
        self.set_locale(&hl.into(), &gl.into());
        self
    }

    /// Updates the `(hl, gl)` locale dynamically and invalidates cached results on change.
    pub fn set_locale(&self, hl: &str, gl: &str) {
        let normalized = (normalize_hl(hl), normalize_gl(gl));
        let mut guard = self
            .locale_override
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.as_ref() != Some(&normalized) {
            *guard = Some(normalized);
            drop(guard);
            self.invalidate_cache();
        }
    }

    /// Clears all in-memory cached search results (e.g. after auth cookie or region changes).
    pub fn invalidate_cache(&self) {
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clear();
    }

    fn now_epoch_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }

    fn filter_key(filter: MusicSearchFilter) -> u8 {
        match filter {
            MusicSearchFilter::All => 0,
            MusicSearchFilter::Songs => 1,
            MusicSearchFilter::Artists => 2,
            MusicSearchFilter::Albums => 3,
            MusicSearchFilter::Videos => 4,
        }
    }

    fn effective_locale(&self) -> (String, String) {
        self.locale_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .unwrap_or_else(resolve_search_locale)
    }

    fn execute_web_remix_search(
        &self,
        query: &str,
        filter: MusicSearchFilter,
        hl: &str,
        gl: &str,
        auth: Option<&YouTubeAuthSession>,
    ) -> Result<ParsedMusicSearch, PlaybackError> {
        let payload = build_music_search_payload_with_locale(query, filter, hl, gl);
        let mut request = build_innertube_request(
            &self.music_base_url,
            INNERTUBE_SEARCH_PATH,
            InnerTubeClient::WebRemix,
            payload,
        )
        .with_header("Accept-Language", format_accept_language(hl, gl))
        .with_timeouts(
            DEFAULT_MUSIC_SEARCH_TIMEOUT_MS,
            DEFAULT_MUSIC_SEARCH_TIMEOUT_MS,
        );

        if let Some(session) = auth {
            let now_secs = Self::now_epoch_ms() / 1_000;
            session.apply_headers(&mut request, YOUTUBE_MUSIC_ORIGIN, now_secs);
        }

        let response = self.http.send(&request)?;
        match response.status {
            429 => Err(rate_limited_error(ProviderId::YouTube, &response)),
            200 => parse_music_search_internal(&response.body, filter),
            status => Err(browse_http_error(status, &response)),
        }
    }

    /// Returns a warm cached [`MusicSearchResult`] immediately if present and unexpired,
    /// allowing callers (such as FFI `search_music`) to bypass concurrency limiters on cache hits.
    pub fn lookup_cached_search(
        &self,
        query: &str,
        filter: MusicSearchFilter,
        auth: Option<&YouTubeAuthSession>,
    ) -> Option<MusicSearchResult> {
        let trimmed = query.trim();
        if trimmed.is_empty() || self.cache_ttl_ms == 0 {
            return None;
        }
        let (hl, gl) = self.effective_locale();
        let now_ms = Self::now_epoch_ms();
        let cache_key = (
            trimmed.to_ascii_lowercase(),
            Self::filter_key(filter),
            hl,
            gl,
            auth.is_some(),
        );
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.get_mut(&cache_key) {
            if now_ms < entry.expires_at_epoch_ms {
                entry.last_used_seq = self.cache_seq.fetch_add(1, Ordering::Relaxed);
                return Some(entry.result.clone());
            }
            guard.remove(&cache_key);
        }
        None
    }

    /// Searches YouTube Music anonymously using `WEB_REMIX` (delegating to [`Self::search_music_with_auth`]).
    pub fn search_music(
        &self,
        query: &str,
        filter: MusicSearchFilter,
    ) -> Result<MusicSearchResult, PlaybackError> {
        self.search_music_with_auth(query, filter, None)
    }

    /// Searches YouTube Music using `WEB_REMIX` with optional `SAPISIDHASH` authentication,
    /// bounded in-memory caching, generation tracking, and fallback to `audio_source.search`.
    pub fn search_music_with_auth(
        &self,
        query: &str,
        filter: MusicSearchFilter,
        auth: Option<&YouTubeAuthSession>,
    ) -> Result<MusicSearchResult, PlaybackError> {
        self.search_music_internal(query, filter, auth, true)
    }

    fn search_music_internal(
        &self,
        query: &str,
        filter: MusicSearchFilter,
        auth: Option<&YouTubeAuthSession>,
        use_cache: bool,
    ) -> Result<MusicSearchResult, PlaybackError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(empty_music_search_result());
        }

        let (hl, gl) = self.effective_locale();
        let now_ms = Self::now_epoch_ms();
        let cache_key = (
            trimmed.to_ascii_lowercase(),
            Self::filter_key(filter),
            hl.clone(),
            gl.clone(),
            auth.is_some(),
        );

        if use_cache && self.cache_ttl_ms > 0 {
            let mut guard = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = guard.get_mut(&cache_key) {
                if now_ms < entry.expires_at_epoch_ms {
                    entry.last_used_seq = self.cache_seq.fetch_add(1, Ordering::Relaxed);
                    return Ok(entry.result.clone());
                }
                guard.remove(&cache_key);
            }
        }

        let generation = self.search_generation.fetch_add(1, Ordering::SeqCst) + 1;

        let result = if filter == MusicSearchFilter::All {
            self.search_music_all_parallel(trimmed, &hl, &gl, auth, generation)?
        } else {
            let mut web_remix_error: Option<PlaybackError> = None;
            let mut resolved_result: Option<MusicSearchResult> = None;
            match self.execute_web_remix_search(trimmed, filter, &hl, &gl, auth) {
                Ok(mut parsed) => {
                    if filter == MusicSearchFilter::Songs {
                        sort_song_candidates_by_studio_priority(&mut parsed.song_candidates);
                    }
                    let result = finalize_parsed_music_search(parsed, filter, Some(trimmed));
                    if has_music_search_content(&result) {
                        resolved_result = Some(result);
                    }
                }
                Err(err @ PlaybackError::RateLimited { .. }) => return Err(err),
                Err(err) => web_remix_error = Some(err),
            }

            if let Some(result) = resolved_result {
                result
            } else if self.search_generation.load(Ordering::Acquire) != generation {
                return Ok(empty_music_search_result());
            } else {
                self.fallback_search_music(trimmed, filter, web_remix_error)?
            }
        };

        if use_cache && self.cache_ttl_ms > 0 && has_music_search_content(&result) {
            let mut guard = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !guard.contains_key(&cache_key) && guard.len() >= MAX_MUSIC_SEARCH_CACHE_ENTRIES {
                guard.retain(|_, v| now_ms < v.expires_at_epoch_ms);
                if guard.len() >= MAX_MUSIC_SEARCH_CACHE_ENTRIES {
                    if let Some(lru_key) = guard
                        .iter()
                        .min_by_key(|(_, v)| v.last_used_seq)
                        .map(|(k, _)| k.clone())
                    {
                        guard.remove(&lru_key);
                    }
                }
            }
            guard.insert(
                cache_key,
                CachedMusicSearchEntry {
                    result: result.clone(),
                    expires_at_epoch_ms: now_ms.saturating_add(self.cache_ttl_ms),
                    last_used_seq: self.cache_seq.fetch_add(1, Ordering::Relaxed),
                },
            );
        }

        Ok(result)
    }

    fn search_music_all_parallel(
        &self,
        query: &str,
        hl: &str,
        gl: &str,
        auth: Option<&YouTubeAuthSession>,
        generation: u64,
    ) -> Result<MusicSearchResult, PlaybackError> {
        let (all_outcome, songs_outcome) = std::thread::scope(|scope| {
            let all_handle = scope.spawn(|| {
                self.execute_web_remix_search(query, MusicSearchFilter::All, hl, gl, auth)
            });
            let songs_handle = scope.spawn(|| {
                self.execute_web_remix_search(query, MusicSearchFilter::Songs, hl, gl, auth)
            });

            let all_res = all_handle.join().unwrap_or_else(|_| {
                Err(PlaybackError::NetworkUnavailable {
                    detail: "music /search All worker panicked".to_string(),
                    recoverable: true,
                })
            });
            let songs_res = songs_handle.join().unwrap_or_else(|_| {
                Err(PlaybackError::NetworkUnavailable {
                    detail: "music /search Songs worker panicked".to_string(),
                    recoverable: true,
                })
            });
            (all_res, songs_res)
        });

        match (all_outcome, songs_outcome) {
            (Err(err @ PlaybackError::RateLimited { .. }), _) => Err(err),
            (Ok(all_parsed), Ok(songs_parsed)) => {
                let merged = merge_all_and_songs_results(all_parsed, songs_parsed, query);
                if has_music_search_content(&merged) {
                    Ok(merged)
                } else if self.search_generation.load(Ordering::Acquire) != generation {
                    Ok(empty_music_search_result())
                } else {
                    self.fallback_search_music(query, MusicSearchFilter::All, None)
                }
            }
            (Ok(mut all_parsed), Err(_songs_err)) => {
                // Parallel `Songs` failure must never break `All`: degrade cleanly to `All`.
                sort_song_candidates_by_studio_priority(&mut all_parsed.song_candidates);
                let result =
                    finalize_parsed_music_search(all_parsed, MusicSearchFilter::All, Some(query));
                if has_music_search_content(&result) {
                    Ok(result)
                } else if self.search_generation.load(Ordering::Acquire) != generation {
                    Ok(empty_music_search_result())
                } else {
                    self.fallback_search_music(query, MusicSearchFilter::All, None)
                }
            }
            (Err(_all_err), Ok(mut songs_parsed)) => {
                sort_song_candidates_by_studio_priority(&mut songs_parsed.song_candidates);
                let result =
                    finalize_parsed_music_search(songs_parsed, MusicSearchFilter::All, Some(query));
                if has_music_search_content(&result) {
                    Ok(result)
                } else if self.search_generation.load(Ordering::Acquire) != generation {
                    Ok(empty_music_search_result())
                } else {
                    self.fallback_search_music(query, MusicSearchFilter::All, None)
                }
            }
            (Err(all_err), Err(songs_err)) => {
                if matches!(songs_err, PlaybackError::RateLimited { .. }) {
                    return Err(songs_err);
                }
                if self.search_generation.load(Ordering::Acquire) != generation {
                    return Ok(empty_music_search_result());
                }
                self.fallback_search_music(query, MusicSearchFilter::All, Some(all_err))
            }
        }
    }

    /// Finds a verified `Song` or `Video` counterpart for `track`.
    ///
    /// Returns `Ok(None)` cleanly if no verified match is found or if a network/rate-limit
    /// error occurs so active audio playback is never interrupted.
    pub fn resolve_track_counterpart(
        &self,
        track: &Track,
        target_mode: PlaybackMediaMode,
    ) -> Result<Option<TrackCounterpart>, PlaybackError> {
        let target_title =
            fallback_non_empty(&normalize_title_for_lyrics(&track.title), &track.title);
        if target_title.is_empty() {
            return Ok(None);
        }
        let target_artist =
            fallback_non_empty(&normalize_artist_for_lyrics(&track.artist), &track.artist);

        let query = if target_artist.is_empty() {
            target_title.clone()
        } else {
            format!("{target_artist} {target_title}")
        };

        let filter = match target_mode {
            PlaybackMediaMode::Video => MusicSearchFilter::Videos,
            PlaybackMediaMode::Song => MusicSearchFilter::Songs,
        };

        let Ok(result) = self.search_music_internal(&query, filter, None, false) else {
            return Ok(None);
        };

        let mut candidates = match target_mode {
            PlaybackMediaMode::Video => result.videos,
            PlaybackMediaMode::Song => result.songs,
        };
        if let Some(top_track) = result.top_result.and_then(|top| {
            let matches_mode = matches!(
                (target_mode, top.kind),
                (PlaybackMediaMode::Video, MusicSearchItemKind::Video)
                    | (PlaybackMediaMode::Song, MusicSearchItemKind::Song)
            );
            if matches_mode {
                top.track
            } else {
                None
            }
        }) {
            if !candidates
                .iter()
                .any(|c| c.id.external_id == top_track.id.external_id)
            {
                candidates.push(top_track);
            }
        }

        let Some(mut matched) =
            select_verified_counterpart(&candidates, track, &target_title, &target_artist)
        else {
            return Ok(None);
        };

        let video_thumbnail_url = match target_mode {
            PlaybackMediaMode::Video => Some(resolve_video_thumbnail_url(&matched)),
            PlaybackMediaMode::Song => {
                matched.artwork_url = matched.artwork_url.map(upgrade_if_square);
                None
            }
        };

        Ok(Some(TrackCounterpart {
            mode: target_mode,
            track: matched,
            video_thumbnail_url,
        }))
    }

    fn fallback_search_music(
        &self,
        query: &str,
        filter: MusicSearchFilter,
        web_remix_error: Option<PlaybackError>,
    ) -> Result<MusicSearchResult, PlaybackError> {
        if !matches!(
            filter,
            MusicSearchFilter::All | MusicSearchFilter::Songs | MusicSearchFilter::Videos
        ) {
            return match web_remix_error {
                Some(err) => Err(err),
                None => Ok(empty_music_search_result()),
            };
        }

        let fallback = match self.audio_source.search(query) {
            Ok(res) => res,
            Err(err) => {
                return match web_remix_error {
                    Some(primary_err) => Err(primary_err),
                    None => match err {
                        PlaybackError::RateLimited { .. } => Err(err),
                        _ => Ok(empty_music_search_result()),
                    },
                };
            }
        };

        let mut song_candidates = Vec::new();
        let mut videos = Vec::new();
        let mut seen_ids = HashSet::new();

        for mut track in fallback.tracks {
            let vid = track.id.external_id.trim().to_string();
            if vid.is_empty() || is_blocked_combined_title(&track.title) || !seen_ids.insert(vid) {
                continue;
            }
            if filter == MusicSearchFilter::Videos {
                videos.push(track);
            } else {
                track.artwork_url = track.artwork_url.map(upgrade_if_square);
                song_candidates.push(SongSearchCandidate {
                    track,
                    music_video_type: None,
                });
            }
        }

        if matches!(filter, MusicSearchFilter::All | MusicSearchFilter::Songs) {
            sort_song_candidates_by_studio_priority(&mut song_candidates);
        }
        let songs: Vec<Track> = song_candidates
            .into_iter()
            .map(|candidate| candidate.track)
            .collect();

        let top_result = if filter == MusicSearchFilter::All {
            promote_top_result(&songs, &[])
        } else {
            None
        };

        Ok(MusicSearchResult {
            top_result,
            songs,
            artists: Vec::new(),
            albums: Vec::new(),
            videos,
        })
    }
}

struct SongSearchCandidate {
    track: Track,
    music_video_type: Option<String>,
}

#[derive(Default)]
struct SearchParseState {
    top_result: Option<TopSearchResult>,
    top_result_music_video_type: Option<String>,
    songs: Vec<SongSearchCandidate>,
    seen_song_ids: HashSet<String>,
    artists: Vec<ArtistSearchItem>,
    seen_artist_keys: HashSet<String>,
    albums: Vec<AlbumSearchItem>,
    seen_album_ids: HashSet<String>,
    videos: Vec<Track>,
    seen_video_ids: HashSet<String>,
}

impl SearchParseState {
    fn push_song(&mut self, track: Track, music_video_type: Option<String>) {
        let vid = track.id.external_id.trim().to_string();
        if !vid.is_empty() && self.seen_song_ids.insert(vid) {
            self.songs.push(SongSearchCandidate {
                track,
                music_video_type,
            });
        }
    }

    fn push_video(&mut self, track: Track) {
        let vid = track.id.external_id.trim().to_string();
        if !vid.is_empty() && self.seen_video_ids.insert(vid) {
            self.videos.push(track);
        }
    }

    fn push_artist(&mut self, artist: ArtistSearchItem) {
        let key = artist
            .browse_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| format!("id:{id}"))
            .unwrap_or_else(|| format!("name:{}", artist.name.trim().to_ascii_lowercase()));
        if !artist.name.trim().is_empty() && self.seen_artist_keys.insert(key) {
            self.artists.push(artist);
        }
    }

    fn push_album(&mut self, album: AlbumSearchItem) {
        let bid = album.browse_id.trim().to_string();
        if !bid.is_empty() && self.seen_album_ids.insert(bid) {
            self.albums.push(album);
        }
    }
}

fn empty_music_search_result() -> MusicSearchResult {
    MusicSearchResult {
        top_result: None,
        songs: Vec::new(),
        artists: Vec::new(),
        albums: Vec::new(),
        videos: Vec::new(),
    }
}

fn has_music_search_content(result: &MusicSearchResult) -> bool {
    result.top_result.is_some()
        || !result.songs.is_empty()
        || !result.artists.is_empty()
        || !result.albums.is_empty()
        || !result.videos.is_empty()
}

fn make_song_top_result(song: &Track) -> TopSearchResult {
    let subtitle = match song.album.as_deref().filter(|a| !a.is_empty()) {
        Some(album) => format!("Song • {} • {album}", song.artist),
        None => format!("Song • {}", song.artist),
    };
    TopSearchResult {
        kind: MusicSearchItemKind::Song,
        title: song.title.clone(),
        subtitle,
        artwork_url: song.artwork_url.clone(),
        track: Some(song.clone()),
        artist: None,
        album: None,
    }
}

fn is_exact_artist_match(query: Option<&str>, artist_name: &str) -> bool {
    let Some(raw_query) = query.map(str::trim).filter(|q| !q.is_empty()) else {
        // Without a query string (e.g. standalone parse call), preserve an artist card.
        return true;
    };
    let norm_query = normalize_artist_for_lyrics(raw_query).to_lowercase();
    let norm_artist = normalize_artist_for_lyrics(artist_name).to_lowercase();
    if norm_query.is_empty() || norm_artist.is_empty() {
        return false;
    }
    norm_query == norm_artist || text_similarity_score(&norm_query, &norm_artist) >= 85
}

fn select_smart_top_result(
    raw_top: Option<TopSearchResult>,
    raw_top_music_video_type: Option<&str>,
    song_candidates: &[SongSearchCandidate],
    artists: &[ArtistSearchItem],
    query: Option<&str>,
) -> Option<TopSearchResult> {
    let first_atv = song_candidates
        .iter()
        .find(|candidate| candidate.music_video_type.as_deref() == Some(MUSIC_VIDEO_TYPE_ATV))
        .map(|candidate| &candidate.track);

    match raw_top {
        None => {
            if let Some(atv) = first_atv {
                return Some(make_song_top_result(atv));
            }
            let tracks: Vec<Track> = song_candidates.iter().map(|c| c.track.clone()).collect();
            promote_top_result(&tracks, artists)
        }
        Some(top) => {
            let keep_existing = match top.kind {
                MusicSearchItemKind::Artist => is_exact_artist_match(query, &top.title),
                MusicSearchItemKind::Song => raw_top_music_video_type == Some(MUSIC_VIDEO_TYPE_ATV),
                MusicSearchItemKind::Video | MusicSearchItemKind::Album => false,
            };
            if keep_existing {
                Some(top)
            } else if let Some(atv) = first_atv {
                Some(make_song_top_result(atv))
            } else {
                Some(top)
            }
        }
    }
}

fn promote_top_result(songs: &[Track], artists: &[ArtistSearchItem]) -> Option<TopSearchResult> {
    if let Some(song) = songs.first() {
        return Some(make_song_top_result(song));
    }

    if let Some(artist) = artists.first() {
        let subtitle = match artist.subscribers.as_deref().filter(|s| !s.is_empty()) {
            Some(subs) => format!("Artist • {subs}"),
            None => "Artist".to_string(),
        };
        return Some(TopSearchResult {
            kind: MusicSearchItemKind::Artist,
            title: artist.name.clone(),
            subtitle,
            artwork_url: artist.avatar_url.clone(),
            track: None,
            artist: Some(artist.clone()),
            album: None,
        });
    }

    None
}

fn collect_music_search_sections(
    value: &Value,
    filter: MusicSearchFilter,
    state: &mut SearchParseState,
) {
    match value {
        Value::Object(map) => {
            if let Some(card) = map.get("musicCardShelfRenderer").and_then(Value::as_object) {
                if state.top_result.is_none() {
                    if let Some((top, mvt)) = parse_card_shelf_top_result(card) {
                        state.top_result = Some(top);
                        state.top_result_music_video_type = mvt;
                    }
                }
                if let Some(contents) = card.get("contents").and_then(Value::as_array) {
                    for item in contents {
                        if let Some(renderer) = item
                            .get("musicResponsiveListItemRenderer")
                            .and_then(Value::as_object)
                        {
                            parse_responsive_search_item(renderer, "", filter, state);
                        }
                    }
                }
            }

            if let Some(shelf) = map.get("musicShelfRenderer").and_then(Value::as_object) {
                let section_title = shelf
                    .get("title")
                    .and_then(extract_text)
                    .unwrap_or_default();
                if let Some(contents) = shelf.get("contents").and_then(Value::as_array) {
                    for item in contents {
                        if let Some(renderer) = item
                            .get("musicResponsiveListItemRenderer")
                            .and_then(Value::as_object)
                        {
                            parse_responsive_search_item(renderer, &section_title, filter, state);
                        }
                    }
                }
            }

            for (key, child) in map {
                if key != "musicCardShelfRenderer" && key != "musicShelfRenderer" {
                    collect_music_search_sections(child, filter, state);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_music_search_sections(item, filter, state);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct EndpointMetadata {
    video_id: Option<String>,
    music_video_type: Option<String>,
    browse_id: Option<String>,
    page_type: Option<String>,
}

fn inspect_endpoint(endpoint: &Value, meta: &mut EndpointMetadata) {
    if let Some(watch) = endpoint.get("watchEndpoint") {
        if meta.video_id.is_none() {
            meta.video_id = watch
                .get("videoId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(ToString::to_string);
        }
        if meta.music_video_type.is_none() {
            meta.music_video_type = watch
                .pointer(
                    "/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType",
                )
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(ToString::to_string);
        }
    }

    if let Some(browse) = endpoint.get("browseEndpoint") {
        if meta.browse_id.is_none() {
            meta.browse_id = browse
                .get("browseId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(ToString::to_string);
        }
        if meta.page_type.is_none() {
            meta.page_type = browse
                .pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(ToString::to_string);
        }
    }
}

fn parse_card_shelf_top_result(
    renderer: &serde_json::Map<String, Value>,
) -> Option<(TopSearchResult, Option<String>)> {
    let title = renderer
        .get("title")
        .and_then(extract_text)
        .filter(|t| !t.is_empty())?;
    let subtitle = renderer
        .get("subtitle")
        .and_then(extract_text)
        .unwrap_or_default();

    let mut meta = EndpointMetadata::default();
    if let Some(on_tap) = renderer.get("onTap") {
        inspect_endpoint(on_tap, &mut meta);
    }
    if let Some(runs) = renderer
        .get("title")
        .and_then(|t| t.get("runs"))
        .and_then(Value::as_array)
    {
        for run in runs {
            if let Some(ep) = run.get("navigationEndpoint") {
                inspect_endpoint(ep, &mut meta);
            }
        }
    }
    if let Some(play_ep) = renderer
        .get("thumbnailOverlay")
        .or_else(|| renderer.get("overlay"))
        .and_then(|o| {
            o.pointer("/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint")
        })
    {
        inspect_endpoint(play_ep, &mut meta);
    }
    if let Some(buttons) = renderer.get("buttons").and_then(Value::as_array) {
        for btn in buttons {
            if let Some(cmd) = btn.pointer("/buttonRenderer/command") {
                inspect_endpoint(cmd, &mut meta);
            }
        }
    }

    let kind = classify_card_kind(&meta, &subtitle)?;
    let raw_thumb = renderer.get("thumbnail").and_then(extract_thumbnail_url);
    let artwork_url = match kind {
        MusicSearchItemKind::Song | MusicSearchItemKind::Artist | MusicSearchItemKind::Album => {
            raw_thumb.map(upgrade_if_square)
        }
        MusicSearchItemKind::Video => raw_thumb,
    };

    match kind {
        MusicSearchItemKind::Artist => {
            let subscribers = extract_subscribers_from_text(&subtitle);
            let artist = ArtistSearchItem {
                name: title.clone(),
                browse_id: meta.browse_id,
                avatar_url: artwork_url.clone(),
                subscribers,
            };
            Some((
                TopSearchResult {
                    kind,
                    title,
                    subtitle,
                    artwork_url,
                    track: None,
                    artist: Some(artist),
                    album: None,
                },
                meta.music_video_type,
            ))
        }
        MusicSearchItemKind::Album => {
            let browse_id = meta.browse_id?;
            let (artist, year, is_single) = parse_album_subtitle_metadata(&subtitle, "");
            let album = AlbumSearchItem {
                browse_id,
                title: title.clone(),
                artist,
                year,
                artwork_url: artwork_url.clone(),
                is_single,
            };
            Some((
                TopSearchResult {
                    kind,
                    title,
                    subtitle,
                    artwork_url,
                    track: None,
                    artist: None,
                    album: Some(album),
                },
                meta.music_video_type,
            ))
        }
        MusicSearchItemKind::Song | MusicSearchItemKind::Video => {
            let video_id = meta.video_id?;
            let (artist, album, duration_ms) = parse_track_segments(&subtitle);
            let track = Track {
                id: TrackId {
                    provider: ProviderId::YouTube,
                    external_id: video_id,
                },
                title: title.clone(),
                artist: artist.unwrap_or_else(|| "Unknown Artist".to_string()),
                album: if kind == MusicSearchItemKind::Song {
                    album
                } else {
                    None
                },
                duration_ms,
                artwork_url: artwork_url.clone(),
                explicit: has_explicit_badge(renderer),
            };
            Some((
                TopSearchResult {
                    kind,
                    title,
                    subtitle,
                    artwork_url,
                    track: Some(track),
                    artist: None,
                    album: None,
                },
                meta.music_video_type,
            ))
        }
    }
}

fn classify_card_kind(meta: &EndpointMetadata, subtitle: &str) -> Option<MusicSearchItemKind> {
    if meta
        .browse_id
        .as_deref()
        .is_some_and(|id| id.starts_with("UC"))
        || matches!(
            meta.page_type.as_deref(),
            Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL")
        )
    {
        return Some(MusicSearchItemKind::Artist);
    }

    if meta
        .browse_id
        .as_deref()
        .is_some_and(|id| id.starts_with("MPREb_") || id.starts_with("OLAK"))
        || meta.page_type.as_deref() == Some("MUSIC_PAGE_TYPE_ALBUM")
    {
        return Some(MusicSearchItemKind::Album);
    }

    if meta.video_id.is_some() {
        if matches!(
            meta.music_video_type.as_deref(),
            Some("MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_UGC")
        ) || subtitle_indicates_video(subtitle)
        {
            return Some(MusicSearchItemKind::Video);
        }
        return Some(MusicSearchItemKind::Song);
    }

    if subtitle_indicates_artist(subtitle) {
        Some(MusicSearchItemKind::Artist)
    } else if subtitle_indicates_album(subtitle) {
        Some(MusicSearchItemKind::Album)
    } else if subtitle_indicates_video(subtitle) {
        Some(MusicSearchItemKind::Video)
    } else {
        None
    }
}

fn parse_responsive_search_item(
    renderer: &serde_json::Map<String, Value>,
    section_title: &str,
    filter: MusicSearchFilter,
    state: &mut SearchParseState,
) {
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

    let col1_text = flex_column_text(flex_cols, 1).unwrap_or_default();
    let col2_text = flex_column_text(flex_cols, 2).unwrap_or_default();

    let mut item_meta = EndpointMetadata::default();
    if let Some(nav) = renderer.get("navigationEndpoint") {
        inspect_endpoint(nav, &mut item_meta);
    }
    if let Some(runs) = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
        .and_then(Value::as_array)
    {
        for run in runs {
            if let Some(ep) = run.get("navigationEndpoint") {
                inspect_endpoint(ep, &mut item_meta);
            }
        }
    }
    if let Some(play_ep) = renderer
        .get("overlay")
        .or_else(|| renderer.get("thumbnailOverlay"))
        .and_then(|o| {
            o.pointer("/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint")
        })
    {
        inspect_endpoint(play_ep, &mut item_meta);
    }
    if item_meta.music_video_type.is_none() {
        if let Some(menu_items) = renderer
            .get("menu")
            .and_then(|m| m.pointer("/menuRenderer/items"))
            .and_then(Value::as_array)
        {
            for item in menu_items {
                if let Some(ep) = item.pointer("/menuNavigationItemRenderer/navigationEndpoint") {
                    inspect_endpoint(ep, &mut item_meta);
                }
            }
        }
    }
    if item_meta.video_id.is_none() {
        item_meta.video_id = extract_music_item_video_id(renderer);
    }

    let kind = classify_responsive_item_kind(&item_meta, section_title, &col1_text, filter);
    let raw_thumb = renderer.get("thumbnail").and_then(extract_thumbnail_url);

    match kind {
        Some(MusicSearchItemKind::Artist) => {
            let subscribers = extract_subscribers_from_text(&col1_text)
                .or_else(|| extract_subscribers_from_text(&col2_text));
            let avatar_url = raw_thumb.map(upgrade_if_square);
            state.push_artist(ArtistSearchItem {
                name: title,
                browse_id: item_meta.browse_id,
                avatar_url,
                subscribers,
            });
        }
        Some(MusicSearchItemKind::Album) => {
            let Some(browse_id) = item_meta.browse_id else {
                return;
            };
            let combined_sub = if col2_text.is_empty() {
                col1_text
            } else if col1_text.is_empty() {
                col2_text
            } else {
                format!("{col1_text} • {col2_text}")
            };
            let (artist, year, is_single) =
                parse_album_subtitle_metadata(&combined_sub, section_title);
            let artwork_url = raw_thumb.map(upgrade_if_square);
            state.push_album(AlbumSearchItem {
                browse_id,
                title,
                artist,
                year,
                artwork_url,
                is_single,
            });
        }
        Some(MusicSearchItemKind::Video) => {
            let Some(video_id) = item_meta.video_id else {
                return;
            };
            let track = build_track_from_responsive(
                renderer, flex_cols, video_id, title, &col1_text, &col2_text, raw_thumb, false,
            );
            state.push_video(track);
        }
        Some(MusicSearchItemKind::Song) => {
            let Some(video_id) = item_meta.video_id else {
                return;
            };
            let track = build_track_from_responsive(
                renderer,
                flex_cols,
                video_id,
                title,
                &col1_text,
                &col2_text,
                raw_thumb.map(upgrade_if_square),
                true,
            );
            state.push_song(track, item_meta.music_video_type);
        }
        None => {}
    }
}

fn classify_responsive_item_kind(
    meta: &EndpointMetadata,
    section_title: &str,
    col1_text: &str,
    filter: MusicSearchFilter,
) -> Option<MusicSearchItemKind> {
    if meta
        .browse_id
        .as_deref()
        .is_some_and(|id| id.starts_with("UC"))
        || matches!(
            meta.page_type.as_deref(),
            Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL")
        )
        || is_artists_section(section_title)
        || (meta.video_id.is_none() && filter == MusicSearchFilter::Artists)
    {
        return Some(MusicSearchItemKind::Artist);
    }

    if meta
        .browse_id
        .as_deref()
        .is_some_and(|id| id.starts_with("MPREb_") || id.starts_with("OLAK"))
        || meta.page_type.as_deref() == Some("MUSIC_PAGE_TYPE_ALBUM")
        || is_albums_section(section_title)
        || (meta.video_id.is_none()
            && meta.browse_id.is_some()
            && filter == MusicSearchFilter::Albums)
    {
        return Some(MusicSearchItemKind::Album);
    }

    if meta.video_id.is_some() {
        if filter == MusicSearchFilter::Songs {
            return Some(MusicSearchItemKind::Song);
        }

        if is_videos_section(section_title) || filter == MusicSearchFilter::Videos {
            return Some(MusicSearchItemKind::Video);
        }

        if is_songs_section(section_title) {
            return Some(MusicSearchItemKind::Song);
        }

        let is_video = matches!(
            meta.music_video_type.as_deref(),
            Some(MUSIC_VIDEO_TYPE_OMV | MUSIC_VIDEO_TYPE_UGC)
        ) || (meta.music_video_type.as_deref() != Some(MUSIC_VIDEO_TYPE_ATV)
            && subtitle_indicates_video(col1_text));

        if is_video {
            return Some(MusicSearchItemKind::Video);
        }
        return Some(MusicSearchItemKind::Song);
    }

    None
}

fn sort_song_candidates_by_studio_priority(candidates: &mut [SongSearchCandidate]) {
    candidates.sort_by_key(|candidate| {
        song_priority_tier(&candidate.track, candidate.music_video_type.as_deref())
    });
}

pub(crate) fn song_priority_tier(track: &Track, music_video_type: Option<&str>) -> u8 {
    match music_video_type {
        Some(MUSIC_VIDEO_TYPE_ATV) => 1,
        Some(MUSIC_VIDEO_TYPE_OMV) => 3,
        Some(MUSIC_VIDEO_TYPE_UGC) => 4,
        Some(MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC) => {
            if has_video_or_live_title_tag(&track.title) {
                3
            } else {
                2
            }
        }
        _ => {
            let has_album = track
                .album
                .as_deref()
                .is_some_and(|album| !album.trim().is_empty());
            if has_album && !has_video_or_live_title_tag(&track.title) {
                2
            } else if has_official_video_title_tag(&track.title) {
                3
            } else if has_video_or_live_title_tag(&track.title) {
                4
            } else if has_album || is_topic_artist(&track.artist) {
                2
            } else {
                4
            }
        }
    }
}

pub(crate) fn is_topic_artist(artist: &str) -> bool {
    let trimmed = artist.trim();
    trimmed.len() >= 8
        && trimmed
            .get(trimmed.len() - 8..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(" - topic"))
}

fn has_official_video_title_tag(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    [
        "official music video",
        "official video",
        "music video",
        "video oficial",
        "vídeo oficial",
        "videoclip",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}

fn has_video_or_live_title_tag(title: &str) -> bool {
    if has_official_video_title_tag(title) {
        return true;
    }
    let lower = title.to_ascii_lowercase();
    [
        "lyric video",
        "lyrics video",
        "visualizer",
        "visualiser",
        "en vivo",
        "en directo",
        "concert",
        "concierto",
        "live at",
        "live from",
        "live session",
        "live performance",
        "(live",
        "[live",
        "- live",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_track_from_responsive(
    renderer: &serde_json::Map<String, Value>,
    flex_cols: &[Value],
    video_id: String,
    title: String,
    col1_text: &str,
    col2_text: &str,
    artwork_url: Option<String>,
    include_album: bool,
) -> Track {
    let (mut artist, mut album, mut duration_ms) = parse_track_segments(col1_text);
    if !col2_text.is_empty() {
        let (a2, al2, d2) = parse_track_segments(col2_text);
        if artist.is_none() {
            artist = a2;
        }
        if album.is_none() {
            album = al2;
        }
        if duration_ms == 0 {
            duration_ms = d2;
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

    if artist.is_none() || (include_album && album.is_none()) {
        for col in flex_cols.iter().skip(1) {
            if let Some(runs) = col
                .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
                .and_then(Value::as_array)
            {
                for run in runs {
                    let Some(text) = run
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                    else {
                        continue;
                    };
                    if let Some(bid) = run
                        .pointer("/navigationEndpoint/browseEndpoint/browseId")
                        .and_then(Value::as_str)
                    {
                        if bid.starts_with("UC") && artist.is_none() {
                            artist = Some(text.to_string());
                        } else if (bid.starts_with("MPREb_") || bid.starts_with("OLAK"))
                            && album.is_none()
                        {
                            album = Some(text.to_string());
                        }
                    }
                }
            }
        }
    }

    Track {
        id: TrackId {
            provider: ProviderId::YouTube,
            external_id: video_id,
        },
        title,
        artist: artist
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "Unknown Artist".to_string()),
        album: if include_album { album } else { None },
        duration_ms,
        artwork_url,
        explicit: has_explicit_badge(renderer),
    }
}

pub(crate) fn flex_column_text(flex_cols: &[Value], index: usize) -> Option<String> {
    flex_cols
        .get(index)
        .and_then(|col| col.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .and_then(extract_text)
}

fn parse_track_segments(text: &str) -> (Option<String>, Option<String>, u64) {
    let mut artist: Option<String> = None;
    let mut album: Option<String> = None;
    let mut duration_ms = 0u64;

    for segment in text.split(" • ").map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(ms) = parse_duration_text_ms(segment) {
            duration_ms = ms;
        } else if is_type_label(segment) || is_stats_segment(segment) {
            continue;
        } else if artist.is_none() {
            artist = Some(segment.to_string());
        } else if album.is_none() {
            album = Some(segment.to_string());
        }
    }

    (artist, album, duration_ms)
}

pub(crate) fn parse_album_subtitle_metadata(
    subtitle: &str,
    section_title: &str,
) -> (String, Option<String>, bool) {
    let year = extract_year_from_subtitle(subtitle);
    let is_single = indicates_single_or_ep(section_title) || indicates_single_or_ep(subtitle);
    let mut artist = None;

    for segment in subtitle
        .split(" • ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if is_type_label(segment) || is_stats_segment(segment) || is_four_digit_year(segment) {
            continue;
        }
        artist = Some(segment.to_string());
        break;
    }

    (
        artist.unwrap_or_else(|| "Unknown Artist".to_string()),
        year,
        is_single,
    )
}

fn extract_subscribers_from_text(text: &str) -> Option<String> {
    for segment in text.split(" • ").map(str::trim).filter(|s| !s.is_empty()) {
        let lower = segment.to_ascii_lowercase();
        if lower.contains("subscriber")
            || lower.contains("suscriptor")
            || lower.contains("listener")
            || lower.contains("oyente")
            || lower.contains("audience")
        {
            return Some(segment.to_string());
        }
    }
    None
}

fn is_four_digit_year(segment: &str) -> bool {
    segment.len() == 4
        && segment.bytes().all(|b| b.is_ascii_digit())
        && segment
            .parse::<u32>()
            .is_ok_and(|y| (1900..=2100).contains(&y))
}

fn is_type_label(segment: &str) -> bool {
    matches!(
        segment.trim().to_ascii_lowercase().as_str(),
        "song"
            | "canción"
            | "cancion"
            | "video"
            | "vídeo"
            | "artist"
            | "artista"
            | "album"
            | "álbum"
            | "single"
            | "sencillo"
            | "ep"
    )
}

fn is_artists_section(section_title: &str) -> bool {
    let lower = section_title.trim().to_ascii_lowercase();
    lower == "artists" || lower == "artistas" || lower.contains("artist")
}

fn is_albums_section(section_title: &str) -> bool {
    let lower = section_title.trim().to_ascii_lowercase();
    lower == "albums"
        || lower == "álbumes"
        || lower == "albumes"
        || lower == "singles"
        || lower == "sencillos"
        || lower.contains("album")
        || lower.contains("álbum")
        || lower.contains("single")
        || lower.contains("sencillo")
}

fn is_songs_section(section_title: &str) -> bool {
    let lower = section_title.trim().to_ascii_lowercase();
    lower == "songs" || lower == "canciones"
}

fn subtitle_indicates_video(subtitle: &str) -> bool {
    subtitle
        .split(" • ")
        .map(|s| s.trim().to_ascii_lowercase())
        .any(|s| s == "video" || s == "vídeo")
}

fn subtitle_indicates_artist(subtitle: &str) -> bool {
    subtitle
        .split(" • ")
        .map(|s| s.trim().to_ascii_lowercase())
        .any(|s| s == "artist" || s == "artista")
}

fn subtitle_indicates_album(subtitle: &str) -> bool {
    subtitle
        .split(" • ")
        .map(|s| s.trim().to_ascii_lowercase())
        .any(|s| matches!(s.as_str(), "album" | "álbum" | "single" | "sencillo" | "ep"))
}

fn select_verified_counterpart(
    candidates: &[Track],
    source_track: &Track,
    target_title: &str,
    target_artist: &str,
) -> Option<Track> {
    select_verified_counterpart_with_thresholds(
        candidates,
        source_track,
        target_title,
        target_artist,
        30,
        20,
    )
}

fn select_verified_counterpart_with_thresholds(
    candidates: &[Track],
    source_track: &Track,
    target_title: &str,
    target_artist: &str,
    min_title_score: i64,
    min_artist_score: i64,
) -> Option<Track> {
    let target_title_lower = target_title.to_lowercase();
    let target_artist_lower = target_artist.to_lowercase();
    let mut best: Option<(Track, i64)> = None;

    for cand in candidates {
        let vid = cand.id.external_id.trim();
        if vid.is_empty() || is_blocked_combined_title(&cand.title) {
            continue;
        }
        if source_track.duration_ms > 0
            && cand.duration_ms > 0
            && source_track.duration_ms.abs_diff(cand.duration_ms)
                > COUNTERPART_DURATION_TOLERANCE_MS
        {
            continue;
        }

        let norm_cand_title =
            fallback_non_empty(&normalize_title_for_lyrics(&cand.title), &cand.title)
                .to_lowercase();
        let title_score = text_similarity_score(&target_title_lower, &norm_cand_title);
        if title_score < min_title_score {
            continue;
        }

        let artist_score = if target_artist_lower.is_empty() {
            0
        } else {
            let norm_cand_artist =
                fallback_non_empty(&normalize_artist_for_lyrics(&cand.artist), &cand.artist)
                    .to_lowercase();
            let score = text_similarity_score(&target_artist_lower, &norm_cand_artist);
            let title_mentions_artist = cand.title.to_lowercase().contains(&target_artist_lower);
            if score < min_artist_score && !title_mentions_artist {
                continue;
            }
            if score >= min_artist_score {
                score
            } else {
                35
            }
        };

        let duration_bonus = if source_track.duration_ms > 0 && cand.duration_ms > 0 {
            let diff = source_track.duration_ms.abs_diff(cand.duration_ms);
            i64::try_from((COUNTERPART_DURATION_TOLERANCE_MS - diff) / 1_000).unwrap_or(0)
        } else {
            0
        };
        let distinct_id_bonus = if vid != source_track.id.external_id {
            5
        } else {
            0
        };

        let total_score = title_score * 2 + artist_score + duration_bonus + distinct_id_bonus;
        if best
            .as_ref()
            .is_none_or(|(_, best_score)| total_score > *best_score)
        {
            best = Some((cand.clone(), total_score));
        }
    }

    best.map(|(track, _)| track)
}

/// Resolves a verified `MUSIC_VIDEO_TYPE_ATV` song equivalent for `track` via a filtered
/// InnerTube `Songs` search (`title + artist`), returning `None` on network errors or when
/// no clear ATV artist/title match exists.
pub(crate) fn search_atv_song_counterpart_via_http(
    http: &dyn HttpClient,
    music_base_url: &str,
    track: &Track,
) -> Option<Track> {
    let target_title = fallback_non_empty(&normalize_title_for_lyrics(&track.title), &track.title);
    if target_title.is_empty() {
        return None;
    }
    let target_artist =
        fallback_non_empty(&normalize_artist_for_lyrics(&track.artist), &track.artist);

    let query = if target_artist.is_empty() {
        target_title.clone()
    } else {
        format!("{target_title} {target_artist}")
    };

    let (hl, gl) = resolve_search_locale();
    let payload =
        build_music_search_payload_with_locale(&query, MusicSearchFilter::Songs, &hl, &gl);
    let request = build_innertube_request(
        music_base_url.trim_end_matches('/'),
        INNERTUBE_SEARCH_PATH,
        InnerTubeClient::WebRemix,
        payload,
    )
    .with_header("Accept-Language", format_accept_language(&hl, &gl))
    .with_timeouts(
        DEFAULT_MUSIC_SEARCH_TIMEOUT_MS,
        DEFAULT_MUSIC_SEARCH_TIMEOUT_MS,
    );

    let response = http.send(&request).ok()?;
    if response.status != 200 {
        return None;
    }

    let parsed = parse_music_search_internal(&response.body, MusicSearchFilter::Songs).ok()?;
    let atv_tracks: Vec<Track> = parsed
        .song_candidates
        .into_iter()
        .filter(|candidate| candidate.music_video_type.as_deref() == Some(MUSIC_VIDEO_TYPE_ATV))
        .map(|candidate| candidate.track)
        .collect();

    if atv_tracks.is_empty() {
        return None;
    }

    let mut matched = select_verified_counterpart_with_thresholds(
        &atv_tracks,
        track,
        &target_title,
        &target_artist,
        50,
        35,
    )?;
    matched.artwork_url = matched.artwork_url.map(upgrade_if_square);
    Some(matched)
}

fn resolve_video_thumbnail_url(track: &Track) -> String {
    if let Some(ref url) = track.artwork_url {
        let trimmed = url.trim();
        if !trimmed.is_empty()
            && (is_video_thumbnail_url(trimmed) || upgrade_square_artwork_url(trimmed).is_none())
        {
            return trimmed.to_string();
        }
    }
    format!(
        "https://i.ytimg.com/vi/{}/hqdefault.jpg",
        track.id.external_id.trim()
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use crate::domain::{SearchResult, StreamSource};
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

    #[test]
    fn build_music_search_payload_includes_params_only_for_filtered_modes() {
        let all_payload: Value = serde_json::from_str(&build_music_search_payload(
            "  daft punk ",
            MusicSearchFilter::All,
        ))
        .unwrap();
        assert_eq!(all_payload["query"], "daft punk");
        assert!(all_payload.get("params").is_none());
        assert_eq!(all_payload["context"]["client"]["clientName"], "WEB_REMIX");

        let cases = [
            (MusicSearchFilter::Songs, MUSIC_SEARCH_SONGS_PARAMS),
            (MusicSearchFilter::Artists, MUSIC_SEARCH_ARTISTS_PARAMS),
            (MusicSearchFilter::Albums, MUSIC_SEARCH_ALBUMS_PARAMS),
            (MusicSearchFilter::Videos, MUSIC_SEARCH_VIDEOS_PARAMS),
        ];
        for (filter, expected) in cases {
            let parsed: Value =
                serde_json::from_str(&build_music_search_payload("test", filter)).unwrap();
            assert_eq!(parsed["params"], expected);
        }
    }

    #[test]
    fn parse_music_search_response_all_extracts_top_result_sections_and_deduplicates() {
        let body = r#"{
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "musicCardShelfRenderer": {
                                                "title": {"runs": [{"text": "Daft Punk"}]},
                                                "subtitle": {"runs": [{"text": "Artist • 18M monthly listeners"}]},
                                                "onTap": {
                                                    "browseEndpoint": {
                                                        "browseId": "UC_daft_punk",
                                                        "browseEndpointContextSupportedConfigs": {
                                                            "browseEndpointContextMusicConfig": {
                                                                "pageType": "MUSIC_PAGE_TYPE_ARTIST"
                                                            }
                                                        }
                                                    }
                                                },
                                                "thumbnail": {
                                                    "musicThumbnailRenderer": {
                                                        "thumbnail": {
                                                            "thumbnails": [
                                                                {"url": "https://lh3.googleusercontent.com/dp=w120-h120-l90-rj", "width": 120, "height": 120},
                                                                {"url": "https://lh3.googleusercontent.com/dp=w226-h226-l90-rj", "width": 226, "height": 226}
                                                            ]
                                                        }
                                                    }
                                                },
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": {"videoId": "song-card-1"},
                                                            "overlay": {
                                                                "musicItemThumbnailOverlayRenderer": {
                                                                    "content": {
                                                                        "musicPlayButtonRenderer": {
                                                                            "playNavigationEndpoint": {
                                                                                "watchEndpoint": {
                                                                                    "videoId": "song-card-1",
                                                                                    "watchEndpointMusicSupportedConfigs": {
                                                                                        "watchEndpointMusicConfig": {
                                                                                            "musicVideoType": "MUSIC_VIDEO_TYPE_ATV"
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            },
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Get Lucky"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • Random Access Memories • 4:08"}}}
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
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": {"simpleText": "Songs"},
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": {"videoId": "song-card-1"},
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Get Lucky"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • 4:08"}}}
                                                            ]
                                                        }
                                                    },
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": {"videoId": "song-2"},
                                                            "badges": [{"musicInlineBadgeRenderer": {"icon": {"iconType": "MUSIC_EXPLICIT_BADGE"}}}],
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush"}}},
                                                                {
                                                                    "musicResponsiveListItemFlexColumnRenderer": {
                                                                        "text": {
                                                                            "runs": [
                                                                                {"text": "Song"},
                                                                                {"text": " • "},
                                                                                {"text": "Daft Punk", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_daft_punk"}}},
                                                                                {"text": " • "},
                                                                                {"text": "RAM", "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_ram"}}},
                                                                                {"text": " • "},
                                                                                {"text": "5:37"}
                                                                            ]
                                                                        }
                                                                    }
                                                                }
                                                            ],
                                                            "thumbnail": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {
                                                                        "thumbnails": [
                                                                            {"url": "https://lh3.googleusercontent.com/ic=w60-h60-l90-rj"}
                                                                        ]
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": {"simpleText": "Artistas"},
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_daft_punk"}},
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Artist • 12M subscribers"}}}
                                                            ],
                                                            "thumbnail": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {
                                                                        "thumbnails": [
                                                                            {"url": "https://yt3.ggpht.com/av=s176-c-k-c0x00ffffff-no-rj"}
                                                                        ]
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    },
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_daft_punk"}},
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "12M subscribers"}}}
                                                            ]
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": {"simpleText": "Álbumes"},
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_ram"}},
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Random Access Memories"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Album • Daft Punk • 2013"}}}
                                                            ],
                                                            "thumbnail": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {
                                                                        "thumbnails": [
                                                                            {"url": "https://lh3.googleusercontent.com/ram=w120-h120-l90-rj"}
                                                                        ]
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    },
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "navigationEndpoint": {"browseEndpoint": {"browseId": "OLAK5uy_single"}},
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Get Lucky (Single)"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Single • Daft Punk • 2013"}}}
                                                            ]
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": {"simpleText": "Videos"},
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "overlay": {
                                                                "musicItemThumbnailOverlayRenderer": {
                                                                    "content": {
                                                                        "musicPlayButtonRenderer": {
                                                                            "playNavigationEndpoint": {
                                                                                "watchEndpoint": {
                                                                                    "videoId": "vid-1",
                                                                                    "watchEndpointMusicSupportedConfigs": {
                                                                                        "watchEndpointMusicConfig": {
                                                                                            "musicVideoType": "MUSIC_VIDEO_TYPE_OMV"
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            },
                                                            "flexColumns": [
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush (Official Video)"}}},
                                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • 150M views • 5:39"}}}
                                                            ],
                                                            "thumbnail": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {
                                                                        "thumbnails": [
                                                                            {"url": "https://i.ytimg.com/vi/vid-1/hqdefault.jpg", "width": 480, "height": 360}
                                                                        ]
                                                                    }
                                                                }
                                                            }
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

        let res = parse_music_search_response(body, MusicSearchFilter::All).unwrap();
        let top = res.top_result.unwrap();
        assert_eq!(top.kind, MusicSearchItemKind::Artist);
        assert_eq!(top.title, "Daft Punk");
        assert_eq!(
            top.artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/dp=w600-h600-l90-rj")
        );
        let top_artist = top.artist.unwrap();
        assert_eq!(top_artist.browse_id.as_deref(), Some("UC_daft_punk"));
        assert_eq!(
            top_artist.subscribers.as_deref(),
            Some("18M monthly listeners")
        );

        assert_eq!(res.songs.len(), 2);
        assert_eq!(res.songs[0].id.external_id, "song-card-1");
        assert_eq!(
            res.songs[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/gl=w600-h600-l90-rj")
        );
        assert_eq!(res.songs[1].id.external_id, "song-2");
        assert_eq!(res.songs[1].artist, "Daft Punk");
        assert_eq!(res.songs[1].album.as_deref(), Some("RAM"));
        assert_eq!(res.songs[1].duration_ms, 337_000);
        assert!(res.songs[1].explicit);

        assert_eq!(res.artists.len(), 1);
        assert_eq!(
            res.artists[0].avatar_url.as_deref(),
            Some("https://yt3.ggpht.com/av=s600")
        );
        assert_eq!(
            res.artists[0].subscribers.as_deref(),
            Some("12M subscribers")
        );

        assert_eq!(res.albums.len(), 2);
        assert_eq!(res.albums[0].browse_id, "MPREb_ram");
        assert_eq!(res.albums[0].artist, "Daft Punk");
        assert_eq!(res.albums[0].year.as_deref(), Some("2013"));
        assert!(!res.albums[0].is_single);
        assert_eq!(
            res.albums[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/ram=w600-h600-l90-rj")
        );
        assert!(res.albums[1].is_single);

        assert_eq!(res.videos.len(), 1);
        assert_eq!(res.videos[0].id.external_id, "vid-1");
        assert_eq!(res.videos[0].duration_ms, 339_000);
        assert_eq!(
            res.videos[0].artwork_url.as_deref(),
            Some("https://i.ytimg.com/vi/vid-1/hqdefault.jpg")
        );
    }

    #[test]
    fn parse_music_search_response_promotes_first_song_or_artist_without_card_shelf() {
        let songs_only = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "title": {"simpleText": "Canciones"},
                    "contents": [{
                        "musicResponsiveListItemRenderer": {
                            "playlistItemData": {"videoId": "s-promo"},
                            "flexColumns": [
                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Promoted Song"}}},
                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Artist A • Album A • 3:00"}}}
                            ]
                        }
                    }]
                }
            }
        }"#;
        let res_song = parse_music_search_response(songs_only, MusicSearchFilter::All).unwrap();
        let top_song = res_song.top_result.unwrap();
        assert_eq!(top_song.kind, MusicSearchItemKind::Song);
        assert_eq!(top_song.track.unwrap().id.external_id, "s-promo");

        let artists_only = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "title": {"simpleText": "Artists"},
                    "contents": [{
                        "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_promo"}},
                            "flexColumns": [
                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Promoted Artist"}}},
                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "5M subscribers"}}}
                            ]
                        }
                    }]
                }
            }
        }"#;
        let res_artist = parse_music_search_response(artists_only, MusicSearchFilter::All).unwrap();
        let top_artist = res_artist.top_result.unwrap();
        assert_eq!(top_artist.kind, MusicSearchItemKind::Artist);
        assert_eq!(
            top_artist.artist.unwrap().browse_id.as_deref(),
            Some("UC_promo")
        );
    }

    #[test]
    fn parse_music_search_response_handles_card_shelf_song_album_video_and_invalid_json() {
        let song_card = r#"{
            "contents": {
                "musicCardShelfRenderer": {
                    "title": {"simpleText": "Card Song"},
                    "subtitle": {"simpleText": "Song • Card Artist • 2:30"},
                    "onTap": {"watchEndpoint": {"videoId": "card-vid-1"}}
                }
            }
        }"#;
        let res = parse_music_search_response(song_card, MusicSearchFilter::All).unwrap();
        assert_eq!(
            res.top_result.as_ref().unwrap().kind,
            MusicSearchItemKind::Song
        );
        assert_eq!(res.top_result.unwrap().track.unwrap().duration_ms, 150_000);

        let album_card = r#"{
            "contents": {
                "musicCardShelfRenderer": {
                    "title": {"simpleText": "Card Album"},
                    "subtitle": {"simpleText": "EP • Card Artist • 2024"},
                    "onTap": {"browseEndpoint": {"browseId": "MPREb_card"}}
                }
            }
        }"#;
        let res_album = parse_music_search_response(album_card, MusicSearchFilter::All).unwrap();
        let album = res_album.top_result.unwrap().album.unwrap();
        assert_eq!(album.browse_id, "MPREb_card");
        assert!(album.is_single);
        assert_eq!(album.year.as_deref(), Some("2024"));

        let video_card = r#"{
            "contents": {
                "musicCardShelfRenderer": {
                    "title": {"simpleText": "Card Video"},
                    "subtitle": {"simpleText": "Video • Card Artist • 4:00"},
                    "buttons": [{"buttonRenderer": {"command": {"watchEndpoint": {"videoId": "card-omv-1"}}}}],
                    "thumbnail": {"thumbnails": [{"url": "https://i.ytimg.com/vi/card-omv-1/hqdefault.jpg"}]}
                }
            }
        }"#;
        let res_video = parse_music_search_response(video_card, MusicSearchFilter::All).unwrap();
        assert_eq!(
            res_video.top_result.unwrap().kind,
            MusicSearchItemKind::Video
        );

        let err = parse_music_search_response("not-json", MusicSearchFilter::All).unwrap_err();
        assert!(matches!(err, PlaybackError::SourceResolutionFailed { .. }));
    }

    #[test]
    fn music_search_resolver_sends_web_remix_handles_429_and_fallback() {
        let artist_json = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "title": {"simpleText": "Artists"},
                    "contents": [{
                        "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": {"browseEndpoint": {"browseId": "UC_123"}},
                            "flexColumns": [
                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "The Weeknd"}}},
                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "30M subscribers"}}}
                            ],
                            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/w=w120-h120-l90-rj"}]}}}
                        }
                    }]
                }
            }
        }"#;

        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(artist_json),
            status_response(429),
            status_response(429),
            status_response(503),
            ok_json("{}"),
            status_response(500),
        ]));
        let audio = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: vec![
                Track {
                    id: TrackId {
                        provider: ProviderId::YouTube,
                        external_id: "fb-1".to_string(),
                    },
                    title: "Fallback Song".to_string(),
                    artist: "Fallback Artist".to_string(),
                    album: Some("Album".to_string()),
                    duration_ms: 200_000,
                    artwork_url: Some(
                        "https://lh3.googleusercontent.com/fb=w120-h120-l90-rj".to_string(),
                    ),
                    explicit: false,
                },
                Track {
                    id: TrackId {
                        provider: ProviderId::YouTube,
                        external_id: "fb-mix".to_string(),
                    },
                    title: "MegaMix 2025".to_string(),
                    artist: "DJ".to_string(),
                    album: None,
                    duration_ms: 3_600_000,
                    artwork_url: None,
                    explicit: false,
                },
            ],
            artists: Vec::new(),
            albums: Vec::new(),
        })));

        let resolver = MusicSearchResolver::new(http.clone(), audio.clone());

        // Blank query skips network
        let blank = resolver
            .search_music("   ", MusicSearchFilter::All)
            .unwrap();
        assert!(blank.songs.is_empty());
        assert!(http.recorded_requests().is_empty());

        // Artists search hits WEB_REMIX and upgrades avatar
        let artists_res = resolver
            .search_music("the weeknd", MusicSearchFilter::Artists)
            .unwrap();
        assert_eq!(artists_res.artists.len(), 1);
        assert_eq!(
            artists_res.artists[0].avatar_url.as_deref(),
            Some("https://lh3.googleusercontent.com/w=w600-h600-l90-rj")
        );
        let reqs = http.recorded_requests();
        assert_eq!(reqs[0].url, "https://music.youtube.com/youtubei/v1/search");
        assert_eq!(reqs[0].connect_timeout_ms, DEFAULT_MUSIC_SEARCH_TIMEOUT_MS);

        // 429 propagates RateLimited
        let rate_err = resolver
            .search_music("test", MusicSearchFilter::All)
            .unwrap_err();
        assert!(matches!(rate_err, PlaybackError::RateLimited { .. }));

        // 503 on Songs falls back to audio_source.search and filters blocked titles
        let fb_songs = resolver
            .search_music("fallback", MusicSearchFilter::Songs)
            .unwrap();
        assert_eq!(fb_songs.songs.len(), 1);
        assert_eq!(fb_songs.songs[0].id.external_id, "fb-1");
        assert_eq!(
            fb_songs.songs[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/fb=w600-h600-l90-rj")
        );

        // Empty 200 on Videos falls back to audio_source.search -> videos
        let fb_videos = resolver
            .search_music("fallback video", MusicSearchFilter::Videos)
            .unwrap();
        assert_eq!(fb_videos.videos.len(), 1);
        assert_eq!(fb_videos.videos[0].id.external_id, "fb-1");

        // 500 on Albums does NOT fall back to audio_source.search
        let album_err = resolver
            .search_music("album", MusicSearchFilter::Albums)
            .unwrap_err();
        assert!(matches!(
            album_err,
            PlaybackError::NetworkUnavailable { .. }
        ));
        assert_eq!(audio.recorded_queries().len(), 2);
    }

    #[test]
    fn music_search_resolver_counterpart_song_to_video_and_video_to_song_and_none_on_mismatch() {
        let video_search_json = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "title": {"simpleText": "Videos"},
                    "contents": [
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "vid-mix"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush MegaMix"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • 5:37"}}}
                                ]
                            }
                        },
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "vid-long"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush (Live)"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • 9:00"}}}
                                ]
                            }
                        },
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "vid-omv"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush (Official Video)"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • 5:39"}}}
                                ],
                                "thumbnail": {
                                    "musicThumbnailRenderer": {
                                        "thumbnail": {
                                            "thumbnails": [
                                                {"url": "https://i.ytimg.com/vi/vid-omv/sddefault.jpg", "width": 640, "height": 480}
                                            ]
                                        }
                                    }
                                }
                            }
                        }
                    ]
                }
            }
        }"#;

        let song_search_json = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "title": {"simpleText": "Songs"},
                    "contents": [
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "song-atv"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Instant Crush"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Daft Punk • Random Access Memories • 5:37"}}}
                                ],
                                "thumbnail": {
                                    "musicThumbnailRenderer": {
                                        "thumbnail": {
                                            "thumbnails": [
                                                {"url": "https://lh3.googleusercontent.com/ram=w120-h120-l90-rj"}
                                            ]
                                        }
                                    }
                                }
                            }
                        }
                    ]
                }
            }
        }"#;

        let mismatch_json = r#"{
            "contents": {
                "musicShelfRenderer": {
                    "title": {"simpleText": "Videos"},
                    "contents": [
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": {"videoId": "wrong-1"},
                                "flexColumns": [
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Completely Different Track"}}},
                                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"simpleText": "Other Artist • 3:00"}}}
                                ]
                            }
                        }
                    ]
                }
            }
        }"#;

        let http = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(video_search_json),
            ok_json(song_search_json),
            ok_json(mismatch_json),
            status_response(429),
        ]));
        let audio = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
        })));
        let resolver = MusicSearchResolver::new(http, audio);

        let song = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "song-atv".to_string(),
            },
            title: "Instant Crush (ft. Julian Casablancas)".to_string(),
            artist: "Daft Punk - Topic".to_string(),
            album: Some("Random Access Memories".to_string()),
            duration_ms: 337_000,
            artwork_url: Some("https://lh3.googleusercontent.com/ram=w600-h600-l90-rj".to_string()),
            explicit: false,
        };

        let video_counterpart = resolver
            .resolve_track_counterpart(&song, PlaybackMediaMode::Video)
            .unwrap()
            .unwrap();
        assert_eq!(video_counterpart.mode, PlaybackMediaMode::Video);
        assert_eq!(video_counterpart.track.id.external_id, "vid-omv");
        assert_eq!(
            video_counterpart.video_thumbnail_url.as_deref(),
            Some("https://i.ytimg.com/vi/vid-omv/sddefault.jpg")
        );

        let video = Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-omv".to_string(),
            },
            title: "Instant Crush (Official Video)".to_string(),
            artist: "Daft Punk".to_string(),
            album: None,
            duration_ms: 339_000,
            artwork_url: Some("https://i.ytimg.com/vi/vid-omv/sddefault.jpg".to_string()),
            explicit: false,
        };
        let song_counterpart = resolver
            .resolve_track_counterpart(&video, PlaybackMediaMode::Song)
            .unwrap()
            .unwrap();
        assert_eq!(song_counterpart.mode, PlaybackMediaMode::Song);
        assert_eq!(song_counterpart.track.id.external_id, "song-atv");
        assert_eq!(song_counterpart.video_thumbnail_url, None);
        assert_eq!(
            song_counterpart.track.artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/ram=w600-h600-l90-rj")
        );

        // Mismatch returns Ok(None)
        assert!(resolver
            .resolve_track_counterpart(&song, PlaybackMediaMode::Video)
            .unwrap()
            .is_none());

        // 429 / network failure returns Ok(None) cleanly without cutting playback
        assert!(resolver
            .resolve_track_counterpart(&song, PlaybackMediaMode::Video)
            .unwrap()
            .is_none());
    }

    fn song_item_json(
        video_id: &str,
        title: &str,
        subtitle: &str,
        music_video_type: Option<&str>,
    ) -> Value {
        let mut watch = json!({ "videoId": video_id });
        if let Some(mvt) = music_video_type {
            watch["watchEndpointMusicSupportedConfigs"] = json!({
                "watchEndpointMusicConfig": {
                    "musicVideoType": mvt
                }
            });
        }
        json!({
            "musicResponsiveListItemRenderer": {
                "playlistItemData": { "videoId": video_id },
                "overlay": {
                    "musicItemThumbnailOverlayRenderer": {
                        "content": {
                            "musicPlayButtonRenderer": {
                                "playNavigationEndpoint": {
                                    "watchEndpoint": watch
                                }
                            }
                        }
                    }
                },
                "flexColumns": [
                    {
                        "musicResponsiveListItemFlexColumnRenderer": {
                            "text": { "simpleText": title }
                        }
                    },
                    {
                        "musicResponsiveListItemFlexColumnRenderer": {
                            "text": { "simpleText": subtitle }
                        }
                    }
                ]
            }
        })
    }

    #[test]
    fn songs_search_stably_prioritizes_atv_over_official_album_omv_and_ugc() {
        let body = json!({
            "contents": {
                "musicShelfRenderer": {
                    "title": { "simpleText": "Songs" },
                    "contents": [
                        song_item_json("ugc-1", "Fan Upload 1", "Uploader • 3:40", Some(MUSIC_VIDEO_TYPE_UGC)),
                        song_item_json("omv-1", "Hit Song (Official Video)", "Coldplay • 3:45", Some(MUSIC_VIDEO_TYPE_OMV)),
                        song_item_json("album-1", "Hit Song", "Coldplay • Studio Album • 3:40", None),
                        song_item_json("atv-1", "Hit Song", "Coldplay • Studio Album • 3:40", Some(MUSIC_VIDEO_TYPE_ATV)),
                        song_item_json("ugc-2", "Fan Upload 2", "Uploader 2 • 3:41", Some(MUSIC_VIDEO_TYPE_UGC)),
                        song_item_json("osm-1", "Official Audio Track", "Coldplay • 3:30", Some(MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC)),
                        song_item_json("omv-2", "Hit Song (Official Music Video 2)", "Coldplay • 3:46", Some(MUSIC_VIDEO_TYPE_OMV)),
                        song_item_json("atv-2", "Hit Song (Deluxe)", "Coldplay • Deluxe Album • 3:42", Some(MUSIC_VIDEO_TYPE_ATV)),
                        song_item_json("osm-live", "Hit Song (Live at Arena)", "Coldplay • 4:10", Some(MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC)),
                        song_item_json("topic-1", "Clean Topic Single", "Coldplay - Topic • 3:20", None),
                        song_item_json("no-mvt-omv", "Another Song (Official Video)", "Coldplay • 3:50", None),
                        song_item_json("no-mvt-live", "Another Song (En Vivo)", "Coldplay • 4:00", None),
                        song_item_json("no-mvt-plain", "Random Upload", "Someone • 3:15", None)
                    ]
                }
            }
        })
        .to_string();

        // Filter = Songs: keeps every item and stably orders tiers 1 -> 2 -> 3 -> 4.
        let songs_res = parse_music_search_response(&body, MusicSearchFilter::Songs).unwrap();
        let ids: Vec<&str> = songs_res
            .songs
            .iter()
            .map(|t| t.id.external_id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                // Tier 1: ATV (original InnerTube order preserved)
                "atv-1",
                "atv-2",
                // Tier 2: album present / OFFICIAL_SOURCE_MUSIC clean / Topic channel
                "album-1",
                "osm-1",
                "topic-1",
                // Tier 3: OMV / official video / OFFICIAL_SOURCE_MUSIC live-tagged
                "omv-1",
                "omv-2",
                "osm-live",
                "no-mvt-omv",
                // Tier 4: UGC and user uploads (original order preserved)
                "ugc-1",
                "ugc-2",
                "no-mvt-live",
                "no-mvt-plain",
            ]
        );
        assert!(songs_res.videos.is_empty());

        // Filter = All (with Songs shelf): ATV rises to songs[0] AND becomes promoted top_result.
        let all_res = parse_music_search_response(&body, MusicSearchFilter::All).unwrap();
        assert_eq!(all_res.songs[0].id.external_id, "atv-1");
        assert_eq!(all_res.songs[1].id.external_id, "atv-2");
        assert_eq!(
            all_res.top_result.unwrap().track.unwrap().id.external_id,
            "atv-1"
        );
    }

    #[test]
    fn songs_search_keeps_all_ugc_and_omv_when_no_atv_exists_and_reads_menu_video_type() {
        let body = json!({
            "contents": {
                "musicShelfRenderer": {
                    "title": { "simpleText": "Songs" },
                    "contents": [
                        song_item_json("ugc-rare-1", "Rare Remix 1", "Fan Channel • 3:12", Some(MUSIC_VIDEO_TYPE_UGC)),
                        song_item_json("ugc-rare-2", "Rare Remix 2", "Fan Channel 2 • 3:15", Some(MUSIC_VIDEO_TYPE_UGC)),
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": { "videoId": "omv-menu-1" },
                                "menu": {
                                    "menuRenderer": {
                                        "items": [{
                                            "menuNavigationItemRenderer": {
                                                "navigationEndpoint": {
                                                    "watchEndpoint": {
                                                        "videoId": "omv-menu-1",
                                                        "watchEndpointMusicSupportedConfigs": {
                                                            "watchEndpointMusicConfig": {
                                                                "musicVideoType": MUSIC_VIDEO_TYPE_OMV
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }]
                                    }
                                },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "simpleText": "Rare Official Clip" } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "simpleText": "Artist • 3:30" } } }
                                ]
                            }
                        }
                    ]
                }
            }
        })
        .to_string();

        let songs_res = parse_music_search_response(&body, MusicSearchFilter::Songs).unwrap();
        let ids: Vec<&str> = songs_res
            .songs
            .iter()
            .map(|t| t.id.external_id.as_str())
            .collect();
        assert_eq!(ids, vec!["omv-menu-1", "ugc-rare-1", "ugc-rare-2"]);

        // Videos filter keeps original order in `videos` without discarding anything.
        let videos_res = parse_music_search_response(&body, MusicSearchFilter::Videos).unwrap();
        let video_ids: Vec<&str> = videos_res
            .videos
            .iter()
            .map(|t| t.id.external_id.as_str())
            .collect();
        assert_eq!(video_ids, vec!["ugc-rare-1", "ugc-rare-2", "omv-menu-1"]);
    }

    struct RoutingMockHttpClient {
        all_response: Result<HttpResponse, PlaybackError>,
        songs_response: Result<HttpResponse, PlaybackError>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl RoutingMockHttpClient {
        fn new(
            all_response: Result<HttpResponse, PlaybackError>,
            songs_response: Result<HttpResponse, PlaybackError>,
        ) -> Self {
            Self {
                all_response,
                songs_response,
                requests: Mutex::new(Vec::new()),
            }
        }

        fn recorded_requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpClient for RoutingMockHttpClient {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            Err(PlaybackError::NetworkUnavailable {
                detail: "unexpected GET".to_string(),
                recoverable: true,
            })
        }

        fn post(&self, request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.requests.lock().unwrap().push(request.clone());
            let is_songs = request
                .body
                .as_deref()
                .is_some_and(|b| b.contains(MUSIC_SEARCH_SONGS_PARAMS));
            if is_songs {
                self.songs_response.clone()
            } else {
                self.all_response.clone()
            }
        }
    }

    #[test]
    fn all_search_merges_parallel_songs_promotes_atv_top_result_and_keeps_videos_separate() {
        let raw_all_body = json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "musicCardShelfRenderer": {
                                                "title": { "simpleText": "STAY (Random Fan Video)" },
                                                "subtitle": { "simpleText": "Video • Random Uploader • 2:22" },
                                                "onTap": {
                                                    "watchEndpoint": {
                                                        "videoId": "ugc-top-1",
                                                        "watchEndpointMusicSupportedConfigs": {
                                                            "watchEndpointMusicConfig": {
                                                                "musicVideoType": MUSIC_VIDEO_TYPE_UGC
                                                            }
                                                        }
                                                    }
                                                },
                                                "thumbnail": {
                                                    "musicThumbnailRenderer": {
                                                        "thumbnail": {
                                                            "thumbnails": [
                                                                { "url": "https://i.ytimg.com/vi/ugc-top-1/hqdefault.jpg" }
                                                            ]
                                                        }
                                                    }
                                                }
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": { "simpleText": "Songs" },
                                                "contents": [
                                                    song_item_json("omv-all-1", "STAY (Official Video)", "The Kid LAROI & Justin Bieber • 2:38", Some(MUSIC_VIDEO_TYPE_OMV)),
                                                    song_item_json("atv-stay-1", "STAY", "The Kid LAROI & Justin Bieber • F*CK LOVE 3 • 2:22", Some(MUSIC_VIDEO_TYPE_ATV))
                                                ]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": { "simpleText": "Artists" },
                                                "contents": [{
                                                    "musicResponsiveListItemRenderer": {
                                                        "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_jb" } },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "simpleText": "Justin Bieber" } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "simpleText": "Artist • 74M subscribers" } } }
                                                        ]
                                                    }
                                                }]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "title": { "simpleText": "Videos" },
                                                "contents": [
                                                    song_item_json("vid-sep-1", "STAY (Official Video)", "The Kid LAROI • 900M views • 2:38", Some(MUSIC_VIDEO_TYPE_OMV))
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
        })
        .to_string();

        let parallel_songs_body = json!({
            "contents": {
                "musicShelfRenderer": {
                    "title": { "simpleText": "Songs" },
                    "contents": [
                        song_item_json("ugc-songs-1", "STAY (Sped Up)", "Nightcore • 1:58", Some(MUSIC_VIDEO_TYPE_UGC)),
                        song_item_json("atv-stay-1", "STAY", "The Kid LAROI & Justin Bieber • F*CK LOVE 3 • 2:22", Some(MUSIC_VIDEO_TYPE_ATV)),
                        song_item_json("atv-stay-2", "Stay", "Rihanna • Unapologetic • 4:00", Some(MUSIC_VIDEO_TYPE_ATV))
                    ]
                }
            }
        })
        .to_string();

        let http = Arc::new(RoutingMockHttpClient::new(
            ok_json(&raw_all_body),
            ok_json(&parallel_songs_body),
        ));
        let audio = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
        })));
        let resolver = MusicSearchResolver::new(http.clone(), audio).with_locale("es", "CO");

        let res = resolver
            .search_music("stay justin bieber", MusicSearchFilter::All)
            .unwrap();

        // Both All and Songs requests ran with consistent locale & Accept-Language header
        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        for req in &reqs {
            let body: Value = serde_json::from_str(req.body.as_deref().unwrap()).unwrap();
            assert_eq!(body["context"]["client"]["hl"], "es");
            assert_eq!(body["context"]["client"]["gl"], "CO");
            assert!(req
                .headers
                .iter()
                .any(|(k, v)| k == "Accept-Language" && v == "es-CO,es;q=0.9,en;q=0.8"));
        }

        // Top result upgraded from UGC video to the first official ATV track
        let top = res.top_result.unwrap();
        assert_eq!(top.kind, MusicSearchItemKind::Song);
        assert_eq!(top.track.unwrap().id.external_id, "atv-stay-1");

        // Songs are deduplicated and stably ordered: ATV -> OMV -> UGC (videos not mixed in)
        let song_ids: Vec<&str> = res
            .songs
            .iter()
            .map(|t| t.id.external_id.as_str())
            .collect();
        assert_eq!(
            song_ids,
            vec!["atv-stay-1", "atv-stay-2", "omv-all-1", "ugc-songs-1"]
        );

        // Videos and artists from All remain intact and separate
        assert_eq!(res.videos.len(), 1);
        assert_eq!(res.videos[0].id.external_id, "vid-sep-1");
        assert_eq!(res.artists.len(), 1);
        assert_eq!(res.artists[0].name, "Justin Bieber");
    }

    #[test]
    fn all_search_degrades_cleanly_when_parallel_songs_fails_and_preserves_exact_artist() {
        let artist_card_all = json!({
            "contents": {
                "musicCardShelfRenderer": {
                    "title": { "simpleText": "Justin Bieber" },
                    "subtitle": { "simpleText": "Artist • 74M subscribers" },
                    "onTap": { "browseEndpoint": { "browseId": "UC_jb" } }
                },
                "musicShelfRenderer": {
                    "title": { "simpleText": "Songs" },
                    "contents": [
                        song_item_json("atv-jb-1", "STAY", "The Kid LAROI & Justin Bieber • F*CK LOVE 3 • 2:22", Some(MUSIC_VIDEO_TYPE_ATV))
                    ]
                }
            }
        })
        .to_string();

        let audio = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
        })));

        // 1. Parallel Songs fails with HTTP 503 -> All still succeeds cleanly; exact artist stays top_result
        let http_songs_err = Arc::new(RoutingMockHttpClient::new(
            ok_json(&artist_card_all),
            status_response(503),
        ));
        let resolver_songs_err =
            MusicSearchResolver::new(http_songs_err, audio.clone()).with_locale("en", "US");
        let res_exact_artist = resolver_songs_err
            .search_music("Justin Bieber", MusicSearchFilter::All)
            .unwrap();
        assert_eq!(
            res_exact_artist.top_result.as_ref().unwrap().kind,
            MusicSearchItemKind::Artist
        );
        assert_eq!(res_exact_artist.songs.len(), 1);
        assert_eq!(res_exact_artist.songs[0].id.external_id, "atv-jb-1");

        // 2. Non-exact artist query ("stay justin bieber") promotes ATV over artist card
        let http_non_exact = Arc::new(RoutingMockHttpClient::new(
            ok_json(&artist_card_all),
            status_response(500),
        ));
        let resolver_non_exact = MusicSearchResolver::new(http_non_exact, audio.clone());
        let res_song_query = resolver_non_exact
            .search_music("stay justin bieber", MusicSearchFilter::All)
            .unwrap();
        assert_eq!(
            res_song_query.top_result.as_ref().unwrap().kind,
            MusicSearchItemKind::Song
        );
        assert_eq!(
            res_song_query
                .top_result
                .unwrap()
                .track
                .unwrap()
                .id
                .external_id,
            "atv-jb-1"
        );

        // 3. All fails (500) while parallel Songs succeeds -> recovers with Songs ATV results
        let songs_only = json!({
            "contents": {
                "musicShelfRenderer": {
                    "title": { "simpleText": "Songs" },
                    "contents": [
                        song_item_json("atv-rec-1", "STAY", "The Kid LAROI & Justin Bieber • 2:22", Some(MUSIC_VIDEO_TYPE_ATV))
                    ]
                }
            }
        })
        .to_string();
        let http_all_err = Arc::new(RoutingMockHttpClient::new(
            status_response(500),
            ok_json(&songs_only),
        ));
        let resolver_all_err = MusicSearchResolver::new(http_all_err, audio);
        let recovered = resolver_all_err
            .search_music("stay", MusicSearchFilter::All)
            .unwrap();
        assert_eq!(recovered.songs.len(), 1);
        assert_eq!(
            recovered.top_result.unwrap().track.unwrap().id.external_id,
            "atv-rec-1"
        );
    }

    #[test]
    fn locale_parsing_and_payload_builder_keep_hl_gl_consistent() {
        assert_eq!(
            parse_locale_hl_gl("es_CO.UTF-8"),
            Some(("es".to_string(), "CO".to_string()))
        );
        assert_eq!(
            parse_locale_hl_gl("pt-BR@euro"),
            Some(("pt".to_string(), "BR".to_string()))
        );
        assert_eq!(parse_locale_hl_gl("C.UTF-8"), None);
        assert_eq!(parse_locale_hl_gl("POSIX"), None);
        assert_eq!(parse_locale_hl_gl("es"), None);
        assert_eq!(parse_locale_hl_gl(""), None);

        let payload: Value = serde_json::from_str(&build_music_search_payload_with_locale(
            "stay",
            MusicSearchFilter::All,
            "es",
            "mx",
        ))
        .unwrap();
        assert_eq!(payload["context"]["client"]["hl"], "es");
        assert_eq!(payload["context"]["client"]["gl"], "MX");

        let fallback_payload: Value =
            serde_json::from_str(&build_music_search_payload_with_locale(
                "stay",
                MusicSearchFilter::Songs,
                "invalid",
                "123",
            ))
            .unwrap();
        assert_eq!(fallback_payload["context"]["client"]["hl"], "en");
        assert_eq!(fallback_payload["context"]["client"]["gl"], "US");

        // Global region "ZZ" must always normalize to "US" for InnerTube `/search` (prevents HTTP 400).
        let global_payload: Value = serde_json::from_str(&build_music_search_payload_with_locale(
            "stay",
            MusicSearchFilter::All,
            "es",
            "ZZ",
        ))
        .unwrap();
        assert_eq!(global_payload["context"]["client"]["hl"], "es");
        assert_eq!(global_payload["context"]["client"]["gl"], "US");
        assert_eq!(format_accept_language("en", "US"), "en-US,en;q=0.9");
        assert_eq!(
            format_accept_language("es", "CO"),
            "es-CO,es;q=0.9,en;q=0.8"
        );
    }

    #[test]
    fn covers_lookup_cached_search_lru_eviction_auth_and_parallel_fallbacks() {
        let song_json = |id: &str| {
            format!(
                r#"{{
                    "contents": {{
                        "musicShelfRenderer": {{
                            "title": {{"simpleText": "Songs"}},
                            "contents": [{{
                                "musicResponsiveListItemRenderer": {{
                                    "playlistItemData": {{"videoId": "{id}"}},
                                    "overlay": {{
                                        "musicItemThumbnailOverlayRenderer": {{
                                            "content": {{
                                                "musicPlayButtonRenderer": {{
                                                    "playNavigationEndpoint": {{
                                                        "watchEndpoint": {{
                                                            "videoId": "{id}",
                                                            "watchEndpointMusicSupportedConfigs": {{
                                                                "watchEndpointMusicConfig": {{
                                                                    "musicVideoType": "MUSIC_VIDEO_TYPE_ATV"
                                                                }}
                                                            }}
                                                        }}
                                                    }}
                                                }}
                                            }}
                                        }}
                                    }},
                                    "flexColumns": [
                                        {{"musicResponsiveListItemFlexColumnRenderer": {{"text": {{"simpleText": "Track {id}"}}}}}},
                                        {{"musicResponsiveListItemFlexColumnRenderer": {{"text": {{"simpleText": "Song • Artist • Album • 3:00"}}}}}}
                                    ],
                                    "thumbnail": {{"musicThumbnailRenderer": {{"thumbnail": {{"thumbnails": [{{"url": "https://lh3.googleusercontent.com/{id}=w120-h120-l90-rj"}}]}}}}}}
                                }}
                            }}]
                        }}
                    }}
                }}"#
            )
        };

        let mut responses = Vec::new();
        // 1. Auth search + warm lookup_cached_search
        responses.push(ok_json(&song_json("auth-1")));
        // 2. Fill cache beyond MAX_MUSIC_SEARCH_CACHE_ENTRIES to exercise LRU eviction
        for idx in 0..=MAX_MUSIC_SEARCH_CACHE_ENTRIES {
            responses.push(ok_json(&song_json(&format!("lru-{idx}"))));
        }
        // 3. Parallel All where both All & Songs return empty -> fallback
        responses.push(ok_json("{}"));
        responses.push(ok_json("{}"));
        // 4. Parallel All where All returns 503 & Songs returns 429 -> RateLimited
        responses.push(status_response(503));
        responses.push(status_response(429));

        let http = Arc::new(MockHttpClient::with_responses(responses));
        let audio = Arc::new(StubAudioSource::with_result(Ok(SearchResult {
            tracks: vec![Track {
                id: TrackId {
                    provider: ProviderId::YouTube,
                    external_id: "fb-all-1".to_string(),
                },
                title: "Fallback Song".to_string(),
                artist: "Fallback Artist".to_string(),
                album: Some("Album".to_string()),
                duration_ms: 180_000,
                artwork_url: None,
                explicit: false,
            }],
            albums: Vec::new(),
            artists: Vec::new(),
        })));

        let resolver = MusicSearchResolver::new(http.clone(), audio).with_locale("es", "PE");

        // Empty query returns None from lookup_cached_search
        assert!(resolver
            .lookup_cached_search("   ", MusicSearchFilter::Songs, None)
            .is_none());
        assert!(resolver
            .lookup_cached_search("miss", MusicSearchFilter::Songs, None)
            .is_none());

        let auth = YouTubeAuthSession::parse("SAPISID=test_sapisid; SID=test_sid")
            .expect("valid auth session");
        let auth_res = resolver
            .search_music_with_auth("auth query", MusicSearchFilter::Songs, Some(&auth))
            .unwrap();
        assert_eq!(auth_res.songs.len(), 1);
        let warm = resolver
            .lookup_cached_search("auth query", MusicSearchFilter::Songs, Some(&auth))
            .expect("warm cache hit");
        assert_eq!(warm.songs[0].id.external_id, "auth-1");
        // Second search_music_with_auth hits internal cache directly
        let warm2 = resolver
            .search_music_with_auth("auth query", MusicSearchFilter::Songs, Some(&auth))
            .unwrap();
        assert_eq!(warm2.songs[0].id.external_id, "auth-1");

        // Trigger LRU eviction across MAX_MUSIC_SEARCH_CACHE_ENTRIES + 1 unique queries
        for idx in 0..=MAX_MUSIC_SEARCH_CACHE_ENTRIES {
            let res = resolver
                .search_music(&format!("q-{idx}"), MusicSearchFilter::Songs)
                .unwrap();
            assert_eq!(res.songs.len(), 1);
        }

        // set_locale clears/rotates cache key and normalizes "ZZ" -> "US"
        resolver.set_locale("en", "ZZ");
        let fb = resolver
            .search_music("empty all", MusicSearchFilter::All)
            .unwrap();
        assert_eq!(fb.songs.len(), 1);
        assert_eq!(fb.songs[0].id.external_id, "fb-all-1");

        assert!(matches!(
            resolver.search_music("rate limited all", MusicSearchFilter::All),
            Err(PlaybackError::RateLimited { .. })
        ));

        // TTL=0 disables lookup_cached_search
        let mut no_cache = MusicSearchResolver::new(
            Arc::new(MockHttpClient::with_responses(Vec::new())),
            Arc::new(StubAudioSource::with_result(Ok(SearchResult {
                tracks: Vec::new(),
                albums: Vec::new(),
                artists: Vec::new(),
            }))),
        );
        no_cache.cache_ttl_ms = 0;
        assert!(no_cache
            .lookup_cached_search("anything", MusicSearchFilter::Songs, None)
            .is_none());
    }

    #[cfg(feature = "http-client")]
    #[test]
    #[ignore = "live network probe against real YouTube Music InnerTube /search"]
    fn live_probe_music_search_atv_priority_and_global_locale() {
        use crate::providers::http_client::RustlsHttpClient;
        use crate::providers::youtube::YouTubeAudioSourceProvider;

        let http = Arc::new(RustlsHttpClient::new());
        let audio = Arc::new(YouTubeAudioSourceProvider::new(
            Arc::clone(&http) as Arc<dyn HttpClient>
        ));

        // 1. End-to-end MusicSearchResolver initialized with ("es", "ZZ") -> must normalize gl to US!
        let resolver = MusicSearchResolver::new(http, audio).with_locale("es", "ZZ");
        for query in ["colgado en tus manos", "Post Malone I Like You"] {
            let res = resolver
                .search_music(query, MusicSearchFilter::All)
                .expect("live search All");
            println!(
                "[LIVE] RESOLVER All query={query:?} top={:?} songs={} first_songs={:?} videos={}",
                res.top_result
                    .as_ref()
                    .map(|t| (&t.kind, &t.title, &t.subtitle)),
                res.songs.len(),
                res.songs
                    .iter()
                    .take(3)
                    .map(|s| (
                        &s.id.external_id,
                        &s.title,
                        &s.artist,
                        &s.album,
                        &s.artwork_url
                    ))
                    .collect::<Vec<_>>(),
                res.videos.len(),
            );
            assert!(
                !res.songs.is_empty(),
                "expected non-empty songs for {query}"
            );
            let first = &res.songs[0];
            assert!(
                !has_official_video_title_tag(&first.title),
                "first song must be an official studio ATV track, not a music video: {:?}",
                first.title
            );
            assert!(
                first
                    .artwork_url
                    .as_deref()
                    .is_some_and(|u| u.contains("googleusercontent.com")),
                "first song should carry square YouTube Music album artwork: {:?}",
                first.artwork_url
            );
            assert!(
                res.top_result
                    .as_ref()
                    .is_some_and(|top| top.kind == MusicSearchItemKind::Song),
                "expected top_result to promote studio Song for {query}, got: {:?}",
                res.top_result
            );
        }
    }
}
