use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};

use crate::audio::{EqBand, EqProfile};
use crate::domain::{
    AppPreferences, AudioQuality, AudioQueue, CacheClearScope, DownloadStatus, DownloadedTrackInfo,
    LyricsKind, LyricsLine, LyricsPayload, LyricsSource, LyricsWord, PlaybackError, Playlist,
    ProviderId, QueueSnapshot, RepeatMode, StorageStats, Track, TrackId,
};
use crate::providers::lyrics::lyrics_kind_rank;
use crate::storage::{
    clamp_lyrics_offset_ms, MetadataSyncProvider, ARTWORK_CACHE_TTL_MS,
    ARTWORK_NEGATIVE_CACHE_TTL_MS, LYRICS_CACHE_TTL_MS, LYRICS_NEGATIVE_CACHE_TTL_MS,
    LYRICS_TRANSLATION_CACHE_TTL_MS,
};

const MIGRATION_001: &str = r#"
CREATE TABLE IF NOT EXISTS tracks (
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT,
    duration_ms INTEGER NOT NULL,
    artwork_url TEXT,
    explicit INTEGER NOT NULL,
    PRIMARY KEY (provider, external_id)
);

CREATE TABLE IF NOT EXISTS favorites (
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    added_at_epoch_ms INTEGER NOT NULL,
    PRIMARY KEY (provider, external_id),
    FOREIGN KEY (provider, external_id) REFERENCES tracks (provider, external_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_favorites_added_at
    ON favorites (added_at_epoch_ms DESC);

CREATE TABLE IF NOT EXISTS playlists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    created_at_epoch_ms INTEGER NOT NULL,
    updated_at_epoch_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_tracks (
    playlist_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    PRIMARY KEY (playlist_id, position),
    UNIQUE (playlist_id, provider, external_id),
    FOREIGN KEY (playlist_id) REFERENCES playlists (id) ON DELETE CASCADE,
    FOREIGN KEY (provider, external_id) REFERENCES tracks (provider, external_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS playback_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    played_at_epoch_ms INTEGER NOT NULL,
    FOREIGN KEY (provider, external_id) REFERENCES tracks (provider, external_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_playback_history_played_at
    ON playback_history (played_at_epoch_ms DESC, id DESC);

CREATE TABLE IF NOT EXISTS lyrics_cache (
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    source TEXT NOT NULL,
    lines_json TEXT NOT NULL,
    cached_at_epoch_ms INTEGER NOT NULL,
    PRIMARY KEY (provider, external_id)
);
"#;

const MIGRATION_002: &str = r#"
CREATE TABLE IF NOT EXISTS lyrics_cache_v2 (
    canonical_key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    source TEXT NOT NULL,
    lines_json TEXT NOT NULL,
    cached_at_epoch_ms INTEGER NOT NULL,
    expires_at_epoch_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_lyrics_cache_v2_expires_at
    ON lyrics_cache_v2 (expires_at_epoch_ms);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

const MIGRATION_003: &str = r#"
CREATE TABLE IF NOT EXISTS artwork_cache (
    canonical_key TEXT PRIMARY KEY,
    artwork_url TEXT,
    cached_at_epoch_ms INTEGER NOT NULL,
    expires_at_epoch_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_artwork_cache_expires_at
    ON artwork_cache (expires_at_epoch_ms);
"#;

const MIGRATION_004: &str = r#"
CREATE TABLE IF NOT EXISTS home_feed_cache (
    cache_key TEXT PRIMARY KEY,
    payload_json TEXT NOT NULL,
    cached_at_epoch_ms INTEGER NOT NULL,
    expires_at_epoch_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_home_feed_cache_expires_at
    ON home_feed_cache (expires_at_epoch_ms);
"#;

const MIGRATION_005: &str = r#"
CREATE TABLE IF NOT EXISTS queue_state (
    singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
    queue_json TEXT NOT NULL,
    current_index INTEGER,
    position_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_epoch_ms INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS downloads (
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    status TEXT NOT NULL,
    progress_percent INTEGER NOT NULL DEFAULT 0,
    file_path TEXT,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    is_auto_download INTEGER NOT NULL DEFAULT 0,
    downloaded_at_epoch_ms INTEGER NOT NULL DEFAULT 0,
    last_played_at_epoch_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (provider, external_id),
    FOREIGN KEY (provider, external_id) REFERENCES tracks (provider, external_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_downloads_auto_lru
    ON downloads (is_auto_download, last_played_at_epoch_ms ASC);
"#;

const MIGRATION_006: &str = r#"
CREATE TABLE IF NOT EXISTS lyrics_translation_cache (
    canonical_key TEXT NOT NULL,
    mode TEXT NOT NULL,
    target_lang TEXT NOT NULL,
    lines_hash TEXT NOT NULL,
    lines_json TEXT NOT NULL,
    detected_lang TEXT,
    cached_at_epoch_ms INTEGER NOT NULL,
    expires_at_epoch_ms INTEGER NOT NULL,
    PRIMARY KEY (canonical_key, mode, target_lang, lines_hash)
);

CREATE INDEX IF NOT EXISTS idx_lyrics_translation_cache_expires_at
    ON lyrics_translation_cache (expires_at_epoch_ms);
"#;

const MIGRATION_007: &str = r#"
CREATE TABLE IF NOT EXISTS eq_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    preamp_db REAL NOT NULL,
    limiter_enabled INTEGER NOT NULL,
    bands_json TEXT NOT NULL,
    updated_at_epoch_ms INTEGER NOT NULL
);
"#;

const MIGRATIONS: &[(i64, &str)] = &[
    (1, MIGRATION_001),
    (2, MIGRATION_002),
    (3, MIGRATION_003),
    (4, MIGRATION_004),
    (5, MIGRATION_005),
    (6, MIGRATION_006),
    (7, MIGRATION_007),
];

const SETTING_LYRICS_OFFSET_MS: &str = "lyrics_offset_ms";
const SETTING_YOUTUBE_AUTH_COOKIES: &str = "ytm_auth_cookies";
const SETTING_APP_PREFERENCES_JSON: &str = "app_preferences_json";
const SETTING_ACTIVE_EQ_PROFILE_JSON: &str = "active_eq_profile_json";

fn default_prefer_word_by_word() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize)]
struct AppPreferencesDto {
    audio_quality_wifi: String,
    audio_quality_cellular: String,
    autoplay_enabled: bool,
    lyrics_provider_order: Vec<String>,
    #[serde(default)]
    disabled_lyrics_providers: Vec<String>,
    #[serde(default = "default_prefer_word_by_word")]
    prefer_word_by_word: bool,
    audio_cache_limit_mb: u32,
    offline_only_mode: bool,
    smart_download_enabled: bool,
    smart_download_wifi_only: bool,
    smart_download_limit_mb: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackDto {
    provider: String,
    external_id: String,
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: u64,
    artwork_url: Option<String>,
    explicit: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct QueuePayloadDto {
    items: Vec<TrackDto>,
    repeat_mode: String,
    shuffle_enabled: bool,
    shuffle_order: Vec<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
struct LyricsWordDto {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct LyricsLineDto {
    start_ms: u64,
    end_ms: Option<u64>,
    text: String,
    words: Option<Vec<LyricsWordDto>>,
}

/// SQLite-backed implementation of [`MetadataSyncProvider`].
pub struct SqliteMetadataStore {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
}

impl SqliteMetadataStore {
    /// Opens an isolated in-memory SQLite metadata store and runs migrations.
    pub fn open_in_memory() -> Result<Self, PlaybackError> {
        let mut conn = Connection::open_in_memory()
            .map_err(|err| storage_error("open_in_memory", err.to_string()))?;
        configure_and_migrate(&mut conn, "open_in_memory")?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: None,
        })
    }

    /// Opens (or creates) a file-backed SQLite metadata store and runs migrations.
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, PlaybackError> {
        let path_buf = path.as_ref().to_path_buf();
        let mut conn = Connection::open(&path_buf)
            .map_err(|err| storage_error("open_file", err.to_string()))?;
        configure_and_migrate(&mut conn, "open_file")?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: Some(path_buf),
        })
    }

    fn lock_conn(&self, operation: &str) -> Result<MutexGuard<'_, Connection>, PlaybackError> {
        self.conn
            .lock()
            .map_err(|err| storage_error(operation, format!("connection mutex poisoned: {err}")))
    }
}

impl MetadataSyncProvider for SqliteMetadataStore {
    fn add_favorite(&self, track: &Track, added_at_epoch_ms: u64) -> Result<(), PlaybackError> {
        let op = "add_favorite";
        let added_at = u64_to_i64(added_at_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        upsert_track(&tx, track, op)?;
        tx.execute(
            "INSERT INTO favorites (provider, external_id, added_at_epoch_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(provider, external_id) DO UPDATE SET
                added_at_epoch_ms = excluded.added_at_epoch_ms",
            params![
                provider_to_str(&track.id.provider),
                track.id.external_id,
                added_at
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn remove_favorite(&self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let op = "remove_favorite";
        let conn = self.lock_conn(op)?;
        let affected = conn
            .execute(
                "DELETE FROM favorites WHERE provider = ?1 AND external_id = ?2",
                params![provider_to_str(&track_id.provider), track_id.external_id],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(affected > 0)
    }

    fn list_favorites(&self) -> Result<Vec<Track>, PlaybackError> {
        let op = "list_favorites";
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT t.provider, t.external_id, t.title, t.artist, t.album,
                        t.duration_ms, t.artwork_url, t.explicit
                 FROM favorites f
                 JOIN tracks t
                   ON f.provider = t.provider AND f.external_id = t.external_id
                 ORDER BY f.added_at_epoch_ms DESC, t.provider ASC, t.external_id ASC",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;

        let rows = stmt
            .query_map([], |row| Ok(row_to_track(row, op)))
            .map_err(|err| storage_error(op, err.to_string()))?;

        let mut tracks = Vec::new();
        for row_res in rows {
            let track = row_res.map_err(|err| storage_error(op, err.to_string()))??;
            tracks.push(track);
        }
        Ok(tracks)
    }

    fn is_favorite(&self, track_id: &TrackId) -> Result<bool, PlaybackError> {
        let op = "is_favorite";
        let conn = self.lock_conn(op)?;
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM favorites WHERE provider = ?1 AND external_id = ?2",
                params![provider_to_str(&track_id.provider), track_id.external_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(exists.is_some())
    }

    fn create_playlist(
        &self,
        id: &str,
        name: &str,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let op = "create_playlist";
        if id.trim().is_empty() {
            return Err(storage_error(op, "playlist id must not be empty"));
        }
        if name.trim().is_empty() {
            return Err(storage_error(op, "playlist name must not be empty"));
        }

        let now = u64_to_i64(now_epoch_ms, op)?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO playlists (id, name, created_at_epoch_ms, updated_at_epoch_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, name, now, now],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        Ok(Playlist {
            id: id.to_string(),
            name: name.to_string(),
            track_ids: Vec::new(),
            created_at_epoch_ms: now_epoch_ms,
            updated_at_epoch_ms: now_epoch_ms,
        })
    }

    fn rename_playlist(
        &self,
        playlist_id: &str,
        new_name: &str,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let op = "rename_playlist";
        if new_name.trim().is_empty() {
            return Err(storage_error(op, "playlist name must not be empty"));
        }

        let now = u64_to_i64(now_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let affected = tx
            .execute(
                "UPDATE playlists SET name = ?1, updated_at_epoch_ms = ?2 WHERE id = ?3",
                params![new_name, now, playlist_id],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        if affected == 0 {
            return Err(storage_error(
                op,
                format!("playlist '{playlist_id}' not found"),
            ));
        }

        let playlist = load_playlist_tx(&tx, playlist_id, op)?;
        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(playlist)
    }

    fn delete_playlist(&self, playlist_id: &str) -> Result<bool, PlaybackError> {
        let op = "delete_playlist";
        let conn = self.lock_conn(op)?;
        let affected = conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(affected > 0)
    }

    fn add_track_to_playlist(
        &self,
        playlist_id: &str,
        track: &Track,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let op = "add_track_to_playlist";
        let now = u64_to_i64(now_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        ensure_playlist_exists(&tx, playlist_id, op)?;
        upsert_track(&tx, track, op)?;

        let provider = provider_to_str(&track.id.provider);
        let already_present: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM playlist_tracks
                 WHERE playlist_id = ?1 AND provider = ?2 AND external_id = ?3",
                params![playlist_id, provider, track.id.external_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        if already_present.is_none() {
            let next_pos: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(position) + 1, 0)
                     FROM playlist_tracks
                     WHERE playlist_id = ?1",
                    params![playlist_id],
                    |row| row.get(0),
                )
                .map_err(|err| storage_error(op, err.to_string()))?;

            tx.execute(
                "INSERT INTO playlist_tracks (playlist_id, position, provider, external_id)
                 VALUES (?1, ?2, ?3, ?4)",
                params![playlist_id, next_pos, provider, track.id.external_id],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        }

        tx.execute(
            "UPDATE playlists SET updated_at_epoch_ms = ?1 WHERE id = ?2",
            params![now, playlist_id],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        let playlist = load_playlist_tx(&tx, playlist_id, op)?;
        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(playlist)
    }

    fn remove_track_from_playlist(
        &self,
        playlist_id: &str,
        track_id: &TrackId,
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let op = "remove_track_from_playlist";
        let now = u64_to_i64(now_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        ensure_playlist_exists(&tx, playlist_id, op)?;

        let deleted = tx
            .execute(
                "DELETE FROM playlist_tracks
                 WHERE playlist_id = ?1 AND provider = ?2 AND external_id = ?3",
                params![
                    playlist_id,
                    provider_to_str(&track_id.provider),
                    track_id.external_id
                ],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;

        if deleted > 0 {
            let remaining = load_playlist_track_ids(&tx, playlist_id, op)?;
            rewrite_playlist_positions(&tx, playlist_id, &remaining, op)?;
        }

        tx.execute(
            "UPDATE playlists SET updated_at_epoch_ms = ?1 WHERE id = ?2",
            params![now, playlist_id],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        let playlist = load_playlist_tx(&tx, playlist_id, op)?;
        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(playlist)
    }

    fn reorder_playlist_tracks(
        &self,
        playlist_id: &str,
        ordered_track_ids: &[TrackId],
        now_epoch_ms: u64,
    ) -> Result<Playlist, PlaybackError> {
        let op = "reorder_playlist_tracks";
        let now = u64_to_i64(now_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        ensure_playlist_exists(&tx, playlist_id, op)?;
        let current_tracks = load_playlist_track_ids(&tx, playlist_id, op)?;

        if !is_exact_permutation(&current_tracks, ordered_track_ids) {
            return Err(storage_error(
                op,
                "ordered_track_ids must be an exact permutation of existing playlist tracks",
            ));
        }

        rewrite_playlist_positions(&tx, playlist_id, ordered_track_ids, op)?;

        tx.execute(
            "UPDATE playlists SET updated_at_epoch_ms = ?1 WHERE id = ?2",
            params![now, playlist_id],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        let playlist = load_playlist_tx(&tx, playlist_id, op)?;
        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(playlist)
    }

    fn list_playlists(&self) -> Result<Vec<Playlist>, PlaybackError> {
        let op = "list_playlists";
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, created_at_epoch_ms, updated_at_epoch_ms
                 FROM playlists
                 ORDER BY created_at_epoch_ms ASC, id ASC",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;

        let rows = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let created: i64 = row.get(2)?;
                let updated: i64 = row.get(3)?;
                Ok((id, name, created, updated))
            })
            .map_err(|err| storage_error(op, err.to_string()))?;

        let mut playlists = Vec::new();
        for row_res in rows {
            let (id, name, created, updated) =
                row_res.map_err(|err| storage_error(op, err.to_string()))?;
            let track_ids = load_playlist_track_ids(&conn, &id, op)?;
            playlists.push(Playlist {
                id,
                name,
                track_ids,
                created_at_epoch_ms: i64_to_u64(created, op)?,
                updated_at_epoch_ms: i64_to_u64(updated, op)?,
            });
        }

        Ok(playlists)
    }

    fn record_playback(&self, track: &Track, played_at_epoch_ms: u64) -> Result<(), PlaybackError> {
        let op = "record_playback";
        let played_at = u64_to_i64(played_at_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        upsert_track(&tx, track, op)?;
        tx.execute(
            "INSERT INTO playback_history (provider, external_id, played_at_epoch_ms)
             VALUES (?1, ?2, ?3)",
            params![
                provider_to_str(&track.id.provider),
                track.id.external_id,
                played_at
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn list_recent_history(&self, limit: usize) -> Result<Vec<(Track, u64)>, PlaybackError> {
        let op = "list_recent_history";
        if limit == 0 {
            return Ok(Vec::new());
        }

        let limit_i64 = i64::try_from(limit).map_err(|err| storage_error(op, err.to_string()))?;
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT t.provider, t.external_id, t.title, t.artist, t.album,
                        t.duration_ms, t.artwork_url, t.explicit, g.latest_played_at
                 FROM (
                     SELECT provider, external_id,
                            MAX(played_at_epoch_ms) AS latest_played_at,
                            MAX(id) AS latest_id
                     FROM playback_history
                     GROUP BY provider, external_id
                     ORDER BY latest_played_at DESC, latest_id DESC
                     LIMIT ?1
                 ) g
                 JOIN tracks t
                   ON g.provider = t.provider AND g.external_id = t.external_id
                 ORDER BY g.latest_played_at DESC, g.latest_id DESC",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;

        let rows = stmt
            .query_map(params![limit_i64], |row| {
                let track_res = row_to_track(row, op);
                let played_at: i64 = row.get(8)?;
                Ok((track_res, played_at))
            })
            .map_err(|err| storage_error(op, err.to_string()))?;

        let mut history = Vec::new();
        for row_res in rows {
            let (track_res, played_at) =
                row_res.map_err(|err| storage_error(op, err.to_string()))?;
            let track = track_res?;
            history.push((track, i64_to_u64(played_at, op)?));
        }
        Ok(history)
    }

    fn save_lyrics_cache(
        &self,
        track_id: &TrackId,
        source: LyricsSource,
        lines: &[LyricsLine],
        cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "save_lyrics_cache";
        let cached_at = u64_to_i64(cached_at_epoch_ms, op)?;
        let dtos: Vec<LyricsLineDto> = lines.iter().map(LyricsLineDto::from).collect();
        let lines_json =
            serde_json::to_string(&dtos).map_err(|err| storage_error(op, err.to_string()))?;

        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO lyrics_cache (provider, external_id, source, lines_json, cached_at_epoch_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(provider, external_id) DO UPDATE SET
                source = excluded.source,
                lines_json = excluded.lines_json,
                cached_at_epoch_ms = excluded.cached_at_epoch_ms",
            params![
                provider_to_str(&track_id.provider),
                track_id.external_id,
                lyrics_source_to_str(source),
                lines_json,
                cached_at
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        Ok(())
    }

    fn load_lyrics_cache(
        &self,
        track_id: &TrackId,
        now_epoch_ms: u64,
    ) -> Result<Option<(Vec<LyricsLine>, LyricsSource)>, PlaybackError> {
        let op = "load_lyrics_cache";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let provider = provider_to_str(&track_id.provider);
        let row_opt: Option<(String, String, i64)> = tx
            .query_row(
                "SELECT source, lines_json, cached_at_epoch_ms
                 FROM lyrics_cache
                 WHERE provider = ?1 AND external_id = ?2",
                params![provider, track_id.external_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some((source_str, lines_json, cached_at_i64)) = row_opt else {
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        };

        let cached_at = i64_to_u64(cached_at_i64, op)?;
        if now_epoch_ms.saturating_sub(cached_at) >= LYRICS_CACHE_TTL_MS {
            tx.execute(
                "DELETE FROM lyrics_cache WHERE provider = ?1 AND external_id = ?2",
                params![provider, track_id.external_id],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        }

        let source = str_to_lyrics_source(&source_str, op)?;
        let dtos: Vec<LyricsLineDto> =
            serde_json::from_str(&lines_json).map_err(|err| storage_error(op, err.to_string()))?;
        let lines = dtos.into_iter().map(LyricsLine::from).collect();

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(Some((lines, source)))
    }

    fn clear_expired_lyrics_cache(&self, now_epoch_ms: u64) -> Result<u64, PlaybackError> {
        let op = "clear_expired_lyrics_cache";
        let now_i64 = u64_to_i64(now_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let deleted_v1 = if now_epoch_ms >= LYRICS_CACHE_TTL_MS {
            let cutoff = u64_to_i64(now_epoch_ms - LYRICS_CACHE_TTL_MS, op)?;
            tx.execute(
                "DELETE FROM lyrics_cache WHERE cached_at_epoch_ms <= ?1",
                params![cutoff],
            )
            .map_err(|err| storage_error(op, err.to_string()))?
        } else {
            0
        };

        let deleted_v2 = tx
            .execute(
                "DELETE FROM lyrics_cache_v2 WHERE expires_at_epoch_ms <= ?1",
                params![now_i64],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let total = deleted_v1.saturating_add(deleted_v2);
        u64::try_from(total).map_err(|err| storage_error(op, err.to_string()))
    }

    fn save_canonical_lyrics_cache(
        &self,
        canonical_key: &str,
        payload: &LyricsPayload,
        cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "save_canonical_lyrics_cache";
        let ttl_ms = if payload.kind == LyricsKind::None {
            LYRICS_NEGATIVE_CACHE_TTL_MS
        } else {
            LYRICS_CACHE_TTL_MS
        };
        let expires_at_epoch_ms = cached_at_epoch_ms.saturating_add(ttl_ms);
        let cached_at = u64_to_i64(cached_at_epoch_ms, op)?;
        let expires_at = u64_to_i64(expires_at_epoch_ms, op)?;
        let dtos: Vec<LyricsLineDto> = payload.lines.iter().map(LyricsLineDto::from).collect();
        let lines_json =
            serde_json::to_string(&dtos).map_err(|err| storage_error(op, err.to_string()))?;

        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let existing: Option<(String, i64)> = tx
            .query_row(
                "SELECT kind, expires_at_epoch_ms
                 FROM lyrics_cache_v2
                 WHERE canonical_key = ?1",
                params![canonical_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        if let Some((existing_kind_str, existing_expires_at)) = existing {
            let existing_kind = str_to_lyrics_kind(&existing_kind_str, op)?;
            if existing_expires_at > cached_at
                && lyrics_kind_rank(existing_kind) > lyrics_kind_rank(payload.kind)
            {
                tx.commit()
                    .map_err(|err| storage_error(op, err.to_string()))?;
                return Ok(());
            }
        }

        tx.execute(
            "INSERT INTO lyrics_cache_v2 (
                 canonical_key, kind, source, lines_json, cached_at_epoch_ms, expires_at_epoch_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(canonical_key) DO UPDATE SET
                 kind = excluded.kind,
                 source = excluded.source,
                 lines_json = excluded.lines_json,
                 cached_at_epoch_ms = excluded.cached_at_epoch_ms,
                 expires_at_epoch_ms = excluded.expires_at_epoch_ms",
            params![
                canonical_key,
                lyrics_kind_to_str(payload.kind),
                lyrics_source_to_str(payload.source),
                lines_json,
                cached_at,
                expires_at
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn load_canonical_lyrics_cache(
        &self,
        canonical_key: &str,
        now_epoch_ms: u64,
    ) -> Result<Option<LyricsPayload>, PlaybackError> {
        let op = "load_canonical_lyrics_cache";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let row_opt: Option<(String, String, String, i64)> = tx
            .query_row(
                "SELECT kind, source, lines_json, expires_at_epoch_ms
                 FROM lyrics_cache_v2
                 WHERE canonical_key = ?1",
                params![canonical_key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some((kind_str, source_str, lines_json, expires_at_i64)) = row_opt else {
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        };

        let expires_at = i64_to_u64(expires_at_i64, op)?;
        if now_epoch_ms >= expires_at {
            tx.execute(
                "DELETE FROM lyrics_cache_v2 WHERE canonical_key = ?1",
                params![canonical_key],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        }

        let kind = str_to_lyrics_kind(&kind_str, op)?;
        let source = str_to_lyrics_source(&source_str, op)?;
        let dtos: Vec<LyricsLineDto> =
            serde_json::from_str(&lines_json).map_err(|err| storage_error(op, err.to_string()))?;
        let lines = dtos.into_iter().map(LyricsLine::from).collect();

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(Some(LyricsPayload {
            kind,
            source,
            lines,
        }))
    }

    fn get_lyrics_offset_ms(&self) -> Result<i32, PlaybackError> {
        let op = "get_lyrics_offset_ms";
        let conn = self.lock_conn(op)?;
        let value_opt: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![SETTING_LYRICS_OFFSET_MS],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some(raw) = value_opt else {
            return Ok(0);
        };

        let parsed = raw
            .trim()
            .parse::<i32>()
            .map_err(|err| storage_error(op, format!("invalid lyrics_offset_ms '{raw}': {err}")))?;
        Ok(clamp_lyrics_offset_ms(parsed))
    }

    fn set_lyrics_offset_ms(&self, offset_ms: i32) -> Result<i32, PlaybackError> {
        let op = "set_lyrics_offset_ms";
        let clamped = clamp_lyrics_offset_ms(offset_ms);
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTING_LYRICS_OFFSET_MS, clamped.to_string()],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(clamped)
    }

    fn save_artwork_cache(
        &self,
        canonical_key: &str,
        artwork_url: Option<&str>,
        cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "save_artwork_cache";
        let ttl_ms = if artwork_url.is_some() {
            ARTWORK_CACHE_TTL_MS
        } else {
            ARTWORK_NEGATIVE_CACHE_TTL_MS
        };
        let expires_at_epoch_ms = cached_at_epoch_ms.saturating_add(ttl_ms);
        let cached_at = u64_to_i64(cached_at_epoch_ms, op)?;
        let expires_at = u64_to_i64(expires_at_epoch_ms, op)?;

        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO artwork_cache (
                 canonical_key, artwork_url, cached_at_epoch_ms, expires_at_epoch_ms
             ) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(canonical_key) DO UPDATE SET
                 artwork_url = excluded.artwork_url,
                 cached_at_epoch_ms = excluded.cached_at_epoch_ms,
                 expires_at_epoch_ms = excluded.expires_at_epoch_ms",
            params![canonical_key, artwork_url, cached_at, expires_at],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;

        Ok(())
    }

    fn load_artwork_cache(
        &self,
        canonical_key: &str,
        now_epoch_ms: u64,
    ) -> Result<Option<Option<String>>, PlaybackError> {
        let op = "load_artwork_cache";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let row_opt: Option<(Option<String>, i64)> = tx
            .query_row(
                "SELECT artwork_url, expires_at_epoch_ms
                 FROM artwork_cache
                 WHERE canonical_key = ?1",
                params![canonical_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some((artwork_url, expires_at_i64)) = row_opt else {
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        };

        let expires_at = i64_to_u64(expires_at_i64, op)?;
        if now_epoch_ms >= expires_at {
            tx.execute(
                "DELETE FROM artwork_cache WHERE canonical_key = ?1",
                params![canonical_key],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        }

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(Some(artwork_url))
    }

    fn save_youtube_auth_cookies(&self, cookie_header: &str) -> Result<(), PlaybackError> {
        let op = "save_youtube_auth_cookies";
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTING_YOUTUBE_AUTH_COOKIES, cookie_header],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn load_youtube_auth_cookies(&self) -> Result<Option<String>, PlaybackError> {
        let op = "load_youtube_auth_cookies";
        let conn = self.lock_conn(op)?;
        let value_opt: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![SETTING_YOUTUBE_AUTH_COOKIES],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(value_opt.filter(|v| !v.trim().is_empty()))
    }

    fn clear_youtube_auth_cookies(&self) -> Result<(), PlaybackError> {
        let op = "clear_youtube_auth_cookies";
        let conn = self.lock_conn(op)?;
        conn.execute(
            "DELETE FROM app_settings WHERE key = ?1",
            params![SETTING_YOUTUBE_AUTH_COOKIES],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn save_home_feed_cache(
        &self,
        cache_key: &str,
        payload_json: &str,
        cached_at_epoch_ms: u64,
        ttl_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "save_home_feed_cache";
        let expires_at_epoch_ms = cached_at_epoch_ms.saturating_add(ttl_ms);
        let cached_at = u64_to_i64(cached_at_epoch_ms, op)?;
        let expires_at = u64_to_i64(expires_at_epoch_ms, op)?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO home_feed_cache (
                 cache_key, payload_json, cached_at_epoch_ms, expires_at_epoch_ms
             ) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(cache_key) DO UPDATE SET
                 payload_json = excluded.payload_json,
                 cached_at_epoch_ms = excluded.cached_at_epoch_ms,
                 expires_at_epoch_ms = excluded.expires_at_epoch_ms",
            params![cache_key, payload_json, cached_at, expires_at],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn load_home_feed_cache(
        &self,
        cache_key: &str,
        now_epoch_ms: u64,
    ) -> Result<Option<String>, PlaybackError> {
        let op = "load_home_feed_cache";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let row_opt: Option<(String, i64)> = tx
            .query_row(
                "SELECT payload_json, expires_at_epoch_ms
                 FROM home_feed_cache
                 WHERE cache_key = ?1",
                params![cache_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some((payload_json, expires_at_i64)) = row_opt else {
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        };

        let expires_at = i64_to_u64(expires_at_i64, op)?;
        if now_epoch_ms >= expires_at {
            tx.execute(
                "DELETE FROM home_feed_cache WHERE cache_key = ?1",
                params![cache_key],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        }

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(Some(payload_json))
    }

    fn load_app_preferences(&self) -> Result<AppPreferences, PlaybackError> {
        let op = "load_app_preferences";
        let conn = self.lock_conn(op)?;
        let value_opt: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![SETTING_APP_PREFERENCES_JSON],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some(raw) = value_opt else {
            return Ok(AppPreferences::default());
        };
        let Ok(dto) = serde_json::from_str::<AppPreferencesDto>(&raw) else {
            return Ok(AppPreferences::default());
        };
        Ok(AppPreferences {
            audio_quality_wifi: str_to_audio_quality(&dto.audio_quality_wifi),
            audio_quality_cellular: str_to_audio_quality(&dto.audio_quality_cellular),
            autoplay_enabled: dto.autoplay_enabled,
            lyrics_provider_order: dto.lyrics_provider_order,
            disabled_lyrics_providers: dto.disabled_lyrics_providers,
            prefer_word_by_word: dto.prefer_word_by_word,
            audio_cache_limit_mb: dto.audio_cache_limit_mb,
            offline_only_mode: dto.offline_only_mode,
            smart_download_enabled: dto.smart_download_enabled,
            smart_download_wifi_only: dto.smart_download_wifi_only,
            smart_download_limit_mb: dto.smart_download_limit_mb,
        }
        .sanitized())
    }

    fn save_app_preferences(
        &self,
        prefs: &AppPreferences,
    ) -> Result<AppPreferences, PlaybackError> {
        let op = "save_app_preferences";
        let clean = prefs.sanitized();
        let dto = AppPreferencesDto {
            audio_quality_wifi: audio_quality_to_str(clean.audio_quality_wifi).to_string(),
            audio_quality_cellular: audio_quality_to_str(clean.audio_quality_cellular).to_string(),
            autoplay_enabled: clean.autoplay_enabled,
            lyrics_provider_order: clean.lyrics_provider_order.clone(),
            disabled_lyrics_providers: clean.disabled_lyrics_providers.clone(),
            prefer_word_by_word: clean.prefer_word_by_word,
            audio_cache_limit_mb: clean.audio_cache_limit_mb,
            offline_only_mode: clean.offline_only_mode,
            smart_download_enabled: clean.smart_download_enabled,
            smart_download_wifi_only: clean.smart_download_wifi_only,
            smart_download_limit_mb: clean.smart_download_limit_mb,
        };
        let json = serde_json::to_string(&dto).map_err(|err| storage_error(op, err.to_string()))?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTING_APP_PREFERENCES_JSON, json],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(clean)
    }

    fn save_queue_snapshot(
        &self,
        queue: &AudioQueue,
        position_ms: u64,
        now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "save_queue_snapshot";
        let payload = QueuePayloadDto {
            items: queue.items.iter().map(TrackDto::from).collect(),
            repeat_mode: repeat_mode_to_str(queue.repeat_mode).to_string(),
            shuffle_enabled: queue.shuffle_enabled,
            shuffle_order: queue.shuffle_order.clone(),
        };
        let queue_json =
            serde_json::to_string(&payload).map_err(|err| storage_error(op, err.to_string()))?;
        let current_idx = queue
            .current_index
            .map(|idx| i64::try_from(idx).map_err(|e| storage_error(op, e.to_string())))
            .transpose()?;
        let pos_i64 = u64_to_i64(position_ms, op)?;
        let updated_i64 = u64_to_i64(now_epoch_ms, op)?;

        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO queue_state (singleton_id, queue_json, current_index, position_ms, updated_at_epoch_ms)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(singleton_id) DO UPDATE SET
                 queue_json = excluded.queue_json,
                 current_index = excluded.current_index,
                 position_ms = excluded.position_ms,
                 updated_at_epoch_ms = excluded.updated_at_epoch_ms",
            params![queue_json, current_idx, pos_i64, updated_i64],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn update_queue_position_ms(
        &self,
        position_ms: u64,
        now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "update_queue_position_ms";
        let pos_i64 = u64_to_i64(position_ms, op)?;
        let updated_i64 = u64_to_i64(now_epoch_ms, op)?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "UPDATE queue_state
             SET position_ms = ?1, updated_at_epoch_ms = ?2
             WHERE singleton_id = 1",
            params![pos_i64, updated_i64],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn load_queue_snapshot(&self) -> Result<Option<QueueSnapshot>, PlaybackError> {
        let op = "load_queue_snapshot";
        let conn = self.lock_conn(op)?;
        let row_opt: Option<(String, Option<i64>, i64, i64)> = conn
            .query_row(
                "SELECT queue_json, current_index, position_ms, updated_at_epoch_ms
                 FROM queue_state
                 WHERE singleton_id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some((queue_json, current_idx_opt, pos_i64, updated_i64)) = row_opt else {
            return Ok(None);
        };
        let payload: QueuePayloadDto =
            serde_json::from_str(&queue_json).map_err(|err| storage_error(op, err.to_string()))?;
        let mut items = Vec::with_capacity(payload.items.len());
        for dto in payload.items {
            items.push(dto.into_track(op)?);
        }
        let current_index = current_idx_opt
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&idx| idx < items.len());
        let repeat_mode = str_to_repeat_mode(&payload.repeat_mode);
        let shuffle_order = if payload.shuffle_order.len() == items.len() {
            payload.shuffle_order
        } else {
            Vec::new()
        };
        let shuffle_enabled = payload.shuffle_enabled && !shuffle_order.is_empty();
        let queue = AudioQueue {
            items,
            current_index,
            repeat_mode,
            shuffle_enabled,
            shuffle_order,
        };
        Ok(Some(QueueSnapshot {
            queue,
            position_ms: i64_to_u64(pos_i64, op)?,
            updated_at_epoch_ms: i64_to_u64(updated_i64, op)?,
        }))
    }

    fn get_storage_stats(&self) -> Result<StorageStats, PlaybackError> {
        let op = "get_storage_stats";
        let conn = self.lock_conn(op)?;
        let lyrics_v1: i64 = conn
            .query_row("SELECT COUNT(*) FROM lyrics_cache", [], |r| r.get(0))
            .map_err(|e| storage_error(op, e.to_string()))?;
        let lyrics_v2: i64 = conn
            .query_row("SELECT COUNT(*) FROM lyrics_cache_v2", [], |r| r.get(0))
            .map_err(|e| storage_error(op, e.to_string()))?;
        let artwork_entries: i64 = conn
            .query_row("SELECT COUNT(*) FROM artwork_cache", [], |r| r.get(0))
            .map_err(|e| storage_error(op, e.to_string()))?;
        let home_feed_entries: i64 = conn
            .query_row("SELECT COUNT(*) FROM home_feed_cache", [], |r| r.get(0))
            .map_err(|e| storage_error(op, e.to_string()))?;
        let (downloaded_tracks, downloads_bytes): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0)
                 FROM downloads
                 WHERE status = 'downloaded'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| storage_error(op, e.to_string()))?;

        let database_bytes = self
            .db_path
            .as_deref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map_or(0, |m| m.len());

        Ok(StorageStats {
            lyrics_entries: i64_to_u64(lyrics_v1.saturating_add(lyrics_v2), op)?,
            artwork_entries: i64_to_u64(artwork_entries, op)?,
            home_feed_entries: i64_to_u64(home_feed_entries, op)?,
            downloaded_tracks: i64_to_u64(downloaded_tracks, op)?,
            downloads_bytes: i64_to_u64(downloads_bytes, op)?,
            database_bytes,
        })
    }

    fn clear_cache(&self, scope: CacheClearScope) -> Result<u64, PlaybackError> {
        let op = "clear_cache";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;
        let mut deleted: usize = 0;

        match scope {
            CacheClearScope::All => {
                deleted += tx
                    .execute("DELETE FROM lyrics_cache", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
                deleted += tx
                    .execute("DELETE FROM lyrics_cache_v2", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
                deleted += tx
                    .execute("DELETE FROM artwork_cache", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
                deleted += tx
                    .execute("DELETE FROM home_feed_cache", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
            }
            CacheClearScope::Lyrics => {
                deleted += tx
                    .execute("DELETE FROM lyrics_cache", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
                deleted += tx
                    .execute("DELETE FROM lyrics_cache_v2", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
            }
            CacheClearScope::Artwork => {
                deleted += tx
                    .execute("DELETE FROM artwork_cache", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
            }
            CacheClearScope::HomeFeed => {
                deleted += tx
                    .execute("DELETE FROM home_feed_cache", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
            }
            CacheClearScope::StreamUrls => {}
            CacheClearScope::Downloads => {
                deleted += tx
                    .execute("DELETE FROM downloads", [])
                    .map_err(|e| storage_error(op, e.to_string()))?;
            }
        }

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        u64::try_from(deleted).map_err(|err| storage_error(op, err.to_string()))
    }

    fn upsert_download(&self, info: &DownloadedTrackInfo) -> Result<(), PlaybackError> {
        let op = "upsert_download";
        let size_i64 = u64_to_i64(info.size_bytes, op)?;
        let downloaded_i64 = u64_to_i64(info.downloaded_at_epoch_ms, op)?;
        let last_played_i64 = u64_to_i64(info.last_played_at_epoch_ms, op)?;
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;
        upsert_track(&tx, &info.track, op)?;
        tx.execute(
            "INSERT INTO downloads (
                 provider, external_id, status, progress_percent, file_path,
                 size_bytes, is_auto_download, downloaded_at_epoch_ms, last_played_at_epoch_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(provider, external_id) DO UPDATE SET
                 status = excluded.status,
                 progress_percent = excluded.progress_percent,
                 file_path = excluded.file_path,
                 size_bytes = excluded.size_bytes,
                 is_auto_download = excluded.is_auto_download,
                 downloaded_at_epoch_ms = excluded.downloaded_at_epoch_ms,
                 last_played_at_epoch_ms = excluded.last_played_at_epoch_ms",
            params![
                provider_to_str(&info.track.id.provider),
                info.track.id.external_id,
                download_status_to_str(info.status),
                i64::from(info.progress_percent.min(100)),
                info.file_path,
                size_i64,
                i64::from(info.is_auto_download),
                downloaded_i64,
                last_played_i64,
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn get_download(
        &self,
        track_id: &TrackId,
    ) -> Result<Option<DownloadedTrackInfo>, PlaybackError> {
        let op = "get_download";
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT t.provider, t.external_id, t.title, t.artist, t.album,
                        t.duration_ms, t.artwork_url, t.explicit,
                        d.status, d.progress_percent, d.file_path, d.size_bytes,
                        d.is_auto_download, d.downloaded_at_epoch_ms, d.last_played_at_epoch_ms
                 FROM downloads d
                 INNER JOIN tracks t
                    ON t.provider = d.provider AND t.external_id = d.external_id
                 WHERE d.provider = ?1 AND d.external_id = ?2",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        stmt.query_row(
            params![provider_to_str(&track_id.provider), track_id.external_id],
            read_download_row,
        )
        .optional()
        .map_err(|err| storage_error(op, err.to_string()))?
        .transpose()
    }

    fn list_downloads(&self) -> Result<Vec<DownloadedTrackInfo>, PlaybackError> {
        let op = "list_downloads";
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT t.provider, t.external_id, t.title, t.artist, t.album,
                        t.duration_ms, t.artwork_url, t.explicit,
                        d.status, d.progress_percent, d.file_path, d.size_bytes,
                        d.is_auto_download, d.downloaded_at_epoch_ms, d.last_played_at_epoch_ms
                 FROM downloads d
                 INNER JOIN tracks t
                    ON t.provider = d.provider AND t.external_id = d.external_id
                 ORDER BY d.downloaded_at_epoch_ms DESC",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        let rows = stmt
            .query_map([], read_download_row)
            .map_err(|err| storage_error(op, err.to_string()))?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(|err| storage_error(op, err.to_string()))??);
        }
        Ok(out)
    }

    fn delete_download(&self, track_id: &TrackId) -> Result<Option<String>, PlaybackError> {
        let op = "delete_download";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;
        let existing_path: Option<Option<String>> = tx
            .query_row(
                "SELECT file_path FROM downloads WHERE provider = ?1 AND external_id = ?2",
                params![provider_to_str(&track_id.provider), track_id.external_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;
        tx.execute(
            "DELETE FROM downloads WHERE provider = ?1 AND external_id = ?2",
            params![provider_to_str(&track_id.provider), track_id.external_id],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(existing_path.flatten())
    }

    fn touch_download_last_played(
        &self,
        track_id: &TrackId,
        now_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "touch_download_last_played";
        let now_i64 = u64_to_i64(now_epoch_ms, op)?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "UPDATE downloads
             SET last_played_at_epoch_ms = ?1
             WHERE provider = ?2 AND external_id = ?3",
            params![
                now_i64,
                provider_to_str(&track_id.provider),
                track_id.external_id
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn list_most_played_tracks(&self, limit: usize) -> Result<Vec<(Track, u64)>, PlaybackError> {
        let op = "list_most_played_tracks";
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit_i64 = i64::try_from(limit).map_err(|e| storage_error(op, e.to_string()))?;
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT t.provider, t.external_id, t.title, t.artist, t.album,
                        t.duration_ms, t.artwork_url, t.explicit,
                        COUNT(h.id) AS play_count
                 FROM playback_history h
                 INNER JOIN tracks t
                    ON t.provider = h.provider AND t.external_id = h.external_id
                 GROUP BY h.provider, h.external_id
                 ORDER BY play_count DESC, MAX(h.played_at_epoch_ms) DESC
                 LIMIT ?1",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        let rows = stmt
            .query_map(params![limit_i64], |row| {
                let track = row_to_track(row, op);
                let count: i64 = row.get(8)?;
                Ok((track, count))
            })
            .map_err(|err| storage_error(op, err.to_string()))?;
        let mut out = Vec::new();
        for item in rows {
            let (track_res, count_i64) = item.map_err(|err| storage_error(op, err.to_string()))?;
            out.push((track_res?, i64_to_u64(count_i64, op)?));
        }
        Ok(out)
    }

    fn list_auto_downloads_lru(&self) -> Result<Vec<DownloadedTrackInfo>, PlaybackError> {
        let op = "list_auto_downloads_lru";
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT t.provider, t.external_id, t.title, t.artist, t.album,
                        t.duration_ms, t.artwork_url, t.explicit,
                        d.status, d.progress_percent, d.file_path, d.size_bytes,
                        d.is_auto_download, d.downloaded_at_epoch_ms, d.last_played_at_epoch_ms
                 FROM downloads d
                 INNER JOIN tracks t
                    ON t.provider = d.provider AND t.external_id = d.external_id
                 WHERE d.is_auto_download = 1 AND d.status = 'downloaded'
                 ORDER BY d.last_played_at_epoch_ms ASC, d.downloaded_at_epoch_ms ASC",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        let rows = stmt
            .query_map([], read_download_row)
            .map_err(|err| storage_error(op, err.to_string()))?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(|err| storage_error(op, err.to_string()))??);
        }
        Ok(out)
    }

    fn save_lyrics_translation_cache(
        &self,
        canonical_key: &str,
        mode: &str,
        target_lang: &str,
        lines_hash: &str,
        lines_json: &str,
        detected_lang: Option<&str>,
        cached_at_epoch_ms: u64,
    ) -> Result<(), PlaybackError> {
        let op = "save_lyrics_translation_cache";
        let expires_at_epoch_ms =
            cached_at_epoch_ms.saturating_add(LYRICS_TRANSLATION_CACHE_TTL_MS);
        let cached_at = u64_to_i64(cached_at_epoch_ms, op)?;
        let expires_at = u64_to_i64(expires_at_epoch_ms, op)?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO lyrics_translation_cache (
                 canonical_key, mode, target_lang, lines_hash, lines_json,
                 detected_lang, cached_at_epoch_ms, expires_at_epoch_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(canonical_key, mode, target_lang, lines_hash) DO UPDATE SET
                 lines_json = excluded.lines_json,
                 detected_lang = excluded.detected_lang,
                 cached_at_epoch_ms = excluded.cached_at_epoch_ms,
                 expires_at_epoch_ms = excluded.expires_at_epoch_ms",
            params![
                canonical_key,
                mode,
                target_lang,
                lines_hash,
                lines_json,
                detected_lang,
                cached_at,
                expires_at,
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(())
    }

    fn load_lyrics_translation_cache(
        &self,
        canonical_key: &str,
        mode: &str,
        target_lang: &str,
        lines_hash: &str,
        now_epoch_ms: u64,
    ) -> Result<Option<(String, Option<String>)>, PlaybackError> {
        let op = "load_lyrics_translation_cache";
        let mut conn = self.lock_conn(op)?;
        let tx = conn
            .transaction()
            .map_err(|err| storage_error(op, err.to_string()))?;
        let row_opt: Option<(String, Option<String>, i64)> = tx
            .query_row(
                "SELECT lines_json, detected_lang, expires_at_epoch_ms
                 FROM lyrics_translation_cache
                 WHERE canonical_key = ?1
                   AND mode = ?2
                   AND target_lang = ?3
                   AND lines_hash = ?4",
                params![canonical_key, mode, target_lang, lines_hash],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some((lines_json, detected_lang, expires_at_i64)) = row_opt else {
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        };

        let expires_at = i64_to_u64(expires_at_i64, op)?;
        if now_epoch_ms >= expires_at {
            tx.execute(
                "DELETE FROM lyrics_translation_cache
                 WHERE canonical_key = ?1
                   AND mode = ?2
                   AND target_lang = ?3
                   AND lines_hash = ?4",
                params![canonical_key, mode, target_lang, lines_hash],
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
            tx.commit()
                .map_err(|err| storage_error(op, err.to_string()))?;
            return Ok(None);
        }

        tx.commit()
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(Some((lines_json, detected_lang)))
    }

    fn load_active_eq_profile(&self) -> Result<Option<EqProfile>, PlaybackError> {
        let op = "load_active_eq_profile";
        let conn = self.lock_conn(op)?;
        let json_opt: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![SETTING_ACTIVE_EQ_PROFILE_JSON],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(op, err.to_string()))?;

        let Some(json) = json_opt else {
            return Ok(None);
        };
        let profile: EqProfile = serde_json::from_str(&json)
            .map_err(|err| storage_error(op, format!("invalid eq profile json: {err}")))?;
        Ok(Some(profile.sanitized()))
    }

    fn save_active_eq_profile(&self, profile: &EqProfile) -> Result<EqProfile, PlaybackError> {
        let op = "save_active_eq_profile";
        let sanitized = profile.sanitized();
        let json =
            serde_json::to_string(&sanitized).map_err(|err| storage_error(op, err.to_string()))?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTING_ACTIVE_EQ_PROFILE_JSON, json],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(sanitized)
    }

    fn list_eq_profiles(&self) -> Result<Vec<EqProfile>, PlaybackError> {
        let op = "list_eq_profiles";
        let conn = self.lock_conn(op)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, enabled, preamp_db, limiter_enabled, bands_json
                 FROM eq_profiles
                 ORDER BY updated_at_epoch_ms DESC, name ASC",
            )
            .map_err(|err| storage_error(op, err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let enabled: i64 = row.get(2)?;
                let preamp_db: f64 = row.get(3)?;
                let limiter_enabled: i64 = row.get(4)?;
                let bands_json: String = row.get(5)?;
                Ok((id, name, enabled, preamp_db, limiter_enabled, bands_json))
            })
            .map_err(|err| storage_error(op, err.to_string()))?;

        let mut profiles = Vec::new();
        for row in rows {
            let (id, name, enabled, preamp_db, limiter_enabled, bands_json) =
                row.map_err(|err| storage_error(op, err.to_string()))?;
            let bands: Vec<EqBand> = serde_json::from_str(&bands_json).unwrap_or_default();
            profiles.push(
                EqProfile {
                    id,
                    name,
                    enabled: enabled != 0,
                    preamp_db: preamp_db as f32,
                    bands,
                    limiter_enabled: limiter_enabled != 0,
                }
                .sanitized(),
            );
        }
        Ok(profiles)
    }

    fn upsert_eq_profile(
        &self,
        profile: &EqProfile,
        updated_at_epoch_ms: u64,
    ) -> Result<EqProfile, PlaybackError> {
        let op = "upsert_eq_profile";
        let sanitized = profile.sanitized();
        let bands_json = serde_json::to_string(&sanitized.bands)
            .map_err(|err| storage_error(op, err.to_string()))?;
        let updated_at = u64_to_i64(updated_at_epoch_ms, op)?;
        let conn = self.lock_conn(op)?;
        conn.execute(
            "INSERT INTO eq_profiles (
                 id, name, enabled, preamp_db, limiter_enabled, bands_json, updated_at_epoch_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 enabled = excluded.enabled,
                 preamp_db = excluded.preamp_db,
                 limiter_enabled = excluded.limiter_enabled,
                 bands_json = excluded.bands_json,
                 updated_at_epoch_ms = excluded.updated_at_epoch_ms",
            params![
                sanitized.id,
                sanitized.name,
                i64::from(sanitized.enabled),
                f64::from(sanitized.preamp_db),
                i64::from(sanitized.limiter_enabled),
                bands_json,
                updated_at,
            ],
        )
        .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(sanitized)
    }

    fn delete_eq_profile(&self, profile_id: &str) -> Result<bool, PlaybackError> {
        let op = "delete_eq_profile";
        let conn = self.lock_conn(op)?;
        let deleted = conn
            .execute("DELETE FROM eq_profiles WHERE id = ?1", params![profile_id])
            .map_err(|err| storage_error(op, err.to_string()))?;
        Ok(deleted > 0)
    }
}

fn read_download_row(
    row: &Row<'_>,
) -> rusqlite::Result<Result<DownloadedTrackInfo, PlaybackError>> {
    let op = "read_download_row";
    let track_res = row_to_track(row, op);
    let status_str: String = row.get(8)?;
    let progress_i64: i64 = row.get(9)?;
    let file_path: Option<String> = row.get(10)?;
    let size_i64: i64 = row.get(11)?;
    let is_auto_i64: i64 = row.get(12)?;
    let downloaded_i64: i64 = row.get(13)?;
    let last_played_i64: i64 = row.get(14)?;

    Ok((|| {
        Ok(DownloadedTrackInfo {
            track: track_res?,
            status: str_to_download_status(&status_str),
            progress_percent: u8::try_from(progress_i64.clamp(0, 100)).unwrap_or(0),
            file_path,
            size_bytes: i64_to_u64(size_i64, op)?,
            is_auto_download: is_auto_i64 != 0,
            downloaded_at_epoch_ms: i64_to_u64(downloaded_i64, op)?,
            last_played_at_epoch_ms: i64_to_u64(last_played_i64, op)?,
        })
    })())
}

impl From<&Track> for TrackDto {
    fn from(track: &Track) -> Self {
        Self {
            provider: provider_to_str(&track.id.provider).to_string(),
            external_id: track.id.external_id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            duration_ms: track.duration_ms,
            artwork_url: track.artwork_url.clone(),
            explicit: track.explicit,
        }
    }
}

impl TrackDto {
    fn into_track(self, op: &str) -> Result<Track, PlaybackError> {
        Ok(Track {
            id: TrackId {
                provider: str_to_provider(&self.provider, op)?,
                external_id: self.external_id,
            },
            title: self.title,
            artist: self.artist,
            album: self.album,
            duration_ms: self.duration_ms,
            artwork_url: self.artwork_url,
            explicit: self.explicit,
        })
    }
}

fn audio_quality_to_str(q: AudioQuality) -> &'static str {
    match q {
        AudioQuality::Standard => "standard",
        AudioQuality::High => "high",
        AudioQuality::Lossless => "lossless",
    }
}

fn str_to_audio_quality(s: &str) -> AudioQuality {
    match s.trim().to_ascii_lowercase().as_str() {
        "standard" => AudioQuality::Standard,
        "lossless" => AudioQuality::Lossless,
        _ => AudioQuality::High,
    }
}

fn repeat_mode_to_str(r: RepeatMode) -> &'static str {
    match r {
        RepeatMode::Off => "off",
        RepeatMode::One => "one",
        RepeatMode::All => "all",
    }
}

fn str_to_repeat_mode(s: &str) -> RepeatMode {
    match s.trim().to_ascii_lowercase().as_str() {
        "one" => RepeatMode::One,
        "all" => RepeatMode::All,
        _ => RepeatMode::Off,
    }
}

fn download_status_to_str(s: DownloadStatus) -> &'static str {
    match s {
        DownloadStatus::Available => "available",
        DownloadStatus::Downloading => "downloading",
        DownloadStatus::Downloaded => "downloaded",
        DownloadStatus::Failed => "failed",
    }
}

fn str_to_download_status(s: &str) -> DownloadStatus {
    match s.trim().to_ascii_lowercase().as_str() {
        "downloading" => DownloadStatus::Downloading,
        "downloaded" => DownloadStatus::Downloaded,
        "failed" => DownloadStatus::Failed,
        _ => DownloadStatus::Available,
    }
}

impl From<&LyricsWord> for LyricsWordDto {
    fn from(word: &LyricsWord) -> Self {
        Self {
            start_ms: word.start_ms,
            end_ms: word.end_ms,
            text: word.text.clone(),
        }
    }
}

impl From<LyricsWordDto> for LyricsWord {
    fn from(dto: LyricsWordDto) -> Self {
        Self {
            start_ms: dto.start_ms,
            end_ms: dto.end_ms,
            text: dto.text,
        }
    }
}

impl From<&LyricsLine> for LyricsLineDto {
    fn from(line: &LyricsLine) -> Self {
        Self {
            start_ms: line.start_ms,
            end_ms: line.end_ms,
            text: line.text.clone(),
            words: line
                .words
                .as_ref()
                .map(|words| words.iter().map(LyricsWordDto::from).collect()),
        }
    }
}

impl From<LyricsLineDto> for LyricsLine {
    fn from(dto: LyricsLineDto) -> Self {
        Self {
            start_ms: dto.start_ms,
            end_ms: dto.end_ms,
            text: dto.text,
            words: dto
                .words
                .map(|words| words.into_iter().map(LyricsWord::from).collect()),
        }
    }
}

fn configure_and_migrate(conn: &mut Connection, operation: &str) -> Result<(), PlaybackError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )
    .map_err(|err| storage_error(operation, err.to_string()))?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version INTEGER PRIMARY KEY,
             applied_at INTEGER NOT NULL
         );",
    )
    .map_err(|err| storage_error(operation, err.to_string()))?;

    for &(version, sql) in MIGRATIONS {
        let already_applied: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM schema_migrations WHERE version = ?1",
                params![version],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| storage_error(operation, err.to_string()))?;

        if already_applied.is_none() {
            let tx = conn
                .transaction()
                .map_err(|err| storage_error(operation, err.to_string()))?;
            tx.execute_batch(sql)
                .map_err(|err| storage_error(operation, err.to_string()))?;
            let applied_at = current_epoch_ms_i64(operation)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![version, applied_at],
            )
            .map_err(|err| storage_error(operation, err.to_string()))?;
            tx.commit()
                .map_err(|err| storage_error(operation, err.to_string()))?;
        }
    }

    Ok(())
}

fn current_epoch_ms_i64(operation: &str) -> Result<i64, PlaybackError> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    i64::try_from(duration.as_millis()).map_err(|err| storage_error(operation, err.to_string()))
}

fn storage_error(operation: &str, detail: impl Into<String>) -> PlaybackError {
    PlaybackError::StorageFailure {
        operation: operation.to_string(),
        detail: detail.into(),
        recoverable: true,
    }
}

fn u64_to_i64(value: u64, operation: &str) -> Result<i64, PlaybackError> {
    i64::try_from(value).map_err(|err| storage_error(operation, err.to_string()))
}

fn i64_to_u64(value: i64, operation: &str) -> Result<u64, PlaybackError> {
    u64::try_from(value).map_err(|err| storage_error(operation, err.to_string()))
}

fn provider_to_str(provider: &ProviderId) -> &'static str {
    match provider {
        ProviderId::YouTube => "youtube",
        ProviderId::Qobuz => "qobuz",
        ProviderId::Tidal => "tidal",
        ProviderId::LocalFile => "local_file",
    }
}

fn str_to_provider(value: &str, operation: &str) -> Result<ProviderId, PlaybackError> {
    match value {
        "youtube" => Ok(ProviderId::YouTube),
        "qobuz" => Ok(ProviderId::Qobuz),
        "tidal" => Ok(ProviderId::Tidal),
        "local_file" => Ok(ProviderId::LocalFile),
        other => Err(storage_error(
            operation,
            format!("unknown provider '{other}'"),
        )),
    }
}

fn lyrics_source_to_str(source: LyricsSource) -> &'static str {
    match source {
        LyricsSource::Lrclib => "lrclib",
        LyricsSource::Embedded => "embedded",
        LyricsSource::None => "none",
    }
}

fn str_to_lyrics_source(value: &str, operation: &str) -> Result<LyricsSource, PlaybackError> {
    match value {
        "lrclib" => Ok(LyricsSource::Lrclib),
        "embedded" => Ok(LyricsSource::Embedded),
        "none" => Ok(LyricsSource::None),
        other => Err(storage_error(
            operation,
            format!("unknown lyrics source '{other}'"),
        )),
    }
}

fn lyrics_kind_to_str(kind: LyricsKind) -> &'static str {
    match kind {
        LyricsKind::Enhanced => "enhanced",
        LyricsKind::Synced => "synced",
        LyricsKind::Plain => "plain",
        LyricsKind::None => "none",
    }
}

fn str_to_lyrics_kind(value: &str, operation: &str) -> Result<LyricsKind, PlaybackError> {
    match value {
        "enhanced" => Ok(LyricsKind::Enhanced),
        "synced" => Ok(LyricsKind::Synced),
        "plain" => Ok(LyricsKind::Plain),
        "none" => Ok(LyricsKind::None),
        other => Err(storage_error(
            operation,
            format!("unknown lyrics kind '{other}'"),
        )),
    }
}

fn upsert_track(tx: &Transaction<'_>, track: &Track, operation: &str) -> Result<(), PlaybackError> {
    let duration_ms = u64_to_i64(track.duration_ms, operation)?;
    let explicit: i64 = if track.explicit { 1 } else { 0 };
    tx.execute(
        "INSERT INTO tracks (
             provider, external_id, title, artist, album, duration_ms, artwork_url, explicit
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(provider, external_id) DO UPDATE SET
             title = excluded.title,
             artist = excluded.artist,
             album = excluded.album,
             duration_ms = excluded.duration_ms,
             artwork_url = excluded.artwork_url,
             explicit = excluded.explicit",
        params![
            provider_to_str(&track.id.provider),
            track.id.external_id,
            track.title,
            track.artist,
            track.album,
            duration_ms,
            track.artwork_url,
            explicit,
        ],
    )
    .map_err(|err| storage_error(operation, err.to_string()))?;
    Ok(())
}

fn row_to_track(row: &Row<'_>, operation: &str) -> Result<Track, PlaybackError> {
    let provider_str: String = row
        .get(0)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let external_id: String = row
        .get(1)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let title: String = row
        .get(2)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let artist: String = row
        .get(3)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let album: Option<String> = row
        .get(4)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let duration_i64: i64 = row
        .get(5)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let artwork_url: Option<String> = row
        .get(6)
        .map_err(|err| storage_error(operation, err.to_string()))?;
    let explicit_i64: i64 = row
        .get(7)
        .map_err(|err| storage_error(operation, err.to_string()))?;

    let explicit = match explicit_i64 {
        0 => false,
        1 => true,
        other => {
            return Err(storage_error(
                operation,
                format!("invalid explicit flag '{other}'"),
            ));
        }
    };

    Ok(Track {
        id: TrackId {
            provider: str_to_provider(&provider_str, operation)?,
            external_id,
        },
        title,
        artist,
        album,
        duration_ms: i64_to_u64(duration_i64, operation)?,
        artwork_url,
        explicit,
    })
}

fn ensure_playlist_exists(
    conn: &Connection,
    playlist_id: &str,
    operation: &str,
) -> Result<(), PlaybackError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM playlists WHERE id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| storage_error(operation, err.to_string()))?;

    if exists.is_none() {
        return Err(storage_error(
            operation,
            format!("playlist '{playlist_id}' not found"),
        ));
    }
    Ok(())
}

fn load_playlist_track_ids(
    conn: &Connection,
    playlist_id: &str,
    operation: &str,
) -> Result<Vec<TrackId>, PlaybackError> {
    let mut stmt = conn
        .prepare(
            "SELECT provider, external_id
             FROM playlist_tracks
             WHERE playlist_id = ?1
             ORDER BY position ASC",
        )
        .map_err(|err| storage_error(operation, err.to_string()))?;

    let rows = stmt
        .query_map(params![playlist_id], |row| {
            let provider: String = row.get(0)?;
            let external_id: String = row.get(1)?;
            Ok((provider, external_id))
        })
        .map_err(|err| storage_error(operation, err.to_string()))?;

    let mut track_ids = Vec::new();
    for row_res in rows {
        let (provider_str, external_id) =
            row_res.map_err(|err| storage_error(operation, err.to_string()))?;
        track_ids.push(TrackId {
            provider: str_to_provider(&provider_str, operation)?,
            external_id,
        });
    }
    Ok(track_ids)
}

fn load_playlist_tx(
    tx: &Transaction<'_>,
    playlist_id: &str,
    operation: &str,
) -> Result<Playlist, PlaybackError> {
    let (id, name, created_i64, updated_i64): (String, String, i64, i64) = tx
        .query_row(
            "SELECT id, name, created_at_epoch_ms, updated_at_epoch_ms
             FROM playlists
             WHERE id = ?1",
            params![playlist_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|err| storage_error(operation, err.to_string()))?;

    let track_ids = load_playlist_track_ids(tx, playlist_id, operation)?;
    Ok(Playlist {
        id,
        name,
        track_ids,
        created_at_epoch_ms: i64_to_u64(created_i64, operation)?,
        updated_at_epoch_ms: i64_to_u64(updated_i64, operation)?,
    })
}

fn rewrite_playlist_positions(
    tx: &Transaction<'_>,
    playlist_id: &str,
    track_ids: &[TrackId],
    operation: &str,
) -> Result<(), PlaybackError> {
    tx.execute(
        "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
        params![playlist_id],
    )
    .map_err(|err| storage_error(operation, err.to_string()))?;

    for (pos, track_id) in track_ids.iter().enumerate() {
        let pos_i64 =
            i64::try_from(pos).map_err(|err| storage_error(operation, err.to_string()))?;
        tx.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, provider, external_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                playlist_id,
                pos_i64,
                provider_to_str(&track_id.provider),
                track_id.external_id
            ],
        )
        .map_err(|err| storage_error(operation, err.to_string()))?;
    }

    Ok(())
}

fn is_exact_permutation(current: &[TrackId], candidate: &[TrackId]) -> bool {
    if current.len() != candidate.len() {
        return false;
    }

    let mut counts: HashMap<&TrackId, usize> = HashMap::with_capacity(current.len());
    for track_id in current {
        *counts.entry(track_id).or_insert(0) += 1;
    }

    for track_id in candidate {
        let Some(count) = counts.get_mut(track_id) else {
            return false;
        };
        if *count == 0 {
            return false;
        }
        *count -= 1;
    }

    true
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDbFile {
        path: PathBuf,
    }

    impl TempDbFile {
        fn new(label: &str) -> Self {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let path = std::env::temp_dir().join(format!("flumusic_test_{label}_{pid}_{seq}.db"));
            Self { path }
        }
    }

    impl Drop for TempDbFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let wal = PathBuf::from(format!("{}-wal", self.path.display()));
            let shm = PathBuf::from(format!("{}-shm", self.path.display()));
            let _ = std::fs::remove_file(wal);
            let _ = std::fs::remove_file(shm);
        }
    }

    fn make_track(provider: ProviderId, external_id: &str, title: &str) -> Track {
        Track {
            id: TrackId {
                provider,
                external_id: external_id.to_string(),
            },
            title: title.to_string(),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            duration_ms: 210_000,
            artwork_url: Some("https://example.com/cover.jpg".to_string()),
            explicit: false,
        }
    }

    #[test]
    fn file_store_uses_wal_and_migrations_are_idempotent() {
        let temp = TempDbFile::new("wal_idempotent");
        let track = make_track(ProviderId::Qobuz, "q-1", "Track One");

        {
            let store = SqliteMetadataStore::open_file(&temp.path).expect("open file store");
            let conn = store.lock_conn("test_pragma").expect("lock conn");
            let mode: String = conn
                .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
                .expect("query journal_mode");
            assert_eq!(mode.to_lowercase(), "wal");

            let fk: i64 = conn
                .query_row("PRAGMA foreign_keys;", [], |row| row.get(0))
                .expect("query foreign_keys");
            assert_eq!(fk, 1);

            let migration_count: i64 = conn
                .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                    row.get(0)
                })
                .expect("count migrations");
            assert_eq!(migration_count, 7);
            drop(conn);

            store.add_favorite(&track, 1000).expect("add favorite");
            store
                .save_youtube_auth_cookies("SAPISID=test_sap; SID=test_sid")
                .expect("save cookies");
            store
                .save_home_feed_cache("home:v1:PE:false:", "{\"ok\":true}", 1_000, 60_000)
                .expect("save home cache");
        }

        // Re-open the same file to verify idempotent migrations & data persistence
        let reopened = SqliteMetadataStore::open_file(&temp.path).expect("reopen file store");
        assert!(reopened.is_favorite(&track.id).expect("is_favorite"));
        assert_eq!(
            reopened.list_favorites().expect("list_favorites"),
            vec![track]
        );
        assert_eq!(
            reopened
                .load_youtube_auth_cookies()
                .expect("load cookies")
                .as_deref(),
            Some("SAPISID=test_sap; SID=test_sid")
        );
        reopened
            .clear_youtube_auth_cookies()
            .expect("clear cookies");
        assert_eq!(
            reopened.load_youtube_auth_cookies().expect("load cleared"),
            None
        );
        assert_eq!(
            reopened
                .load_home_feed_cache("home:v1:PE:false:", 5_000)
                .expect("load fresh home cache")
                .as_deref(),
            Some("{\"ok\":true}")
        );
        assert_eq!(
            reopened
                .load_home_feed_cache("home:v1:PE:false:", 70_000)
                .expect("load expired home cache"),
            None
        );
    }

    #[test]
    fn open_file_error_maps_to_storage_failure() {
        let bad_path = std::env::temp_dir()
            .join("flumusic_nonexistent_dir_xyz_999999")
            .join("db.sqlite");
        let err = SqliteMetadataStore::open_file(bad_path)
            .err()
            .expect("should fail for nonexistent parent dir");
        assert!(matches!(
            err,
            PlaybackError::StorageFailure {
                recoverable: true,
                ..
            }
        ));
    }

    #[test]
    fn favorites_crud_ordering_and_upsert() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let mut t1 = make_track(ProviderId::YouTube, "yt-1", "First");
        let t2 = make_track(ProviderId::Tidal, "td-2", "Second");
        let t3 = make_track(ProviderId::LocalFile, "lf-3", "Third");

        assert!(!store.is_favorite(&t1.id).expect("not favorite yet"));
        assert!(!store
            .remove_favorite(&t1.id)
            .expect("remove missing favorite returns false"));

        store.add_favorite(&t1, 100).expect("add t1");
        store.add_favorite(&t2, 300).expect("add t2");
        store.add_favorite(&t3, 200).expect("add t3");

        assert!(store.is_favorite(&t1.id).expect("t1 is favorite"));
        let list = store.list_favorites().expect("list favorites");
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, t2.id);
        assert_eq!(list[1].id, t3.id);
        assert_eq!(list[2].id, t1.id);

        // Duplicate add updates timestamp and metadata
        t1.title = "First Updated".to_string();
        t1.explicit = true;
        store.add_favorite(&t1, 500).expect("upsert t1");

        let list_after = store.list_favorites().expect("list after upsert");
        assert_eq!(list_after.len(), 3);
        assert_eq!(list_after[0].id, t1.id);
        assert_eq!(list_after[0].title, "First Updated");
        assert!(list_after[0].explicit);

        assert!(store.remove_favorite(&t2.id).expect("remove t2"));
        assert!(!store.is_favorite(&t2.id).expect("t2 no longer favorite"));
        assert_eq!(store.list_favorites().expect("list remaining").len(), 2);
    }

    #[test]
    fn playlists_lifecycle_and_error_cases() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");

        // Reject empty id or name
        assert!(matches!(
            store.create_playlist("  ", "Valid", 10),
            Err(PlaybackError::StorageFailure { .. })
        ));
        assert!(matches!(
            store.create_playlist("pl-1", "", 10),
            Err(PlaybackError::StorageFailure { .. })
        ));

        let created = store
            .create_playlist("pl-1", "Road Trip", 100)
            .expect("create playlist");
        assert_eq!(created.id, "pl-1");
        assert_eq!(created.name, "Road Trip");
        assert!(created.track_ids.is_empty());
        assert_eq!(created.created_at_epoch_ms, 100);
        assert_eq!(created.updated_at_epoch_ms, 100);

        // Duplicate playlist id fails
        assert!(matches!(
            store.create_playlist("pl-1", "Another", 110),
            Err(PlaybackError::StorageFailure { .. })
        ));

        // Rename missing or empty name fails
        assert!(matches!(
            store.rename_playlist("missing", "Name", 120),
            Err(PlaybackError::StorageFailure { .. })
        ));
        assert!(matches!(
            store.rename_playlist("pl-1", "   ", 120),
            Err(PlaybackError::StorageFailure { .. })
        ));

        let renamed = store
            .rename_playlist("pl-1", "Chill Vibes", 150)
            .expect("rename playlist");
        assert_eq!(renamed.name, "Chill Vibes");
        assert_eq!(renamed.updated_at_epoch_ms, 150);

        let t1 = make_track(ProviderId::YouTube, "1", "One");
        let t2 = make_track(ProviderId::Qobuz, "2", "Two");
        let t3 = make_track(ProviderId::Tidal, "3", "Three");

        // Add to missing playlist fails
        assert!(matches!(
            store.add_track_to_playlist("missing", &t1, 200),
            Err(PlaybackError::StorageFailure { .. })
        ));

        store
            .add_track_to_playlist("pl-1", &t1, 200)
            .expect("add t1");
        store
            .add_track_to_playlist("pl-1", &t2, 210)
            .expect("add t2");
        let with_three = store
            .add_track_to_playlist("pl-1", &t3, 220)
            .expect("add t3");
        assert_eq!(
            with_three.track_ids,
            vec![t1.id.clone(), t2.id.clone(), t3.id.clone()]
        );

        // Idempotent duplicate add
        let dup_add = store
            .add_track_to_playlist("pl-1", &t2, 230)
            .expect("duplicate add is idempotent");
        assert_eq!(
            dup_add.track_ids,
            vec![t1.id.clone(), t2.id.clone(), t3.id.clone()]
        );
        assert_eq!(dup_add.updated_at_epoch_ms, 230);

        // Remove middle track compacts positions
        let after_remove = store
            .remove_track_from_playlist("pl-1", &t2.id, 240)
            .expect("remove t2");
        assert_eq!(after_remove.track_ids, vec![t1.id.clone(), t3.id.clone()]);

        // Remove missing track from existing playlist is safe
        let remove_absent = store
            .remove_track_from_playlist("pl-1", &t2.id, 245)
            .expect("remove absent track");
        assert_eq!(remove_absent.track_ids, vec![t1.id.clone(), t3.id.clone()]);

        // Remove from missing playlist fails
        assert!(matches!(
            store.remove_track_from_playlist("missing", &t1.id, 250),
            Err(PlaybackError::StorageFailure { .. })
        ));

        // Reorder missing playlist fails
        assert!(matches!(
            store.reorder_playlist_tracks("missing", &[], 255),
            Err(PlaybackError::StorageFailure { .. })
        ));

        // Reorder invalid length / mismatch / duplicate fails
        assert!(matches!(
            store.reorder_playlist_tracks("pl-1", std::slice::from_ref(&t1.id), 260),
            Err(PlaybackError::StorageFailure { .. })
        ));
        assert!(matches!(
            store.reorder_playlist_tracks("pl-1", &[t1.id.clone(), t2.id.clone()], 260),
            Err(PlaybackError::StorageFailure { .. })
        ));
        assert!(matches!(
            store.reorder_playlist_tracks("pl-1", &[t1.id.clone(), t1.id.clone()], 260),
            Err(PlaybackError::StorageFailure { .. })
        ));

        // Valid reorder
        let reordered = store
            .reorder_playlist_tracks("pl-1", &[t3.id.clone(), t1.id.clone()], 270)
            .expect("valid reorder");
        assert_eq!(reordered.track_ids, vec![t3.id.clone(), t1.id.clone()]);
        assert_eq!(reordered.updated_at_epoch_ms, 270);

        // List playlists
        store
            .create_playlist("pl-2", "Second", 300)
            .expect("create pl-2");
        let all = store.list_playlists().expect("list playlists");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, "pl-1");
        assert_eq!(all[0].track_ids, vec![t3.id.clone(), t1.id.clone()]);
        assert_eq!(all[1].id, "pl-2");

        // Delete playlist
        assert!(store.delete_playlist("pl-1").expect("delete pl-1"));
        assert!(!store
            .delete_playlist("pl-1")
            .expect("delete missing returns false"));
        assert_eq!(store.list_playlists().expect("list after delete").len(), 1);
    }

    #[test]
    fn playback_history_ordering_and_limit() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let t1 = make_track(ProviderId::LocalFile, "lf-1", "Local One");
        let t2 = make_track(ProviderId::YouTube, "yt-2", "YT Two");

        assert!(store
            .list_recent_history(0)
            .expect("limit 0 returns empty")
            .is_empty());

        store.record_playback(&t1, 1000).expect("play t1 at 1000");
        store.record_playback(&t2, 2000).expect("play t2 at 2000");
        store.record_playback(&t1, 3000).expect("play t1 at 3000");

        let top_two = store.list_recent_history(2).expect("list top 2");
        assert_eq!(top_two.len(), 2);
        assert_eq!(top_two[0], (t1.clone(), 3000));
        assert_eq!(top_two[1], (t2.clone(), 2000));

        let all = store.list_recent_history(10).expect("list all history");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], (t1, 3000));
        assert_eq!(all[1], (t2, 2000));
    }

    #[test]
    fn playback_history_deduplicates_preserving_latest_play_order_and_raw_rows() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let a = make_track(ProviderId::YouTube, "a", "Track A");
        let b = make_track(ProviderId::Qobuz, "b", "Track B");
        let c = make_track(ProviderId::Tidal, "c", "Track C");

        // Play A, B, A, C, A -> deduplicated order must be [A (latest), C, B].
        store.record_playback(&a, 100).expect("play A1");
        store.record_playback(&b, 200).expect("play B1");
        store.record_playback(&a, 300).expect("play A2");
        store.record_playback(&c, 400).expect("play C1");
        store.record_playback(&a, 500).expect("play A3");

        let deduped = store.list_recent_history(10).expect("list deduped");
        assert_eq!(
            deduped,
            vec![(a.clone(), 500), (c.clone(), 400), (b.clone(), 200)]
        );

        // Full history rows in SQLite remain untouched.
        {
            let conn = store.lock_conn("verify_history_count").expect("lock");
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM playback_history", [], |row| {
                    row.get(0)
                })
                .expect("count playback_history");
            assert_eq!(count, 5);
        }

        // Limit is applied AFTER deduplication: 5 plays of A + 1 of B with limit=2 returns [B, A].
        let store2 = SqliteMetadataStore::open_in_memory().expect("in-memory store 2");
        for i in 1..=5 {
            store2.record_playback(&a, i * 100).expect("play A");
        }
        store2.record_playback(&b, 600).expect("play B");

        let limited = store2.list_recent_history(2).expect("list limit 2");
        assert_eq!(limited, vec![(b, 600), (a, 500)]);

        let conn2 = store2.lock_conn("verify_history_count_2").expect("lock");
        let count2: i64 = conn2
            .query_row("SELECT COUNT(*) FROM playback_history", [], |row| {
                row.get(0)
            })
            .expect("count playback_history");
        assert_eq!(count2, 6);
    }

    #[test]
    fn lyrics_cache_round_trip_overwrite_and_ttl_eviction() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let track_id = TrackId {
            provider: ProviderId::Tidal,
            external_id: "tidal-99".to_string(),
        };

        // Cache miss
        assert!(store
            .load_lyrics_cache(&track_id, 5000)
            .expect("miss")
            .is_none());

        let lines_with_words = vec![
            LyricsLine {
                start_ms: 1000,
                end_ms: Some(2500),
                text: "Hello world".to_string(),
                words: Some(vec![
                    LyricsWord {
                        start_ms: 1000,
                        end_ms: 1500,
                        text: "Hello".to_string(),
                    },
                    LyricsWord {
                        start_ms: 1600,
                        end_ms: 2500,
                        text: "world".to_string(),
                    },
                ]),
            },
            LyricsLine {
                start_ms: 3000,
                end_ms: None,
                text: "Instrumental".to_string(),
                words: None,
            },
        ];

        store
            .save_lyrics_cache(&track_id, LyricsSource::Lrclib, &lines_with_words, 1_000)
            .expect("save lrclib");

        // Hit just before TTL expires
        let loaded = store
            .load_lyrics_cache(&track_id, 1_000 + LYRICS_CACHE_TTL_MS - 1)
            .expect("load valid")
            .expect("cache hit");
        assert_eq!(loaded.0, lines_with_words);
        assert_eq!(loaded.1, LyricsSource::Lrclib);

        // Overwrite with Embedded & test None source too
        store
            .save_lyrics_cache(&track_id, LyricsSource::Embedded, &lines_with_words, 2_000)
            .expect("overwrite embedded");
        let loaded_embedded = store
            .load_lyrics_cache(&track_id, 2_500)
            .expect("load embedded")
            .expect("hit embedded");
        assert_eq!(loaded_embedded.1, LyricsSource::Embedded);

        // Exact TTL boundary expires and evicts stale row
        let expired = store
            .load_lyrics_cache(&track_id, 2_000 + LYRICS_CACHE_TTL_MS)
            .expect("load expired");
        assert!(expired.is_none());

        // Verify stale row was deleted from DB
        {
            let conn = store.lock_conn("verify_eviction").expect("lock");
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM lyrics_cache", [], |row| row.get(0))
                .expect("count lyrics_cache");
            assert_eq!(count, 0);
        }

        // Verify LyricsSource::None round-trip
        store
            .save_lyrics_cache(&track_id, LyricsSource::None, &[], 5_000)
            .expect("save none");
        let loaded_none = store
            .load_lyrics_cache(&track_id, 5_100)
            .expect("load none")
            .expect("hit none");
        assert!(loaded_none.0.is_empty());
        assert_eq!(loaded_none.1, LyricsSource::None);
    }

    #[test]
    fn invalid_stored_values_return_storage_failure() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        {
            let conn = store.lock_conn("seed_bad_rows").expect("lock");
            conn.execute(
                "INSERT INTO tracks (provider, external_id, title, artist, album, duration_ms, artwork_url, explicit)
                 VALUES ('bad_provider', 'x1', 'T', 'A', NULL, 100, NULL, 0)",
                [],
            )
            .expect("insert bad provider");
            conn.execute(
                "INSERT INTO favorites (provider, external_id, added_at_epoch_ms)
                 VALUES ('bad_provider', 'x1', 100)",
                [],
            )
            .expect("insert bad fav");
        }
        assert!(matches!(
            store.list_favorites(),
            Err(PlaybackError::StorageFailure { .. })
        ));

        let store2 = SqliteMetadataStore::open_in_memory().expect("in-memory store 2");
        {
            let conn = store2.lock_conn("seed_bad_explicit").expect("lock");
            conn.execute(
                "INSERT INTO tracks (provider, external_id, title, artist, album, duration_ms, artwork_url, explicit)
                 VALUES ('youtube', 'x2', 'T', 'A', NULL, 100, NULL, 9)",
                [],
            )
            .expect("insert bad explicit");
            conn.execute(
                "INSERT INTO favorites (provider, external_id, added_at_epoch_ms)
                 VALUES ('youtube', 'x2', 100)",
                [],
            )
            .expect("insert bad fav 2");
        }
        assert!(matches!(
            store2.list_favorites(),
            Err(PlaybackError::StorageFailure { .. })
        ));

        let store3 = SqliteMetadataStore::open_in_memory().expect("in-memory store 3");
        let bad_lyrics_id = TrackId {
            provider: ProviderId::YouTube,
            external_id: "x3".to_string(),
        };
        {
            let conn = store3.lock_conn("seed_bad_lyrics").expect("lock");
            conn.execute(
                "INSERT INTO lyrics_cache (provider, external_id, source, lines_json, cached_at_epoch_ms)
                 VALUES ('youtube', 'x3', 'bad_source', '[]', 1000)",
                [],
            )
            .expect("insert bad lyrics source");
        }
        assert!(matches!(
            store3.load_lyrics_cache(&bad_lyrics_id, 1500),
            Err(PlaybackError::StorageFailure { .. })
        ));

        {
            let conn = store3.lock_conn("seed_bad_json").expect("lock");
            conn.execute(
                "UPDATE lyrics_cache SET source = 'lrclib', lines_json = '{not json'
                 WHERE provider = 'youtube' AND external_id = 'x3'",
                [],
            )
            .expect("update bad json");
        }
        assert!(matches!(
            store3.load_lyrics_cache(&bad_lyrics_id, 1500),
            Err(PlaybackError::StorageFailure { .. })
        ));
    }

    #[test]
    fn clear_expired_lyrics_cache_evicts_stale_and_preserves_fresh() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let stale_a = TrackId {
            provider: ProviderId::YouTube,
            external_id: "stale-a".to_string(),
        };
        let boundary_stale = TrackId {
            provider: ProviderId::YouTube,
            external_id: "boundary-stale".to_string(),
        };
        let fresh_boundary = TrackId {
            provider: ProviderId::YouTube,
            external_id: "fresh-boundary".to_string(),
        };
        let fresh_recent = TrackId {
            provider: ProviderId::YouTube,
            external_id: "fresh-recent".to_string(),
        };

        let now = LYRICS_CACHE_TTL_MS + 10_000;
        let lines = vec![LyricsLine {
            start_ms: 0,
            end_ms: Some(1_000),
            text: "Line".to_string(),
            words: None,
        }];

        store
            .save_lyrics_cache(&stale_a, LyricsSource::Lrclib, &lines, 1_000)
            .expect("save stale_a");
        store
            .save_lyrics_cache(
                &boundary_stale,
                LyricsSource::Lrclib,
                &lines,
                now - LYRICS_CACHE_TTL_MS,
            )
            .expect("save boundary_stale");
        store
            .save_lyrics_cache(
                &fresh_boundary,
                LyricsSource::Embedded,
                &lines,
                now - LYRICS_CACHE_TTL_MS + 1,
            )
            .expect("save fresh_boundary");
        store
            .save_lyrics_cache(&fresh_recent, LyricsSource::None, &[], now - 500)
            .expect("save fresh_recent");

        // Early timestamp (< LYRICS_CACHE_TTL_MS) must return 0 and delete nothing.
        assert_eq!(
            store
                .clear_expired_lyrics_cache(LYRICS_CACHE_TTL_MS - 1)
                .expect("early timestamp"),
            0
        );
        assert!(store
            .load_lyrics_cache(&stale_a, 1_500)
            .expect("still present")
            .is_some());

        // Evict entries with age >= LYRICS_CACHE_TTL_MS.
        let evicted = store
            .clear_expired_lyrics_cache(now)
            .expect("clear expired");
        assert_eq!(evicted, 2);

        assert!(store
            .load_lyrics_cache(&stale_a, now)
            .expect("stale_a evicted")
            .is_none());
        assert!(store
            .load_lyrics_cache(&boundary_stale, now)
            .expect("boundary_stale evicted")
            .is_none());
        assert_eq!(
            store
                .load_lyrics_cache(&fresh_boundary, now)
                .expect("fresh_boundary kept")
                .map(|(_, s)| s),
            Some(LyricsSource::Embedded)
        );
        assert_eq!(
            store
                .load_lyrics_cache(&fresh_recent, now)
                .expect("fresh_recent kept")
                .map(|(_, s)| s),
            Some(LyricsSource::None)
        );
    }

    #[test]
    fn canonical_lyrics_cache_supports_positive_30d_and_negative_7d_ttl() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let pos_key = "artist::song::36";
        let neg_key = "artist::missing::40";

        let enhanced = LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: Some(2_000),
                text: "Word".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 1_000,
                    end_ms: 2_000,
                    text: "Word".to_string(),
                }]),
            }],
        };
        let none_payload = LyricsPayload {
            kind: LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        };

        assert!(store
            .load_canonical_lyrics_cache(pos_key, 1_000)
            .unwrap()
            .is_none());

        store
            .save_canonical_lyrics_cache(pos_key, &enhanced, 1_000)
            .unwrap();
        store
            .save_canonical_lyrics_cache(neg_key, &none_payload, 1_000)
            .unwrap();

        // Negative entry hits just before 7d TTL, misses at exact 7d TTL
        let hit_neg = store
            .load_canonical_lyrics_cache(neg_key, 1_000 + LYRICS_NEGATIVE_CACHE_TTL_MS - 1)
            .unwrap()
            .expect("negative hit within 7d");
        assert_eq!(hit_neg, none_payload);
        assert!(store
            .load_canonical_lyrics_cache(neg_key, 1_000 + LYRICS_NEGATIVE_CACHE_TTL_MS)
            .unwrap()
            .is_none());

        // Positive entry remains valid past 7d, up to 30d - 1 ms, then expires at 30d
        let hit_pos = store
            .load_canonical_lyrics_cache(pos_key, 1_000 + LYRICS_CACHE_TTL_MS - 1)
            .unwrap()
            .expect("positive hit within 30d");
        assert_eq!(hit_pos, enhanced);
        assert!(store
            .load_canonical_lyrics_cache(pos_key, 1_000 + LYRICS_CACHE_TTL_MS)
            .unwrap()
            .is_none());

        // clear_expired_lyrics_cache evicts expired v2 negative entry even when now < 30d
        store
            .save_canonical_lyrics_cache(neg_key, &none_payload, 1_000)
            .unwrap();
        store
            .save_canonical_lyrics_cache(pos_key, &enhanced, 1_000)
            .unwrap();
        let evicted = store
            .clear_expired_lyrics_cache(1_000 + LYRICS_NEGATIVE_CACHE_TTL_MS)
            .unwrap();
        assert_eq!(evicted, 1);
        assert!(store
            .load_canonical_lyrics_cache(pos_key, 1_000 + LYRICS_NEGATIVE_CACHE_TTL_MS)
            .unwrap()
            .is_some());
    }

    #[test]
    fn canonical_lyrics_cache_invalid_rows_and_app_settings_offset_clamping() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");

        // Default offset is 0
        assert_eq!(store.get_lyrics_offset_ms().unwrap(), 0);

        // Clamping + persistence
        assert_eq!(store.set_lyrics_offset_ms(-3_000).unwrap(), -1_500);
        assert_eq!(store.get_lyrics_offset_ms().unwrap(), -1_500);
        assert_eq!(store.set_lyrics_offset_ms(3_000).unwrap(), 1_500);
        assert_eq!(store.get_lyrics_offset_ms().unwrap(), 1_500);
        assert_eq!(store.set_lyrics_offset_ms(-350).unwrap(), -350);
        assert_eq!(store.get_lyrics_offset_ms().unwrap(), -350);

        // Corrupt setting value returns StorageFailure
        {
            let conn = store.lock_conn("seed_bad_offset").unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO app_settings (key, value) VALUES (?1, 'not_an_int')",
                params![SETTING_LYRICS_OFFSET_MS],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO lyrics_cache_v2 (canonical_key, kind, source, lines_json, cached_at_epoch_ms, expires_at_epoch_ms)
                 VALUES ('bad_kind', 'weird', 'lrclib', '[]', 1, 999999)",
                [],
            )
            .unwrap();
        }
        assert!(matches!(
            store.get_lyrics_offset_ms(),
            Err(PlaybackError::StorageFailure { .. })
        ));
        assert!(matches!(
            store.load_canonical_lyrics_cache("bad_kind", 100),
            Err(PlaybackError::StorageFailure { .. })
        ));

        // Cover Synced/Plain round-trip in v2 cache
        let synced = LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 500,
                end_ms: None,
                text: "Synced line".to_string(),
                words: None,
            }],
        };
        store
            .save_canonical_lyrics_cache("synced_k", &synced, 100)
            .unwrap();
        assert_eq!(
            store.load_canonical_lyrics_cache("synced_k", 200).unwrap(),
            Some(synced)
        );

        let plain = LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Embedded,
            lines: vec![LyricsLine {
                start_ms: 0,
                end_ms: None,
                text: "Plain line".to_string(),
                words: None,
            }],
        };
        store
            .save_canonical_lyrics_cache("plain_k", &plain, 100)
            .unwrap();
        assert_eq!(
            store.load_canonical_lyrics_cache("plain_k", 200).unwrap(),
            Some(plain)
        );
    }

    #[test]
    fn canonical_lyrics_cache_prevents_downgrade_when_unexpired_and_allows_upgrade() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let key = "artist::song::40";

        let enhanced = LyricsPayload {
            kind: LyricsKind::Enhanced,
            source: LyricsSource::Embedded,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: Some(2_000),
                text: "Word".to_string(),
                words: Some(vec![LyricsWord {
                    start_ms: 1_000,
                    end_ms: 2_000,
                    text: "Word".to_string(),
                }]),
            }],
        };
        let synced = LyricsPayload {
            kind: LyricsKind::Synced,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 1_000,
                end_ms: None,
                text: "Synced".to_string(),
                words: None,
            }],
        };
        let plain = LyricsPayload {
            kind: LyricsKind::Plain,
            source: LyricsSource::Lrclib,
            lines: vec![LyricsLine {
                start_ms: 0,
                end_ms: None,
                text: "Plain".to_string(),
                words: None,
            }],
        };
        let none = LyricsPayload {
            kind: LyricsKind::None,
            source: LyricsSource::None,
            lines: Vec::new(),
        };

        // Plain -> Synced -> Enhanced upgrades are allowed
        store
            .save_canonical_lyrics_cache(key, &plain, 1_000)
            .unwrap();
        store
            .save_canonical_lyrics_cache(key, &synced, 2_000)
            .unwrap();
        assert_eq!(
            store.load_canonical_lyrics_cache(key, 2_500).unwrap(),
            Some(synced.clone())
        );

        // Synced cannot be downgraded to Plain or None while unexpired
        store
            .save_canonical_lyrics_cache(key, &plain, 3_000)
            .unwrap();
        store
            .save_canonical_lyrics_cache(key, &none, 4_000)
            .unwrap();
        assert_eq!(
            store.load_canonical_lyrics_cache(key, 4_500).unwrap(),
            Some(synced.clone())
        );

        // Upgrade Synced -> Enhanced
        store
            .save_canonical_lyrics_cache(key, &enhanced, 5_000)
            .unwrap();
        assert_eq!(
            store.load_canonical_lyrics_cache(key, 5_500).unwrap(),
            Some(enhanced.clone())
        );

        // Enhanced cannot be downgraded to Synced, Plain, or None while unexpired
        store
            .save_canonical_lyrics_cache(key, &synced, 6_000)
            .unwrap();
        store
            .save_canonical_lyrics_cache(key, &plain, 7_000)
            .unwrap();
        store
            .save_canonical_lyrics_cache(key, &none, 8_000)
            .unwrap();
        assert_eq!(
            store.load_canonical_lyrics_cache(key, 8_500).unwrap(),
            Some(enhanced)
        );

        // After expiry, a new entry can overwrite
        let after_ttl = 5_000 + LYRICS_CACHE_TTL_MS;
        store
            .save_canonical_lyrics_cache(key, &synced, after_ttl)
            .unwrap();
        assert_eq!(
            store
                .load_canonical_lyrics_cache(key, after_ttl + 1)
                .unwrap(),
            Some(synced)
        );
    }

    #[test]
    fn artwork_cache_supports_positive_negative_and_expiry() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let pos_key = "artist::hit::36";
        let neg_key = "artist::miss::36";

        assert!(store.load_artwork_cache(pos_key, 1_000).unwrap().is_none());

        store
            .save_artwork_cache(pos_key, Some("https://cdn.test/600x600bb.jpg"), 1_000)
            .unwrap();
        store.save_artwork_cache(neg_key, None, 1_000).unwrap();

        assert_eq!(
            store
                .load_artwork_cache(pos_key, 1_000 + ARTWORK_CACHE_TTL_MS - 1)
                .unwrap(),
            Some(Some("https://cdn.test/600x600bb.jpg".to_string()))
        );
        assert!(store
            .load_artwork_cache(pos_key, 1_000 + ARTWORK_CACHE_TTL_MS)
            .unwrap()
            .is_none());

        assert_eq!(
            store
                .load_artwork_cache(neg_key, 1_000 + ARTWORK_NEGATIVE_CACHE_TTL_MS - 1)
                .unwrap(),
            Some(None)
        );
        assert!(store
            .load_artwork_cache(neg_key, 1_000 + ARTWORK_NEGATIVE_CACHE_TTL_MS)
            .unwrap()
            .is_none());
    }

    #[test]
    fn app_preferences_default_round_trip_sanitization_and_corrupt_fallback() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");

        // Missing row returns defaults.
        assert_eq!(
            store.load_app_preferences().unwrap(),
            AppPreferences::default()
        );

        // Save with Standard/Lossless, duplicates, unknown providers, and out-of-range limits.
        let custom = AppPreferences {
            audio_quality_wifi: AudioQuality::Lossless,
            audio_quality_cellular: AudioQuality::Standard,
            autoplay_enabled: true,
            lyrics_provider_order: vec![
                "  LRCLIB ".to_string(),
                "unknown_provider".to_string(),
                "lrclib".to_string(),
                "Unison".to_string(),
                "youtube_transcript".to_string(),
            ],
            disabled_lyrics_providers: vec!["youtube_transcript".to_string()],
            prefer_word_by_word: false,
            audio_cache_limit_mb: 10,
            offline_only_mode: true,
            smart_download_enabled: true,
            smart_download_wifi_only: false,
            smart_download_limit_mb: 20_000,
        };
        let saved = store.save_app_preferences(&custom).unwrap();
        assert_eq!(saved.audio_quality_wifi, AudioQuality::Lossless);
        assert_eq!(saved.audio_quality_cellular, AudioQuality::Standard);
        assert!(saved.autoplay_enabled);
        assert_eq!(
            saved.lyrics_provider_order,
            vec!["lrclib", "unison", "youtube_transcript"]
        );
        assert_eq!(saved.disabled_lyrics_providers, vec!["youtube_transcript"]);
        assert!(!saved.prefer_word_by_word);
        assert_eq!(saved.audio_cache_limit_mb, 64);
        assert!(saved.offline_only_mode);
        assert!(saved.smart_download_enabled);
        assert!(!saved.smart_download_wifi_only);
        assert_eq!(saved.smart_download_limit_mb, 8_192);
        assert_eq!(store.load_app_preferences().unwrap(), saved);

        // Overwrite with High quality and upper/lower clamped limits.
        let high_prefs = AppPreferences {
            audio_quality_wifi: AudioQuality::High,
            audio_quality_cellular: AudioQuality::High,
            audio_cache_limit_mb: 9_999,
            smart_download_limit_mb: 1,
            ..AppPreferences::default()
        };
        let saved_high = store.save_app_preferences(&high_prefs).unwrap();
        assert_eq!(saved_high.audio_cache_limit_mb, 4_096);
        assert_eq!(saved_high.smart_download_limit_mb, 128);
        assert_eq!(store.load_app_preferences().unwrap(), saved_high);

        // Unknown audio quality string falls back to AudioQuality::High.
        {
            let conn = store.lock_conn("seed_unknown_quality").unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO app_settings (key, value) VALUES (?1, ?2)",
                params![
                    SETTING_APP_PREFERENCES_JSON,
                    r#"{"audio_quality_wifi":"ultra","audio_quality_cellular":"standard","autoplay_enabled":false,"lyrics_provider_order":[],"audio_cache_limit_mb":512,"offline_only_mode":false,"smart_download_enabled":false,"smart_download_wifi_only":true,"smart_download_limit_mb":512}"#
                ],
            )
            .unwrap();
        }
        let fallback_quality = store.load_app_preferences().unwrap();
        assert_eq!(fallback_quality.audio_quality_wifi, AudioQuality::High);
        assert_eq!(
            fallback_quality.audio_quality_cellular,
            AudioQuality::Standard
        );
        // Backwards-compatible JSON without new fields defaults cleanly.
        assert!(fallback_quality.disabled_lyrics_providers.is_empty());
        assert!(fallback_quality.prefer_word_by_word);

        // Corrupt JSON falls back cleanly to AppPreferences::default().
        {
            let conn = store.lock_conn("seed_corrupt_prefs").unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO app_settings (key, value) VALUES (?1, '{not json')",
                params![SETTING_APP_PREFERENCES_JSON],
            )
            .unwrap();
        }
        assert_eq!(
            store.load_app_preferences().unwrap(),
            AppPreferences::default()
        );
    }

    #[test]
    fn queue_snapshot_round_trip_position_update_and_defensive_loading() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        assert!(store.load_queue_snapshot().unwrap().is_none());

        let t1 = make_track(ProviderId::YouTube, "q1", "First");
        let t2 = make_track(ProviderId::Qobuz, "q2", "Second");
        let t3 = make_track(ProviderId::Tidal, "q3", "Third");
        let queue = AudioQueue {
            items: vec![t1.clone(), t2.clone(), t3.clone()],
            current_index: Some(1),
            repeat_mode: RepeatMode::All,
            shuffle_enabled: true,
            shuffle_order: vec![2, 0, 1],
        };

        store.save_queue_snapshot(&queue, 42_000, 1_000).unwrap();
        let loaded = store
            .load_queue_snapshot()
            .unwrap()
            .expect("snapshot should exist");
        assert_eq!(loaded.queue, queue);
        assert_eq!(loaded.position_ms, 42_000);
        assert_eq!(loaded.updated_at_epoch_ms, 1_000);

        // Scalar position update preserves queue payload.
        store.update_queue_position_ms(55_500, 2_000).unwrap();
        let updated = store
            .load_queue_snapshot()
            .unwrap()
            .expect("updated snapshot");
        assert_eq!(updated.queue, queue);
        assert_eq!(updated.position_ms, 55_500);
        assert_eq!(updated.updated_at_epoch_ms, 2_000);

        // Cover RepeatMode::One and RepeatMode::Off plus None current_index.
        let one_queue = AudioQueue {
            items: vec![t1.clone()],
            current_index: Some(0),
            repeat_mode: RepeatMode::One,
            shuffle_enabled: false,
            shuffle_order: Vec::new(),
        };
        store
            .save_queue_snapshot(&one_queue, 10_000, 3_000)
            .unwrap();
        assert_eq!(
            store.load_queue_snapshot().unwrap().unwrap().queue,
            one_queue
        );

        let off_queue = AudioQueue {
            items: Vec::new(),
            current_index: None,
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            shuffle_order: Vec::new(),
        };
        store.save_queue_snapshot(&off_queue, 0, 4_000).unwrap();
        assert_eq!(
            store.load_queue_snapshot().unwrap().unwrap().queue,
            off_queue
        );

        // Out-of-bounds current_index, mismatched shuffle_order, and unknown repeat_mode normalize safely.
        {
            let conn = store.lock_conn("seed_defensive_queue").unwrap();
            conn.execute(
                "UPDATE queue_state
                 SET queue_json = ?1, current_index = 99, position_ms = 500, updated_at_epoch_ms = 5000
                 WHERE singleton_id = 1",
                params![
                    r#"{"items":[{"provider":"youtube","external_id":"a","title":"A","artist":"Art","album":null,"duration_ms":1000,"artwork_url":null,"explicit":false},{"provider":"local_file","external_id":"b","title":"B","artist":"Art","album":null,"duration_ms":1000,"artwork_url":null,"explicit":true}],"repeat_mode":"weird","shuffle_enabled":true,"shuffle_order":[0]}"#
                ],
            )
            .unwrap();
        }
        let sanitized = store.load_queue_snapshot().unwrap().unwrap();
        assert_eq!(sanitized.queue.items.len(), 2);
        assert_eq!(sanitized.queue.current_index, None);
        assert_eq!(sanitized.queue.repeat_mode, RepeatMode::Off);
        assert!(!sanitized.queue.shuffle_enabled);
        assert!(sanitized.queue.shuffle_order.is_empty());

        // Unknown provider inside TrackDto fails with StorageFailure.
        {
            let conn = store.lock_conn("seed_bad_queue_provider").unwrap();
            conn.execute(
                "UPDATE queue_state SET queue_json = ?1 WHERE singleton_id = 1",
                params![
                    r#"{"items":[{"provider":"unknown","external_id":"a","title":"A","artist":"Art","album":null,"duration_ms":1000,"artwork_url":null,"explicit":false}],"repeat_mode":"off","shuffle_enabled":false,"shuffle_order":[]}"#
                ],
            )
            .unwrap();
        }
        assert!(matches!(
            store.load_queue_snapshot(),
            Err(PlaybackError::StorageFailure { .. })
        ));

        // Corrupt JSON fails with StorageFailure.
        {
            let conn = store.lock_conn("seed_corrupt_queue_json").unwrap();
            conn.execute(
                "UPDATE queue_state SET queue_json = '{bad' WHERE singleton_id = 1",
                [],
            )
            .unwrap();
        }
        assert!(matches!(
            store.load_queue_snapshot(),
            Err(PlaybackError::StorageFailure { .. })
        ));
    }

    #[test]
    fn downloads_crud_lru_ordering_most_played_and_invalid_rows() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let t_manual = make_track(ProviderId::YouTube, "dl-manual", "Manual Song");
        let t_auto_old = make_track(ProviderId::Qobuz, "dl-auto-old", "Auto Old");
        let t_auto_tie = make_track(ProviderId::Tidal, "dl-auto-tie", "Auto Tie");
        let t_downloading = make_track(ProviderId::YouTube, "dl-progress", "In Progress");
        let t_failed = make_track(ProviderId::LocalFile, "dl-failed", "Failed");
        let t_available = make_track(ProviderId::YouTube, "dl-avail", "Available");

        assert!(store.get_download(&t_manual.id).unwrap().is_none());
        assert!(store.list_downloads().unwrap().is_empty());
        assert!(store.list_auto_downloads_lru().unwrap().is_empty());
        assert!(store.delete_download(&t_manual.id).unwrap().is_none());

        let manual_info = DownloadedTrackInfo {
            track: t_manual.clone(),
            status: DownloadStatus::Downloaded,
            progress_percent: 150, // clamped to 100
            file_path: Some("/tmp/manual.m4a".to_string()),
            size_bytes: 4_000,
            is_auto_download: false,
            downloaded_at_epoch_ms: 5_000,
            last_played_at_epoch_ms: 100,
        };
        let auto_old_info = DownloadedTrackInfo {
            track: t_auto_old.clone(),
            status: DownloadStatus::Downloaded,
            progress_percent: 100,
            file_path: Some("/tmp/auto_old.m4a".to_string()),
            size_bytes: 2_000,
            is_auto_download: true,
            downloaded_at_epoch_ms: 1_000,
            last_played_at_epoch_ms: 500,
        };
        let auto_tie_info = DownloadedTrackInfo {
            track: t_auto_tie.clone(),
            status: DownloadStatus::Downloaded,
            progress_percent: 100,
            file_path: None,
            size_bytes: 3_000,
            is_auto_download: true,
            downloaded_at_epoch_ms: 2_000,
            last_played_at_epoch_ms: 500,
        };
        let downloading_info = DownloadedTrackInfo {
            track: t_downloading.clone(),
            status: DownloadStatus::Downloading,
            progress_percent: 45,
            file_path: None,
            size_bytes: 500,
            is_auto_download: true,
            downloaded_at_epoch_ms: 3_000,
            last_played_at_epoch_ms: 0,
        };
        let failed_info = DownloadedTrackInfo {
            track: t_failed.clone(),
            status: DownloadStatus::Failed,
            progress_percent: 0,
            file_path: None,
            size_bytes: 0,
            is_auto_download: false,
            downloaded_at_epoch_ms: 4_000,
            last_played_at_epoch_ms: 0,
        };
        let available_info = DownloadedTrackInfo {
            track: t_available.clone(),
            status: DownloadStatus::Available,
            progress_percent: 0,
            file_path: None,
            size_bytes: 0,
            is_auto_download: false,
            downloaded_at_epoch_ms: 500,
            last_played_at_epoch_ms: 0,
        };

        for info in [
            &manual_info,
            &auto_old_info,
            &auto_tie_info,
            &downloading_info,
            &failed_info,
            &available_info,
        ] {
            store.upsert_download(info).unwrap();
        }

        // get_download verifies progress clamping to 100.
        let fetched = store
            .get_download(&t_manual.id)
            .unwrap()
            .expect("manual download");
        assert_eq!(fetched.progress_percent, 100);
        assert_eq!(fetched.status, DownloadStatus::Downloaded);
        assert_eq!(fetched.file_path.as_deref(), Some("/tmp/manual.m4a"));

        // Upsert updates existing row on conflict.
        let mut updated_downloading = downloading_info.clone();
        updated_downloading.progress_percent = 80;
        store.upsert_download(&updated_downloading).unwrap();
        assert_eq!(
            store
                .get_download(&t_downloading.id)
                .unwrap()
                .unwrap()
                .progress_percent,
            80
        );

        // list_downloads orders by downloaded_at_epoch_ms DESC.
        let all_downloads = store.list_downloads().unwrap();
        assert_eq!(all_downloads.len(), 6);
        assert_eq!(all_downloads[0].track.id, t_manual.id);
        assert_eq!(all_downloads[5].track.id, t_available.id);
        assert_eq!(all_downloads[1].status, DownloadStatus::Failed);
        assert_eq!(all_downloads[2].status, DownloadStatus::Downloading);
        assert_eq!(all_downloads[5].status, DownloadStatus::Available);

        // list_auto_downloads_lru includes only is_auto_download=1 AND status='downloaded',
        // ordered by last_played_at_epoch_ms ASC, downloaded_at_epoch_ms ASC.
        let lru_before = store.list_auto_downloads_lru().unwrap();
        assert_eq!(lru_before.len(), 2);
        assert_eq!(lru_before[0].track.id, t_auto_old.id);
        assert_eq!(lru_before[1].track.id, t_auto_tie.id);

        // Touching t_auto_old flips the LRU order.
        store
            .touch_download_last_played(&t_auto_old.id, 9_000)
            .unwrap();
        let lru_after = store.list_auto_downloads_lru().unwrap();
        assert_eq!(lru_after[0].track.id, t_auto_tie.id);
        assert_eq!(lru_after[1].track.id, t_auto_old.id);
        assert_eq!(lru_after[1].last_played_at_epoch_ms, 9_000);

        // delete_download returns file_path when present and None when absent.
        assert_eq!(
            store.delete_download(&t_manual.id).unwrap().as_deref(),
            Some("/tmp/manual.m4a")
        );
        assert!(store.get_download(&t_manual.id).unwrap().is_none());
        assert_eq!(store.delete_download(&t_auto_tie.id).unwrap(), None);
        assert!(store.get_download(&t_auto_tie.id).unwrap().is_none());

        // list_most_played_tracks: limit=0 returns empty; otherwise play_count DESC, latest DESC.
        assert!(store.list_most_played_tracks(0).unwrap().is_empty());
        store.record_playback(&t_manual, 100).unwrap();
        store.record_playback(&t_manual, 200).unwrap();
        store.record_playback(&t_auto_old, 150).unwrap();
        store.record_playback(&t_auto_old, 350).unwrap();
        store.record_playback(&t_auto_tie, 500).unwrap();
        let top_two = store.list_most_played_tracks(2).unwrap();
        assert_eq!(
            top_two,
            vec![(t_auto_old.clone(), 2), (t_manual.clone(), 2)]
        );
        let top_all = store.list_most_played_tracks(10).unwrap();
        assert_eq!(top_all.len(), 3);
        assert_eq!(top_all[2], (t_auto_tie.clone(), 1));

        // Unknown status falls back to Available; negative numeric columns fail with StorageFailure.
        {
            let conn = store.lock_conn("seed_weird_download").unwrap();
            conn.execute(
                "UPDATE downloads SET status = 'mystery' WHERE provider = 'youtube' AND external_id = 'dl-avail'",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            store.get_download(&t_available.id).unwrap().unwrap().status,
            DownloadStatus::Available
        );
        {
            let conn = store.lock_conn("seed_negative_size").unwrap();
            conn.execute(
                "UPDATE downloads SET size_bytes = -1 WHERE provider = 'youtube' AND external_id = 'dl-avail'",
                [],
            )
            .unwrap();
        }
        assert!(matches!(
            store.get_download(&t_available.id),
            Err(PlaybackError::StorageFailure { .. })
        ));
    }

    #[test]
    fn storage_stats_and_scoped_clear_cache_cover_all_scopes() {
        let temp = TempDbFile::new("stats_and_clear_cache");
        let file_store = SqliteMetadataStore::open_file(&temp.path).expect("file store");
        let mem_store = SqliteMetadataStore::open_in_memory().expect("in-memory store");

        // Miss on home_feed_cache returns Ok(None).
        assert!(mem_store
            .load_home_feed_cache("missing-key", 1_000)
            .unwrap()
            .is_none());

        // Overflow on u64 -> i64 maps cleanly to StorageFailure.
        let t1 = make_track(ProviderId::YouTube, "st-1", "One");
        let t2 = make_track(ProviderId::Qobuz, "st-2", "Two");
        let t3 = make_track(ProviderId::Tidal, "st-3", "Three");
        assert!(matches!(
            mem_store.add_favorite(&t1, u64::MAX),
            Err(PlaybackError::StorageFailure { .. })
        ));

        let populate = |store: &SqliteMetadataStore| {
            store
                .save_lyrics_cache(&t1.id, LyricsSource::Lrclib, &[], 1_000)
                .unwrap();
            store
                .save_canonical_lyrics_cache(
                    "artist::one::35",
                    &LyricsPayload {
                        kind: LyricsKind::Plain,
                        source: LyricsSource::Lrclib,
                        lines: Vec::new(),
                    },
                    1_000,
                )
                .unwrap();
            store
                .save_artwork_cache("artist::one::35", Some("https://cdn.test/a.jpg"), 1_000)
                .unwrap();
            store
                .save_home_feed_cache("home:v1:PE", "{}", 1_000, 60_000)
                .unwrap();
            store
                .upsert_download(&DownloadedTrackInfo {
                    track: t1.clone(),
                    status: DownloadStatus::Downloaded,
                    progress_percent: 100,
                    file_path: Some("/tmp/1.m4a".to_string()),
                    size_bytes: 1_000,
                    is_auto_download: false,
                    downloaded_at_epoch_ms: 1_000,
                    last_played_at_epoch_ms: 1_000,
                })
                .unwrap();
            store
                .upsert_download(&DownloadedTrackInfo {
                    track: t2.clone(),
                    status: DownloadStatus::Downloaded,
                    progress_percent: 100,
                    file_path: Some("/tmp/2.m4a".to_string()),
                    size_bytes: 2_500,
                    is_auto_download: true,
                    downloaded_at_epoch_ms: 2_000,
                    last_played_at_epoch_ms: 2_000,
                })
                .unwrap();
            store
                .upsert_download(&DownloadedTrackInfo {
                    track: t3.clone(),
                    status: DownloadStatus::Downloading,
                    progress_percent: 50,
                    file_path: None,
                    size_bytes: 999,
                    is_auto_download: true,
                    downloaded_at_epoch_ms: 3_000,
                    last_played_at_epoch_ms: 0,
                })
                .unwrap();
        };

        populate(&file_store);
        populate(&mem_store);

        let file_stats = file_store.get_storage_stats().unwrap();
        assert_eq!(file_stats.lyrics_entries, 2);
        assert_eq!(file_stats.artwork_entries, 1);
        assert_eq!(file_stats.home_feed_entries, 1);
        assert_eq!(file_stats.downloaded_tracks, 2);
        assert_eq!(file_stats.downloads_bytes, 3_500);
        assert!(file_stats.database_bytes > 0);

        let mem_stats = mem_store.get_storage_stats().unwrap();
        assert_eq!(mem_stats.database_bytes, 0);
        assert_eq!(mem_stats.downloaded_tracks, 2);
        assert_eq!(mem_stats.downloads_bytes, 3_500);

        // StreamUrls is in-memory only -> 0 rows deleted in SQLite.
        assert_eq!(
            mem_store.clear_cache(CacheClearScope::StreamUrls).unwrap(),
            0
        );
        assert_eq!(mem_store.clear_cache(CacheClearScope::Lyrics).unwrap(), 2);
        assert_eq!(mem_store.clear_cache(CacheClearScope::Artwork).unwrap(), 1);
        assert_eq!(mem_store.clear_cache(CacheClearScope::HomeFeed).unwrap(), 1);
        assert_eq!(
            mem_store.clear_cache(CacheClearScope::Downloads).unwrap(),
            3
        );

        let empty_stats = mem_store.get_storage_stats().unwrap();
        assert_eq!(empty_stats.lyrics_entries, 0);
        assert_eq!(empty_stats.artwork_entries, 0);
        assert_eq!(empty_stats.home_feed_entries, 0);
        assert_eq!(empty_stats.downloaded_tracks, 0);
        assert_eq!(empty_stats.downloads_bytes, 0);

        // CacheClearScope::All clears lyrics (v1+v2), artwork, and home_feed while keeping downloads.
        populate(&mem_store);
        assert_eq!(mem_store.clear_cache(CacheClearScope::All).unwrap(), 4);
        let after_all = mem_store.get_storage_stats().unwrap();
        assert_eq!(after_all.lyrics_entries, 0);
        assert_eq!(after_all.artwork_entries, 0);
        assert_eq!(after_all.home_feed_entries, 0);
        assert_eq!(after_all.downloaded_tracks, 2);
    }

    #[test]
    fn lyrics_translation_cache_hit_hash_miss_and_28d_ttl_eviction() {
        let store = SqliteMetadataStore::open_in_memory().expect("in-memory store");
        let key = "artist::song::180";

        assert!(store
            .load_lyrics_translation_cache(key, "translate", "es", "hash-a", 1_000)
            .unwrap()
            .is_none());

        store
            .save_lyrics_translation_cache(
                key,
                "translate",
                "es",
                "hash-a",
                r#"["Hola"]"#,
                Some("en"),
                1_000,
            )
            .unwrap();

        // Hit within 28d TTL
        let hit = store
            .load_lyrics_translation_cache(
                key,
                "translate",
                "es",
                "hash-a",
                1_000 + LYRICS_TRANSLATION_CACHE_TTL_MS - 1,
            )
            .unwrap();
        assert_eq!(
            hit,
            Some((r#"["Hola"]"#.to_string(), Some("en".to_string())))
        );

        // Different lines_hash or mode or target_lang misses
        assert!(store
            .load_lyrics_translation_cache(key, "translate", "es", "hash-b", 2_000)
            .unwrap()
            .is_none());
        assert!(store
            .load_lyrics_translation_cache(key, "romanize", "es", "hash-a", 2_000)
            .unwrap()
            .is_none());
        assert!(store
            .load_lyrics_translation_cache(key, "translate", "fr", "hash-a", 2_000)
            .unwrap()
            .is_none());

        // Exact TTL boundary expires and evicts row
        assert!(store
            .load_lyrics_translation_cache(
                key,
                "translate",
                "es",
                "hash-a",
                1_000 + LYRICS_TRANSLATION_CACHE_TTL_MS,
            )
            .unwrap()
            .is_none());
        assert!(store
            .load_lyrics_translation_cache(key, "translate", "es", "hash-a", 2_000)
            .unwrap()
            .is_none());
    }

    #[test]
    fn eq_profiles_crud_and_active_profile_persist_across_reopen() {
        use crate::audio::{EqBand, EqFilterType};

        let store = SqliteMetadataStore::open_in_memory().unwrap();
        assert!(store.load_active_eq_profile().unwrap().is_none());
        assert!(store.list_eq_profiles().unwrap().is_empty());

        let custom = EqProfile {
            id: "custom-hd600".to_string(),
            name: "HD 600".to_string(),
            enabled: true,
            preamp_db: -4.5,
            bands: vec![
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::LowShelf,
                    freq_hz: 105.0,
                    gain_db: 4.5,
                    q: 0.71,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 3_000.0,
                    gain_db: -2.0,
                    q: 1.5,
                },
            ],
            limiter_enabled: true,
        };

        let saved_active = store.save_active_eq_profile(&custom).unwrap();
        assert_eq!(saved_active, custom);
        assert_eq!(
            store.load_active_eq_profile().unwrap(),
            Some(custom.clone())
        );

        store.upsert_eq_profile(&custom, 1_000).unwrap();
        let listed = store.list_eq_profiles().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0], custom);

        let mut updated = custom.clone();
        updated.preamp_db = -3.0;
        store.upsert_eq_profile(&updated, 2_000).unwrap();
        let listed_after_update = store.list_eq_profiles().unwrap();
        assert_eq!(listed_after_update.len(), 1);
        assert_eq!(listed_after_update[0].preamp_db, -3.0);

        assert!(store.delete_eq_profile("custom-hd600").unwrap());
        assert!(!store.delete_eq_profile("custom-hd600").unwrap());
        assert!(store.list_eq_profiles().unwrap().is_empty());
    }
}
