//! Offline-first storage, conflict-free HLC oplog sync, and bounded WebP/LRU cache.

pub mod cache;
pub mod db;
pub mod episode_progress;
pub mod migration_core;
pub mod migration_store;
#[cfg(test)] mod migration_store_tests;
pub mod sync;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("HTTP sync error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Image processing error: {0}")]
    Image(String),
    #[error("Sync error: {0}")]
    Sync(String),
    #[error("Database mutex poisoned")]
    LockPoisoned,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::LruCacheManager;
    use crate::db::LocalDatabase;
    use crate::sync::{
        compress_snapshot, decode_oplog_jsonl, decompress_snapshot, encode_oplog_jsonl,
        run_sync_cycle, CompanionWithFallbackSync, SyncBackend,
    };
    use async_trait::async_trait;
    use core_domain::{HlcTimestamp, OplogEntry};
    use image::{ImageFormat, Rgba, RgbaImage};
    use serde_json::json;
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    #[derive(Default, Clone)]
    struct MemorySyncBackend {
        pushed: Arc<Mutex<Vec<(String, String)>>>,
        remote: Arc<Mutex<Vec<OplogEntry>>>,
    }

    #[async_trait]
    impl SyncBackend for MemorySyncBackend {
        fn name(&self) -> &str {
            "memory_mock"
        }
        async fn health_check(&self) -> bool {
            true
        }
        async fn push_device_oplog(
            &self,
            device_id: &str,
            _batch_id: &str,
            jsonl: &str,
        ) -> Result<(), StorageError> {
            self.pushed
                .lock()
                .unwrap()
                .push((device_id.to_string(), jsonl.to_string()));
            Ok(())
        }
        async fn pull_remote_oplogs(
            &self,
            _local_device_id: &str,
        ) -> Result<Vec<OplogEntry>, StorageError> {
            Ok(self.remote.lock().unwrap().clone())
        }
    }

    #[tokio::test]
    async fn hlc_oplog_merges_two_devices_without_overwriting_unrelated_fields() {
        let db = LocalDatabase::open_in_memory().unwrap();
        let win_op = OplogEntry {
            op_id: "op-win-1".into(),
            entity_type: "media".into(),
            entity_id: "tmdb:100".into(),
            field: "position_ms".into(),
            value: json!(125_000),
            hlc: HlcTimestamp {
                physical_ms: 1_000,
                logical: 0,
                device_id: "win-1".into(),
            },
            deleted: false,
        };
        assert!(db.apply_oplog_entry(&win_op, false).unwrap());

        // Remote iOS updates a different field concurrently, plus an older stale position.
        let ios_fav = OplogEntry {
            op_id: "op-ios-1".into(),
            entity_type: "media".into(),
            entity_id: "tmdb:100".into(),
            field: "favorite".into(),
            value: json!(true),
            hlc: HlcTimestamp {
                physical_ms: 950,
                logical: 0,
                device_id: "ios-1".into(),
            },
            deleted: false,
        };
        let ios_stale_pos = OplogEntry {
            op_id: "op-ios-2".into(),
            entity_type: "media".into(),
            entity_id: "tmdb:100".into(),
            field: "position_ms".into(),
            value: json!(30_000),
            hlc: HlcTimestamp {
                physical_ms: 900,
                logical: 0,
                device_id: "ios-1".into(),
            },
            deleted: false,
        };

        let mock = MemorySyncBackend::default();
        *mock.remote.lock().unwrap() = vec![ios_fav, ios_stale_pos];

        // Wrap inside CompanionWithFallback pointing to an unreachable port -> must gracefully fall back!
        let backend = CompanionWithFallbackSync::new(
            Some("http://127.0.0.1:9".into()),
            None,
            Box::new(mock.clone()),
        )
        .unwrap();

        let report = run_sync_cycle(&db, &backend, "win-1").await.unwrap();
        assert_eq!(report.pushed_ops, 1);
        assert_eq!(report.pulled_ops, 2);
        assert_eq!(report.applied_lww_updates, 1);

        // Windows newer progress survived AND iOS favorite merged cleanly.
        assert_eq!(
            db.get_lww_field("media", "tmdb:100", "position_ms").unwrap(),
            Some(json!(125_000))
        );
        assert_eq!(
            db.get_lww_field("media", "tmdb:100", "favorite").unwrap(),
            Some(json!(true))
        );

        let encoded = encode_oplog_jsonl(&[win_op.clone()]).unwrap();
        assert_eq!(decode_oplog_jsonl(&encoded).unwrap(), vec![win_op]);
        let snap = compress_snapshot(&json!({"v": 1})).unwrap();
        let restored: serde_json::Value = decompress_snapshot(&snap).unwrap();
        assert_eq!(restored["v"], json!(1));
    }

    #[test]
    fn webp_blurhash_and_lru_quota_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let db = LocalDatabase::open(dir.path().join("cinema.db")).unwrap();
        let cache = LruCacheManager::new(dir.path().join("cache"), db, 1024 * 1024).unwrap();

        // Synthesize a PNG poster in memory and store as WebP + BlurHash.
        let mut img = RgbaImage::new(120, 180);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = Rgba([(x % 200) as u8, (y % 180) as u8, 120, 255]);
        }
        let mut png_bytes = Cursor::new(Vec::new());
        img.write_to(&mut png_bytes, ImageFormat::Png).unwrap();

        let asset = cache
            .store_artwork_webp("poster:demo", "posters", &png_bytes.into_inner(), 300, 450)
            .unwrap();
        assert!(asset.path.exists());
        assert!(asset.blurhash.is_some());
        assert!(asset.accent_hex.as_deref().unwrap().starts_with('#'));

        // Verify LRU eviction trims oldest entries once quota (1MB minimum) is exceeded.
        let big_blob = vec![0xABu8; 600 * 1024];
        cache.store_blob("sub:1", "subtitles", "ass", &big_blob).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let big_blob2 = vec![0xCDu8; 600 * 1024];
        cache.store_blob("sub:2", "subtitles", "ass", &big_blob2).unwrap();

        let report = cache.usage_report().unwrap();
        assert!(report.total_bytes <= 1024 * 1024);
        assert!(cache.get("sub:2").unwrap().is_some());
    }
}
