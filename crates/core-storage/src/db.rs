//! Offline-first SQLite (WAL) store for media library, watch progress,
//! HLC oplog sync state, dismissed hints, and LRU cache index.

use crate::StorageError;
use chrono::{DateTime, Utc};
use core_domain::{HlcTimestamp, MediaItem, MediaKind, OplogEntry, WatchProgress};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -32768;
PRAGMA mmap_size = 134217728;

CREATE TABLE IF NOT EXISTS schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS media_items (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    year INTEGER,
    source_id TEXT NOT NULL,
    source_path TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_media_kind ON media_items(kind);
CREATE INDEX IF NOT EXISTS idx_media_source ON media_items(source_id, source_path);
CREATE INDEX IF NOT EXISTS idx_media_source_path ON media_items(source_path);

CREATE TABLE IF NOT EXISTS watch_progress (
    media_id TEXT PRIMARY KEY,
    position_ms INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    completed INTEGER NOT NULL,
    selected_audio_track TEXT,
    selected_subtitle_track TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS episode_progress (
    media_id TEXT NOT NULL,
    episode_id TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    hlc_physical_ms INTEGER NOT NULL,
    hlc_logical INTEGER NOT NULL,
    hlc_device_id TEXT NOT NULL,
    PRIMARY KEY(media_id,episode_id)
);
CREATE TABLE IF NOT EXISTS episode_progress_sessions (
    media_id TEXT NOT NULL,
    episode_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    last_seq INTEGER NOT NULL,
    active INTEGER NOT NULL,
    PRIMARY KEY(media_id,episode_id,device_id,session_id)
);

CREATE TABLE IF NOT EXISTS oplog (
    op_id TEXT PRIMARY KEY,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    field TEXT NOT NULL,
    value_json TEXT NOT NULL,
    hlc_physical_ms INTEGER NOT NULL,
    hlc_logical INTEGER NOT NULL,
    hlc_device_id TEXT NOT NULL,
    deleted INTEGER NOT NULL,
    synced INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_oplog_synced ON oplog(synced, hlc_physical_ms);

CREATE TABLE IF NOT EXISTS lww_state (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    field TEXT NOT NULL,
    value_json TEXT NOT NULL,
    hlc_physical_ms INTEGER NOT NULL,
    hlc_logical INTEGER NOT NULL,
    hlc_device_id TEXT NOT NULL,
    deleted INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id, field)
);

CREATE TABLE IF NOT EXISTS cache_entries (
    cache_key TEXT PRIMARY KEY,
    category TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    blurhash TEXT,
    accent_hex TEXT,
    last_accessed_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cache_lru ON cache_entries(last_accessed_ms ASC);

CREATE TABLE IF NOT EXISTS dismissed_hints (
    hint_key TEXT PRIMARY KEY,
    dismissed_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS kv_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL
);
"#;

/// Thread-safe SQLite repository handle with WAL read/write connection separation:
/// concurrent readers scale across a lock-striped read-only pool while writes serialize
/// cleanly on the single WAL writer connection.
#[derive(Clone)]
pub struct LocalDatabase {
    conn: Arc<Mutex<Connection>>,
    readers: Arc<Vec<Mutex<Connection>>>,
    reader_cursor: Arc<AtomicUsize>,
}

const READ_POOL_SIZE: usize = 4;
const READER_PRAGMAS_SQL: &str = r#"
PRAGMA query_only = ON;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16384;
PRAGMA mmap_size = 134217728;
"#;

impl LocalDatabase {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path_ref = path.as_ref();
        if let Some(parent) = path_ref.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path_ref)?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        conn.execute_batch(SCHEMA_SQL)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_meta(key, value) VALUES('version', '1')",
            [],
        )?;

        let mut readers = Vec::with_capacity(READ_POOL_SIZE);
        for _ in 0..READ_POOL_SIZE {
            if let Ok(rc) = Connection::open_with_flags(
                path_ref,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) {
                let _ = rc.busy_timeout(std::time::Duration::from_secs(5));
                let _ = rc.execute_batch(READER_PRAGMAS_SQL);
                readers.push(Mutex::new(rc));
            }
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(readers),
            reader_cursor: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Vec::new()),
            reader_cursor: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::LockPoisoned)?;
        f(&mut guard)
    }

    pub(crate) fn with_read_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let count = self.readers.len();
        if count == 0 {
            let guard = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
            return f(&guard);
        }
        let start = self.reader_cursor.fetch_add(1, Ordering::Relaxed) % count;
        for offset in 0..count {
            let idx = (start + offset) % count;
            if let Ok(guard) = self.readers[idx].try_lock() {
                return f(&guard);
            }
        }
        let guard = self.readers[start]
            .lock()
            .map_err(|_| StorageError::LockPoisoned)?;
        f(&guard)
    }

    pub fn upsert_media_item(&self, item: &MediaItem) -> Result<(), StorageError> {
        let payload = serde_json::to_string(item)?;
        let kind_str = serde_json::to_string(&item.kind)?;
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO media_items(id, kind, title, year, source_id, source_path, payload_json, updated_at)
                VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(id) DO UPDATE SET
                    kind=excluded.kind,
                    title=excluded.title,
                    year=excluded.year,
                    source_id=excluded.source_id,
                    source_path=excluded.source_path,
                    payload_json=excluded.payload_json,
                    updated_at=excluded.updated_at
                "#,
                params![
                    item.id,
                    kind_str,
                    item.title,
                    item.year.map(i64::from),
                    item.source_id,
                    item.source_path,
                    payload,
                    item.updated_at.to_rfc3339()
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_media_item(&self, id: &str) -> Result<Option<MediaItem>, StorageError> {
        self.with_read_conn(|conn| {
            let raw: Option<String> = conn.query_row("SELECT payload_json FROM media_items WHERE id=?1",params![id],|row|row.get(0)).optional()?;
            raw.map(|v|serde_json::from_str(&v).map_err(StorageError::from)).transpose()
        })
    }

    pub fn find_media_items_by_source_path(
        &self,
        source_path: &str,
    ) -> Result<Vec<MediaItem>, StorageError> {
        self.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload_json FROM media_items WHERE source_path = ?1 LIMIT 16",
            )?;
            let rows = stmt.query_map(params![source_path], |r| r.get::<_, String>(0))?;
            let mut items = Vec::new();
            for row in rows {
                items.push(serde_json::from_str(&row?)?);
            }
            Ok(items)
        })
    }

    pub fn list_media_items(
        &self,
        kind: Option<MediaKind>,
        limit: usize,
    ) -> Result<Vec<MediaItem>, StorageError> {
        self.with_read_conn(|conn| {
            let mut items = Vec::new();
            if let Some(k) = kind {
                let kind_str = serde_json::to_string(&k)?;
                let mut stmt = conn.prepare(
                    "SELECT payload_json FROM media_items WHERE kind = ?1 ORDER BY updated_at DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![kind_str, limit as i64], |r| r.get::<_, String>(0))?;
                for row in rows {
                    items.push(serde_json::from_str(&row?)?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT payload_json FROM media_items ORDER BY updated_at DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![limit as i64], |r| r.get::<_, String>(0))?;
                for row in rows {
                    items.push(serde_json::from_str(&row?)?);
                }
            }
            Ok(items)
        })
    }

    pub fn upsert_watch_progress(&self, progress: &WatchProgress) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO watch_progress(
                    media_id, position_ms, duration_ms, completed,
                    selected_audio_track, selected_subtitle_track, updated_at
                )
                VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
                ON CONFLICT(media_id) DO UPDATE SET
                    position_ms=excluded.position_ms,
                    duration_ms=excluded.duration_ms,
                    completed=excluded.completed,
                    selected_audio_track=excluded.selected_audio_track,
                    selected_subtitle_track=excluded.selected_subtitle_track,
                    updated_at=excluded.updated_at
                "#,
                params![
                    progress.media_id,
                    progress.position_ms as i64,
                    progress.duration_ms as i64,
                    if progress.completed { 1i64 } else { 0i64 },
                    progress.selected_audio_track,
                    progress.selected_subtitle_track,
                    progress.updated_at.to_rfc3339()
                ],
            )?;
            Ok(())
        })
    }

    /// Compatibility progress has only a media-level identity. Never infer a
    /// source/episode track selection from a position-only legacy write.
    /// SQLite preserves existing track columns atomically on conflict.
    pub fn upsert_legacy_watch_position(&self, progress: &WatchProgress) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO watch_progress(media_id, position_ms, duration_ms, completed,
                    selected_audio_track, selected_subtitle_track, updated_at)
                VALUES(?1, ?2, ?3, ?4, NULL, NULL, ?5)
                ON CONFLICT(media_id) DO UPDATE SET
                    position_ms=excluded.position_ms,
                    duration_ms=excluded.duration_ms,
                    completed=excluded.completed,
                    updated_at=excluded.updated_at
                "#,
                params![progress.media_id, progress.position_ms as i64, progress.duration_ms as i64,
                    if progress.completed { 1i64 } else { 0i64 }, progress.updated_at.to_rfc3339()],
            )?;
            Ok(())
        })
    }

    pub fn get_watch_progress(&self, media_id: &str) -> Result<Option<WatchProgress>, StorageError> {
        self.with_read_conn(|conn| {
            conn.query_row(
                r#"
                SELECT media_id, position_ms, duration_ms, completed,
                       selected_audio_track, selected_subtitle_track, updated_at
                FROM watch_progress WHERE media_id = ?1
                "#,
                params![media_id],
                |row| {
                    let updated_raw: String = row.get(6)?;
                    let updated_at = DateTime::parse_from_rfc3339(&updated_raw)
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now());
                    Ok(WatchProgress {
                        media_id: row.get(0)?,
                        position_ms: row.get::<_, i64>(1)?.max(0) as u64,
                        duration_ms: row.get::<_, i64>(2)?.max(0) as u64,
                        completed: row.get::<_, i64>(3)? != 0,
                        selected_audio_track: row.get(4)?,
                        selected_subtitle_track: row.get(5)?,
                        updated_at,
                    })
                },
            )
            .optional()
            .map_err(StorageError::from)
        })
    }

    /// Appends a local or remote oplog entry and applies HLC field-level LWW merge atomically.
    /// Returns `true` if this entry won LWW and updated the materialized field state.
    pub fn apply_oplog_entry(
        &self,
        entry: &OplogEntry,
        mark_synced: bool,
    ) -> Result<bool, StorageError> {
        let value_json = serde_json::to_string(&entry.value)?;
        self.with_conn(|conn| {
            let tx = conn.transaction()?;

            tx.execute(
                r#"
                INSERT OR IGNORE INTO oplog(
                    op_id, entity_type, entity_id, field, value_json,
                    hlc_physical_ms, hlc_logical, hlc_device_id, deleted, synced
                )
                VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                "#,
                params![
                    entry.op_id,
                    entry.entity_type,
                    entry.entity_id,
                    entry.field,
                    value_json,
                    entry.hlc.physical_ms as i64,
                    entry.hlc.logical as i64,
                    entry.hlc.device_id,
                    if entry.deleted { 1i64 } else { 0i64 },
                    if mark_synced { 1i64 } else { 0i64 },
                ],
            )?;

            let existing_hlc: Option<HlcTimestamp> = tx
                .query_row(
                    r#"
                    SELECT hlc_physical_ms, hlc_logical, hlc_device_id
                    FROM lww_state
                    WHERE entity_type = ?1 AND entity_id = ?2 AND field = ?3
                    "#,
                    params![entry.entity_type, entry.entity_id, entry.field],
                    |row| {
                        Ok(HlcTimestamp {
                            physical_ms: row.get::<_, i64>(0)?.max(0) as u64,
                            logical: row.get::<_, i64>(1)?.max(0) as u32,
                            device_id: row.get(2)?,
                        })
                    },
                )
                .optional()?;

            let should_apply = match existing_hlc {
                None => true,
                Some(prev) => entry.hlc > prev,
            };

            if should_apply {
                crate::episode_progress::apply_episode_oplog(&tx, entry)?;
                tx.execute(
                    r#"
                    INSERT INTO lww_state(
                        entity_type, entity_id, field, value_json,
                        hlc_physical_ms, hlc_logical, hlc_device_id, deleted
                    )
                    VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    ON CONFLICT(entity_type, entity_id, field) DO UPDATE SET
                        value_json=excluded.value_json,
                        hlc_physical_ms=excluded.hlc_physical_ms,
                        hlc_logical=excluded.hlc_logical,
                        hlc_device_id=excluded.hlc_device_id,
                        deleted=excluded.deleted
                    "#,
                    params![
                        entry.entity_type,
                        entry.entity_id,
                        entry.field,
                        value_json,
                        entry.hlc.physical_ms as i64,
                        entry.hlc.logical as i64,
                        entry.hlc.device_id,
                        if entry.deleted { 1i64 } else { 0i64 },
                    ],
                )?;
            }

            tx.commit()?;
            Ok(should_apply)
        })
    }

    pub fn pending_oplog_entries(&self) -> Result<Vec<OplogEntry>, StorageError> {
        self.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT op_id, entity_type, entity_id, field, value_json,
                       hlc_physical_ms, hlc_logical, hlc_device_id, deleted
                FROM oplog WHERE synced = 0 ORDER BY hlc_physical_ms ASC, hlc_logical ASC
                "#,
            )?;
            let rows = stmt.query_map([], |row| {
                let raw_val: String = row.get(4)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    raw_val,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (op_id, entity_type, entity_id, field, raw_val, phys, log, dev, del) = row?;
                out.push(OplogEntry {
                    op_id,
                    entity_type,
                    entity_id,
                    field,
                    value: serde_json::from_str(&raw_val)?,
                    hlc: HlcTimestamp {
                        physical_ms: phys.max(0) as u64,
                        logical: log.max(0) as u32,
                        device_id: dev,
                    },
                    deleted: del != 0,
                });
            }
            Ok(out)
        })
    }

    pub fn mark_oplog_synced(&self, op_ids: &[String]) -> Result<(), StorageError> {
        if op_ids.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in op_ids {
                tx.execute("UPDATE oplog SET synced = 1 WHERE op_id = ?1", params![id])?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn get_lww_field(
        &self,
        entity_type: &str,
        entity_id: &str,
        field: &str,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        self.with_read_conn(|conn| {
            let row: Option<(String, i64)> = conn
                .query_row(
                    "SELECT value_json, deleted FROM lww_state WHERE entity_type = ?1 AND entity_id = ?2 AND field = ?3",
                    params![entity_type, entity_id, field],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match row {
                Some((raw, del)) if del == 0 => Ok(Some(serde_json::from_str(&raw)?)),
                _ => Ok(None),
            }
        })
    }

    pub fn record_dismissed_hint(&self, hint_key: &str) -> Result<(), StorageError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO dismissed_hints(hint_key, dismissed_at) VALUES(?1, ?2)",
                params![hint_key, Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
    }

    pub fn list_dismissed_hints(&self) -> Result<Vec<String>, StorageError> {
        self.with_read_conn(|conn| {
            let mut stmt = conn.prepare("SELECT hint_key FROM dismissed_hints")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn set_setting(&self, key: &str, value: &serde_json::Value) -> Result<(), StorageError> {
        let raw = serde_json::to_string(value)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO kv_settings(key, value_json) VALUES(?1, ?2)",
                params![key, raw],
            )?;
            Ok(())
        })
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>, StorageError> {
        self.with_read_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value_json FROM kv_settings WHERE key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .optional()?;
            match raw {
                Some(s) => Ok(Some(serde_json::from_str(&s)?)),
                None => Ok(None),
            }
        })
    }
}

#[cfg(test)]
mod perf_baseline_tests {
    use super::*;
    use core_domain::{MediaItem, MediaKind};
    use std::time::Instant;

    #[test]
    fn perf03_benchmark_source_path_lookup() {
        let db = LocalDatabase::open_in_memory().unwrap();
        let target_path = r"D:\Media\Movies\item_1999.mkv";
        for i in 0..2000usize {
            let item = MediaItem {
                id: format!("local:item:{i}"),
                kind: MediaKind::Movie,
                title: format!("Movie Title {i}"),
                original_title: None,
                year: Some(2025),
                overview: Some("benchmark overview text".into()),
                genres: vec!["Action".into(), "Sci-Fi".into()],
                rating: Some(8.5),
                external_ids: Default::default(),
                artwork: Default::default(),
                season_number: None,
                episode_number: None,
                runtime_sec: Some(7200),
                source_id: "local:main".into(),
                source_path: format!(r"D:\Media\Movies\item_{i}.mkv"),
                updated_at: Utc::now(),
            };
            db.upsert_media_item(&item).unwrap();
        }
        let t0 = Instant::now();
        let mut hits = 0usize;
        for _ in 0..30 {
            let found = db
                .find_media_items_by_source_path(target_path)
                .unwrap()
                .into_iter()
                .find(|m| m.source_path == target_path);
            if found.is_some() {
                hits += 1;
            }
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(hits, 30);
        println!(
            "PERF03_AFTER: 30 lookups over 2000 rows via find_media_items_by_source_path (indexed) = {elapsed_ms:.2} ms ({:.3} ms/lookup, 30 rows deserialized)",
            elapsed_ms / 30.0
        );
    }
}
