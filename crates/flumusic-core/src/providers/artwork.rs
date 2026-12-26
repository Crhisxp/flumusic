use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::domain::Track;
use crate::providers::http::{HttpClient, HttpRequest};
use crate::providers::lyrics::lrclib::percent_encode;
use crate::providers::lyrics::normalize::{
    canonical_lyrics_cache_key, fallback_non_empty, normalize_artist_for_lyrics,
    normalize_title_for_lyrics, text_similarity_score,
};
use crate::storage::MetadataSyncProvider;

/// Default base URL for the iTunes Search API.
pub const ITUNES_SEARCH_BASE_URL: &str = "https://itunes.apple.com";

/// Default base URL for the Deezer Public API.
pub const DEEZER_API_BASE_URL: &str = "https://api.deezer.com";

/// Default HTTP connect/read timeout (4 seconds) for artwork lookups.
pub const DEFAULT_ARTWORK_TIMEOUT_MS: u64 = 4_000;

const ARTWORK_USER_AGENT: &str = "Flumusic/0.1.0";

#[derive(Deserialize)]
struct ItunesSearchResponse {
    results: Option<Vec<ItunesTrackItem>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItunesTrackItem {
    track_name: Option<String>,
    artist_name: Option<String>,
    artwork_url_100: Option<String>,
    track_time_millis: Option<u64>,
}

#[derive(Deserialize)]
struct DeezerSearchResponse {
    data: Option<Vec<DeezerTrackItem>>,
}

#[derive(Deserialize)]
struct DeezerTrackItem {
    title: Option<String>,
    artist: Option<DeezerArtist>,
    album: Option<DeezerAlbum>,
    duration: Option<u64>,
}

#[derive(Deserialize)]
struct DeezerArtist {
    name: Option<String>,
}

#[derive(Deserialize)]
struct DeezerAlbum {
    cover_xl: Option<String>,
    cover_big: Option<String>,
}

enum LookupOutcome {
    Found(String),
    NotFound,
    NetworkError,
}

/// Returns `true` when `url` points to a YouTube video thumbnail (`i.ytimg.com`,
/// `i9.ytimg.com`, `img.youtube.com`) or a `googleusercontent` image with non-square
/// `w<W>-h<H>` dimensions (`W != H`).
pub fn is_video_thumbnail_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }

    let Some(host) = extract_url_host(trimmed) else {
        return false;
    };

    if matches!(
        host.as_str(),
        "i.ytimg.com" | "i9.ytimg.com" | "img.youtube.com"
    ) {
        return true;
    }

    if is_googleusercontent_host(&host) {
        if let Some((width, height)) = extract_wh_dimensions(trimmed) {
            return width != height;
        }
    }

    false
}

/// Upgrades a YouTube Music square cover URL (`lh3.googleusercontent.com` / `yt3.ggpht.com`
/// with `=w<N>-h<N>...` or `=s<N>...`) to 600x600 resolution. Returns `None` for video
/// thumbnails or non-YouTube-Music artwork URLs.
pub fn upgrade_square_artwork_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || is_video_thumbnail_url(trimmed) {
        return None;
    }

    let host = extract_url_host(trimmed)?;
    if !is_googleusercontent_host(&host) && host != "yt3.ggpht.com" {
        return None;
    }

    let (base_and_path, suffix_sep_and_rest) = match trimmed.split_once(['?', '#']) {
        Some((before, _)) => {
            let split_idx = before.len();
            (before, trimmed.get(split_idx..).unwrap_or(""))
        }
        None => (trimmed, ""),
    };

    let eq_idx = base_and_path.rfind('=')?;
    let prefix = base_and_path.get(..eq_idx)?;
    let size_token = base_and_path.get(eq_idx + 1..)?;
    if size_token.is_empty() {
        return None;
    }

    if let Some((width, height)) = parse_wh_token(size_token) {
        if width > 0 && width == height {
            return Some(format!("{prefix}=w600-h600-l90-rj{suffix_sep_and_rest}"));
        }
        return None;
    }

    if let Some(after_s) = size_token
        .strip_prefix('s')
        .or_else(|| size_token.strip_prefix('S'))
    {
        let digits: String = after_s
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect();
        if let Ok(size) = digits.parse::<u64>() {
            if size > 0 {
                return Some(format!("{prefix}=s600{suffix_sep_and_rest}"));
            }
        }
    }

    None
}

/// Resolves real square album/single artwork via YouTube Music square URL upgrade,
/// SQLite `artwork_cache`, iTunes Search API, and Deezer Public API fallback.
pub struct AlbumArtworkResolver {
    http: Arc<dyn HttpClient>,
    cache: Arc<dyn MetadataSyncProvider>,
    itunes_base_url: String,
    deezer_base_url: String,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl AlbumArtworkResolver {
    pub fn new(http: Arc<dyn HttpClient>, cache: Arc<dyn MetadataSyncProvider>) -> Self {
        Self::with_base_urls(http, cache, ITUNES_SEARCH_BASE_URL, DEEZER_API_BASE_URL)
    }

    pub fn with_base_urls(
        http: Arc<dyn HttpClient>,
        cache: Arc<dyn MetadataSyncProvider>,
        itunes_base_url: impl Into<String>,
        deezer_base_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            cache,
            itunes_base_url: itunes_base_url.into().trim_end_matches('/').to_string(),
            deezer_base_url: deezer_base_url.into().trim_end_matches('/').to_string(),
            clock: Arc::new(system_epoch_ms),
        }
    }

    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    /// Resolves the best album/single artwork URL for `track`.
    ///
    /// Never fails or blocks on network errors: falls back to `track.artwork_url`
    /// without persisting a negative cache entry when a transient network failure occurs.
    pub fn resolve_artwork(&self, track: &Track) -> Option<String> {
        if let Some(existing) = track.artwork_url.as_deref() {
            if let Some(upgraded) = upgrade_square_artwork_url(existing) {
                return Some(upgraded);
            }
        }

        let now_ms = (self.clock)();
        let canonical_key =
            canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);

        if let Ok(Some(cached_entry)) = self.cache.load_artwork_cache(&canonical_key, now_ms) {
            return match cached_entry {
                Some(url) => Some(url),
                None => track.artwork_url.clone(),
            };
        }

        let norm_title =
            fallback_non_empty(&normalize_title_for_lyrics(&track.title), &track.title);
        let norm_artist =
            fallback_non_empty(&normalize_artist_for_lyrics(&track.artist), &track.artist);
        if norm_title.is_empty() && norm_artist.is_empty() {
            return track.artwork_url.clone();
        }

        let mut saw_network_error = false;

        match self.query_itunes(track, &norm_title, &norm_artist) {
            LookupOutcome::Found(url) => {
                let _ = self
                    .cache
                    .save_artwork_cache(&canonical_key, Some(&url), now_ms);
                return Some(url);
            }
            LookupOutcome::NotFound => {}
            LookupOutcome::NetworkError => {
                saw_network_error = true;
            }
        }

        match self.query_deezer(track, &norm_title, &norm_artist) {
            LookupOutcome::Found(url) => {
                let _ = self
                    .cache
                    .save_artwork_cache(&canonical_key, Some(&url), now_ms);
                return Some(url);
            }
            LookupOutcome::NotFound => {}
            LookupOutcome::NetworkError => {
                saw_network_error = true;
            }
        }

        if !saw_network_error {
            let _ = self.cache.save_artwork_cache(&canonical_key, None, now_ms);
        }

        track.artwork_url.clone()
    }

    fn build_request(&self, url: String) -> HttpRequest {
        HttpRequest::get(url)
            .with_header("User-Agent", ARTWORK_USER_AGENT)
            .with_timeouts(DEFAULT_ARTWORK_TIMEOUT_MS, DEFAULT_ARTWORK_TIMEOUT_MS)
    }

    fn query_itunes(&self, track: &Track, norm_title: &str, norm_artist: &str) -> LookupOutcome {
        let term = build_encoded_term(norm_artist, norm_title);
        let url = format!(
            "{}/search?term={term}&entity=song&limit=5",
            self.itunes_base_url
        );

        let Ok(response) = self.http.get(&self.build_request(url)) else {
            return LookupOutcome::NetworkError;
        };

        if response.status != 200 {
            return if response.status == 404 {
                LookupOutcome::NotFound
            } else {
                LookupOutcome::NetworkError
            };
        }

        let Ok(parsed) = serde_json::from_str::<ItunesSearchResponse>(&response.body) else {
            return LookupOutcome::NetworkError;
        };

        let items = parsed.results.unwrap_or_default();
        let target_title = norm_title.to_lowercase();
        let target_artist = norm_artist.to_lowercase();

        let mut best: Option<(String, i64)> = None;
        for item in items {
            let Some(raw_art) = item
                .artwork_url_100
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            else {
                continue;
            };

            let cand_title = item
                .track_name
                .as_deref()
                .map(normalize_title_for_lyrics)
                .unwrap_or_default()
                .to_lowercase();
            let cand_artist = item
                .artist_name
                .as_deref()
                .map(normalize_artist_for_lyrics)
                .unwrap_or_default()
                .to_lowercase();

            let Some(score) = score_artwork_candidate(
                &target_title,
                &target_artist,
                track.duration_ms,
                &cand_title,
                &cand_artist,
                item.track_time_millis.unwrap_or(0),
            ) else {
                continue;
            };

            let upgraded = upgrade_itunes_artwork_url(raw_art);
            if best
                .as_ref()
                .is_none_or(|(_, best_score)| score > *best_score)
            {
                best = Some((upgraded, score));
            }
        }

        match best {
            Some((url, _)) => LookupOutcome::Found(url),
            None => LookupOutcome::NotFound,
        }
    }

    fn query_deezer(&self, track: &Track, norm_title: &str, norm_artist: &str) -> LookupOutcome {
        let query = build_encoded_term(norm_artist, norm_title);
        let url = format!("{}/search?q={query}&limit=5", self.deezer_base_url);

        let Ok(response) = self.http.get(&self.build_request(url)) else {
            return LookupOutcome::NetworkError;
        };

        if response.status != 200 {
            return if response.status == 404 {
                LookupOutcome::NotFound
            } else {
                LookupOutcome::NetworkError
            };
        }

        let Ok(parsed) = serde_json::from_str::<DeezerSearchResponse>(&response.body) else {
            return LookupOutcome::NetworkError;
        };

        let items = parsed.data.unwrap_or_default();
        let target_title = norm_title.to_lowercase();
        let target_artist = norm_artist.to_lowercase();

        let mut best: Option<(String, i64)> = None;
        for item in items {
            let Some(cover_url) = item.album.as_ref().and_then(|album| {
                album
                    .cover_xl
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .or_else(|| {
                        album
                            .cover_big
                            .as_deref()
                            .map(str::trim)
                            .filter(|u| !u.is_empty())
                    })
            }) else {
                continue;
            };

            let cand_title = item
                .title
                .as_deref()
                .map(normalize_title_for_lyrics)
                .unwrap_or_default()
                .to_lowercase();
            let cand_artist = item
                .artist
                .as_ref()
                .and_then(|a| a.name.as_deref())
                .map(normalize_artist_for_lyrics)
                .unwrap_or_default()
                .to_lowercase();
            let cand_duration_ms = item.duration.unwrap_or(0).saturating_mul(1_000);

            let Some(score) = score_artwork_candidate(
                &target_title,
                &target_artist,
                track.duration_ms,
                &cand_title,
                &cand_artist,
                cand_duration_ms,
            ) else {
                continue;
            };

            if best
                .as_ref()
                .is_none_or(|(_, best_score)| score > *best_score)
            {
                best = Some((cover_url.to_string(), score));
            }
        }

        match best {
            Some((url, _)) => LookupOutcome::Found(url),
            None => LookupOutcome::NotFound,
        }
    }
}

fn score_artwork_candidate(
    target_title: &str,
    target_artist: &str,
    target_duration_ms: u64,
    cand_title: &str,
    cand_artist: &str,
    cand_duration_ms: u64,
) -> Option<i64> {
    let title_score = text_similarity_score(target_title, cand_title);
    if title_score <= 0 {
        return None;
    }

    let artist_score = if target_artist.is_empty() {
        0
    } else {
        let score = text_similarity_score(target_artist, cand_artist);
        if score <= 0 {
            return None;
        }
        score
    };

    if target_duration_ms > 0
        && cand_duration_ms > 0
        && target_duration_ms.abs_diff(cand_duration_ms) > 15_000
    {
        return None;
    }

    Some(title_score * 2 + artist_score)
}

fn upgrade_itunes_artwork_url(raw: &str) -> String {
    if raw.contains("100x100bb") {
        raw.replace("100x100bb", "600x600bb")
    } else if raw.contains("100x100") {
        raw.replace("100x100", "600x600")
    } else {
        raw.to_string()
    }
}

fn build_encoded_term(artist: &str, title: &str) -> String {
    match (artist.is_empty(), title.is_empty()) {
        (false, false) => format!("{}+{}", percent_encode(artist), percent_encode(title)),
        (true, false) => percent_encode(title),
        (false, true) => percent_encode(artist),
        (true, true) => String::new(),
    }
}

fn extract_url_host(url: &str) -> Option<String> {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = after_scheme.split(['/', '?', '#']).next()?.trim();
    if authority.is_empty() {
        return None;
    }
    let host_no_user = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_no_user
        .split(':')
        .next()
        .unwrap_or(host_no_user)
        .trim()
        .to_ascii_lowercase();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

fn is_googleusercontent_host(host: &str) -> bool {
    host == "googleusercontent.com" || host.ends_with(".googleusercontent.com")
}

fn extract_wh_dimensions(url: &str) -> Option<(u64, u64)> {
    let mut cursor = 0usize;
    while let Some(tail) = url.get(cursor..) {
        let rel = tail.find(['=', '-', '?', '&'])?;
        let sep_idx = cursor + rel;
        let candidate = url.get(sep_idx + 1..).unwrap_or("");
        if let Some(dims) = parse_wh_token(candidate) {
            return Some(dims);
        }
        cursor = sep_idx + 1;
    }
    None
}

fn parse_wh_token(token: &str) -> Option<(u64, u64)> {
    let rest = token
        .strip_prefix('w')
        .or_else(|| token.strip_prefix('W'))?;
    let width_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if width_digits.is_empty() {
        return None;
    }
    let after_width = rest.get(width_digits.len()..)?;
    let after_dash_h = after_width
        .strip_prefix("-h")
        .or_else(|| after_width.strip_prefix("-H"))?;
    let height_digits: String = after_dash_h
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if height_digits.is_empty() {
        return None;
    }

    let width = width_digits.parse::<u64>().ok()?;
    let height = height_digits.parse::<u64>().ok()?;
    Some((width, height))
}

fn system_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use crate::domain::{PlaybackError, ProviderId, TrackId};
    use crate::providers::http::HttpResponse;
    use crate::storage::{
        SqliteMetadataStore, ARTWORK_CACHE_TTL_MS, ARTWORK_NEGATIVE_CACHE_TTL_MS,
    };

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
                .expect("unexpected extra HTTP request")
        }
    }

    fn ok_json(body: &str) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.to_string(),
        })
    }

    fn sample_track(artwork_url: Option<&str>) -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "yt-art-1".to_string(),
            },
            title: "Instant Crush (Official Video)".to_string(),
            artist: "Daft Punk - Topic".to_string(),
            album: Some("Random Access Memories".to_string()),
            duration_ms: 337_000,
            artwork_url: artwork_url.map(ToString::to_string),
            explicit: false,
        }
    }

    #[test]
    fn detects_video_thumbnails_and_upgrades_yt_music_square_covers() {
        assert!(is_video_thumbnail_url(
            "https://i.ytimg.com/vi/abc/hqdefault.jpg"
        ));
        assert!(is_video_thumbnail_url(
            "https://i9.ytimg.com/vi/abc/maxresdefault.jpg"
        ));
        assert!(is_video_thumbnail_url(
            "https://img.youtube.com/vi/abc/0.jpg"
        ));
        assert!(is_video_thumbnail_url(
            "https://lh3.googleusercontent.com/xyz=w320-h180-l90-rj"
        ));
        assert!(!is_video_thumbnail_url(
            "https://lh3.googleusercontent.com/xyz=w120-h120-l90-rj"
        ));
        assert!(!is_video_thumbnail_url(""));

        assert_eq!(
            upgrade_square_artwork_url("https://lh3.googleusercontent.com/abc=w120-h120-l90-rj"),
            Some("https://lh3.googleusercontent.com/abc=w600-h600-l90-rj".to_string())
        );
        assert_eq!(
            upgrade_square_artwork_url("https://yt3.ggpht.com/abc=s176-c-k-c0x00ffffff-no-rj"),
            Some("https://yt3.ggpht.com/abc=s600".to_string())
        );
        assert_eq!(
            upgrade_square_artwork_url("https://lh3.googleusercontent.com/abc=w320-h180-l90-rj"),
            None
        );
        assert_eq!(
            upgrade_square_artwork_url("https://i.ytimg.com/vi/abc/hqdefault.jpg"),
            None
        );
    }

    #[test]
    fn resolve_artwork_upgrades_square_yt_music_without_network() {
        let http = Arc::new(MockHttpClient::with_responses(Vec::new()));
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let resolver = AlbumArtworkResolver::new(http.clone(), cache);

        let track = sample_track(Some(
            "https://lh3.googleusercontent.com/cover=w120-h120-l90-rj",
        ));
        assert_eq!(
            resolver.resolve_artwork(&track),
            Some("https://lh3.googleusercontent.com/cover=w600-h600-l90-rj".to_string())
        );
        assert!(http.recorded_requests().is_empty());
    }

    #[test]
    fn resolve_artwork_queries_itunes_upgrades_to_600_and_caches_positively() {
        let now = Arc::new(AtomicU64::new(1_000));
        let now_clone = Arc::clone(&now);
        let http = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            r#"{
                "results": [
                    {
                        "trackName": "Wrong Song",
                        "artistName": "Other Artist",
                        "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/wrong/100x100bb.jpg",
                        "trackTimeMillis": 337000
                    },
                    {
                        "trackName": "Instant Crush",
                        "artistName": "Daft Punk",
                        "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/right/100x100bb.jpg",
                        "trackTimeMillis": 337500
                    }
                ]
            }"#,
        )]));
        let cache = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let resolver = AlbumArtworkResolver::with_base_urls(
            http.clone(),
            cache,
            "https://itunes.test",
            "https://deezer.test",
        )
        .with_clock(Arc::new(move || now_clone.load(Ordering::SeqCst)));

        let track = sample_track(Some("https://i.ytimg.com/vi/yt-art-1/hqdefault.jpg"));
        let resolved = resolver.resolve_artwork(&track);
        assert_eq!(
            resolved,
            Some("https://is1-ssl.mzstatic.com/image/thumb/right/600x600bb.jpg".to_string())
        );

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].url,
            "https://itunes.test/search?term=Daft%20Punk+Instant%20Crush&entity=song&limit=5"
        );
        assert_eq!(reqs[0].connect_timeout_ms, 4_000);
        assert_eq!(reqs[0].read_timeout_ms, 4_000);

        // Cache hit within 30d does not issue any extra HTTP request
        now.store(1_000 + ARTWORK_CACHE_TTL_MS - 1, Ordering::SeqCst);
        let cached = resolver.resolve_artwork(&track);
        assert_eq!(
            cached,
            Some("https://is1-ssl.mzstatic.com/image/thumb/right/600x600bb.jpg".to_string())
        );
        assert_eq!(http.recorded_requests().len(), 1);
    }

    #[test]
    fn resolve_artwork_falls_back_to_deezer_and_handles_negative_cache_and_network_errors() {
        let now = Arc::new(AtomicU64::new(5_000));
        let now_clone = Arc::clone(&now);
        let orig_thumb = "https://i.ytimg.com/vi/yt-art-1/hqdefault.jpg";

        // iTunes empty -> Deezer hit
        let http_deezer = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(r#"{"results":[]}"#),
            ok_json(
                r#"{
                    "data": [
                        {
                            "title": "Instant Crush",
                            "artist": {"name": "Daft Punk"},
                            "album": {"cover_xl": "https://cdn-images.dzcdn.net/images/cover/xl.jpg", "cover_big": "https://cdn-images.dzcdn.net/images/cover/big.jpg"},
                            "duration": 337
                        }
                    ]
                }"#,
            ),
        ]));
        let cache1 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let resolver1 = AlbumArtworkResolver::with_base_urls(
            http_deezer.clone(),
            cache1,
            "https://itunes.test",
            "https://deezer.test",
        )
        .with_clock(Arc::new(move || now_clone.load(Ordering::SeqCst)));

        let track = sample_track(Some(orig_thumb));
        assert_eq!(
            resolver1.resolve_artwork(&track),
            Some("https://cdn-images.dzcdn.net/images/cover/xl.jpg".to_string())
        );
        assert_eq!(http_deezer.recorded_requests().len(), 2);

        // Both iTunes and Deezer miss -> caches negative for 7d and returns original artwork_url
        let http_miss = Arc::new(MockHttpClient::with_responses(vec![
            ok_json(r#"{"results":[]}"#),
            ok_json(r#"{"data":[]}"#),
            ok_json(r#"{"results":[]}"#),
            ok_json(r#"{"data":[]}"#),
        ]));
        let now_miss = Arc::new(AtomicU64::new(10_000));
        let now_miss_clone = Arc::clone(&now_miss);
        let cache2 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let resolver2 = AlbumArtworkResolver::with_base_urls(
            http_miss.clone(),
            cache2.clone(),
            "https://itunes.test",
            "https://deezer.test",
        )
        .with_clock(Arc::new(move || now_miss_clone.load(Ordering::SeqCst)));

        assert_eq!(
            resolver2.resolve_artwork(&track),
            Some(orig_thumb.to_string())
        );
        assert_eq!(http_miss.recorded_requests().len(), 2);

        // Negative cache hit avoids HTTP requests before 7d expiry
        now_miss.store(10_000 + ARTWORK_NEGATIVE_CACHE_TTL_MS - 1, Ordering::SeqCst);
        assert_eq!(
            resolver2.resolve_artwork(&track),
            Some(orig_thumb.to_string())
        );
        assert_eq!(http_miss.recorded_requests().len(), 2);

        // After 7d expiry, refetches
        now_miss.store(10_000 + ARTWORK_NEGATIVE_CACHE_TTL_MS, Ordering::SeqCst);
        assert_eq!(
            resolver2.resolve_artwork(&track),
            Some(orig_thumb.to_string())
        );
        assert_eq!(http_miss.recorded_requests().len(), 4);

        // Network failure degrades silently to original artwork_url WITHOUT negative caching
        let http_net_err = Arc::new(MockHttpClient::with_responses(vec![
            Err(PlaybackError::NetworkUnavailable {
                detail: "itunes down".to_string(),
                recoverable: true,
            }),
            Err(PlaybackError::NetworkUnavailable {
                detail: "deezer down".to_string(),
                recoverable: true,
            }),
        ]));
        let cache3 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let resolver3 = AlbumArtworkResolver::with_base_urls(
            http_net_err,
            cache3.clone(),
            "https://itunes.test",
            "https://deezer.test",
        );
        assert_eq!(
            resolver3.resolve_artwork(&track),
            Some(orig_thumb.to_string())
        );
        let key = canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);
        assert!(cache3.load_artwork_cache(&key, 20_000).unwrap().is_none());
    }

    #[test]
    fn covers_artwork_edge_cases_deezer_cover_big_and_bad_statuses() {
        assert_eq!(
            upgrade_square_artwork_url("https://lh3.googleusercontent.com/abc=w120-h120?foo=1"),
            Some("https://lh3.googleusercontent.com/abc=w600-h600-l90-rj?foo=1".to_string())
        );
        assert_eq!(
            upgrade_square_artwork_url("https://lh3.googleusercontent.com/abc=s0"),
            None
        );
        assert_eq!(
            upgrade_square_artwork_url("https://example.com/abc=s200"),
            None
        );
        assert_eq!(
            upgrade_square_artwork_url("https://lh3.googleusercontent.com/abc="),
            None
        );
        assert!(!is_video_thumbnail_url("https://"));

        let track = sample_track(Some("https://i.ytimg.com/vi/abc/hqdefault.jpg"));

        // iTunes 404 + Deezer cover_big fallback (when cover_xl missing)
        let http_big = Arc::new(MockHttpClient::with_responses(vec![
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: String::new(),
            }),
            ok_json(
                r#"{"data":[{"title":"Instant Crush","artist":{"name":"Daft Punk"},"album":{"cover_xl":"","cover_big":"https://cdn.dz/big.jpg"},"duration":337}]}"#,
            ),
        ]));
        let cache1 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let res1 = AlbumArtworkResolver::with_base_urls(
            http_big,
            cache1,
            "https://itunes.test",
            "https://deezer.test",
        )
        .resolve_artwork(&track);
        assert_eq!(res1, Some("https://cdn.dz/big.jpg".to_string()));

        // iTunes 500 + Deezer 404 -> saw_network_error = true -> does not negative cache
        let http_500_404 = Arc::new(MockHttpClient::with_responses(vec![
            Ok(HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: String::new(),
            }),
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: String::new(),
            }),
        ]));
        let cache2 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let resolver2 = AlbumArtworkResolver::with_base_urls(
            http_500_404,
            cache2.clone(),
            "https://itunes.test",
            "https://deezer.test",
        );
        assert_eq!(resolver2.resolve_artwork(&track), track.artwork_url.clone());
        let key = canonical_lyrics_cache_key(&track.title, &track.artist, track.duration_ms);
        assert!(cache2.load_artwork_cache(&key, 1_000).unwrap().is_none());

        // iTunes 100x100 (without bb) + invalid JSON / duration mismatch rejected
        let http_100 = Arc::new(MockHttpClient::with_responses(vec![ok_json(
            r#"{"results":[
                {"trackName":"Instant Crush","artistName":"Wrong Artist","artworkUrl100":"https://x/100x100.jpg","trackTimeMillis":337000},
                {"trackName":"Instant Crush","artistName":"Daft Punk","artworkUrl100":"https://x/100x100.jpg","trackTimeMillis":100000},
                {"trackName":"Instant Crush","artistName":"Daft Punk","artworkUrl100":"https://x/100x100.jpg","trackTimeMillis":338000}
            ]}"#,
        )]));
        let cache3 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let res3 = AlbumArtworkResolver::with_base_urls(
            http_100,
            cache3,
            "https://itunes.test",
            "https://deezer.test",
        )
        .resolve_artwork(&track);
        assert_eq!(res3, Some("https://x/600x600.jpg".to_string()));

        // Empty title & artist short-circuits without network
        let empty_track = Track {
            title: "   ".to_string(),
            artist: "  ".to_string(),
            ..track
        };
        let http_empty = Arc::new(MockHttpClient::with_responses(Vec::new()));
        let cache4 = Arc::new(SqliteMetadataStore::open_in_memory().unwrap());
        let res4 =
            AlbumArtworkResolver::new(http_empty.clone(), cache4).resolve_artwork(&empty_track);
        assert_eq!(res4, empty_track.artwork_url);
        assert!(http_empty.recorded_requests().is_empty());
    }
}
