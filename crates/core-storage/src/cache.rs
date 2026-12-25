//! WebP + BlurHash content-addressed cache with strict LRU quota enforcement.
//! Default quota is 500 MB (adjustable by user) to strictly control disk footprint.

use crate::db::LocalDatabase;
use crate::StorageError;
use chrono::Utc;
use image::imageops::FilterType;
use image::ImageFormat;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

pub const DEFAULT_CACHE_QUOTA_BYTES: u64 = 500 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedAsset {
    pub cache_key: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub blurhash: Option<String>,
    pub accent_hex: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CacheUsageReport {
    pub total_bytes: u64,
    pub quota_bytes: u64,
    pub entry_count: usize,
    pub by_category_bytes: BTreeMap<String, u64>,
}

pub struct LruCacheManager {
    root_dir: PathBuf,
    db: LocalDatabase,
    quota_bytes: u64,
}

impl LruCacheManager {
    pub fn new(
        root_dir: impl AsRef<Path>,
        db: LocalDatabase,
        quota_bytes: u64,
    ) -> Result<Self, StorageError> {
        std::fs::create_dir_all(root_dir.as_ref())?;
        Ok(Self {
            root_dir: root_dir.as_ref().to_path_buf(),
            db,
            quota_bytes: quota_bytes.max(1024 * 1024),
        })
    }

    pub fn set_quota_bytes(&mut self, quota_bytes: u64) -> Result<u64, StorageError> {
        self.quota_bytes = quota_bytes.max(1024 * 1024);
        self.enforce_quota()
    }

    /// Transcodes any raw image (JPEG/PNG/WebP) into a bounded WebP file, computes a tiny
    /// BlurHash placeholder and muted Cinema accent color, stores it content-addressed, and
    /// enforces the LRU byte quota.
    pub fn store_artwork_webp(
        &self,
        cache_key: &str,
        category: &str,
        raw_bytes: &[u8],
        max_width: u32,
        max_height: u32,
    ) -> Result<CachedAsset, StorageError> {
        let img = image::load_from_memory(raw_bytes)
            .map_err(|e| StorageError::Image(e.to_string()))?;

        let resized = if img.width() > max_width || img.height() > max_height {
            img.resize(max_width, max_height, FilterType::Triangle)
        } else {
            img
        };

        // Compute tiny BlurHash (4x3 components) on a 32px thumbnail for instant zero-flicker placeholders.
        let thumb = resized.resize_exact(32, 24, FilterType::Triangle).to_rgba8();
        let blurhash_str = blurhash::encode(4, 3, 32, 24, thumb.as_raw()).ok();
        let accent_hex = Some(extract_muted_cinema_accent(&thumb));

        // Encode pure-Rust WebP to shrink artwork cache dramatically.
        let mut webp_buf = Cursor::new(Vec::new());
        resized
            .write_to(&mut webp_buf, ImageFormat::WebP)
            .map_err(|e| StorageError::Image(e.to_string()))?;
        let encoded = webp_buf.into_inner();

        let digest = hex::encode(Sha256::digest(&encoded));
        let shard = &digest[..2];
        let rel_path = format!("{category}/{shard}/{digest}.webp");
        let abs_path = self.root_dir.join(&rel_path);
        if let Some(parent) = abs_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&abs_path, &encoded)?;

        let size_bytes = encoded.len() as u64;
        let now_ms = Utc::now().timestamp_millis().max(0);

        self.db.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO cache_entries(cache_key, category, rel_path, size_bytes, blurhash, accent_hex, last_accessed_ms)
                VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
                ON CONFLICT(cache_key) DO UPDATE SET
                    category=excluded.category,
                    rel_path=excluded.rel_path,
                    size_bytes=excluded.size_bytes,
                    blurhash=excluded.blurhash,
                    accent_hex=excluded.accent_hex,
                    last_accessed_ms=excluded.last_accessed_ms
                "#,
                params![
                    cache_key,
                    category,
                    rel_path,
                    size_bytes as i64,
                    blurhash_str,
                    accent_hex,
                    now_ms,
                ],
            )?;
            Ok(())
        })?;

        self.enforce_quota()?;

        Ok(CachedAsset {
            cache_key: cache_key.to_string(),
            path: abs_path,
            size_bytes,
            blurhash: blurhash_str,
            accent_hex,
        })
    }

    /// Stores arbitrary non-image cache payloads (subtitles, danmaku XML/JSON) under the same LRU quota.
    pub fn store_blob(
        &self,
        cache_key: &str,
        category: &str,
        ext: &str,
        bytes: &[u8],
    ) -> Result<CachedAsset, StorageError> {
        let digest = hex::encode(Sha256::digest(bytes));
        let shard = &digest[..2];
        let safe_ext: String = ext
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect();
        let rel_path = format!("{category}/{shard}/{digest}.{safe_ext}");
        let abs_path = self.root_dir.join(&rel_path);
        if let Some(parent) = abs_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&abs_path, bytes)?;

        let size_bytes = bytes.len() as u64;
        let now_ms = Utc::now().timestamp_millis().max(0);
        self.db.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO cache_entries(cache_key, category, rel_path, size_bytes, blurhash, accent_hex, last_accessed_ms)
                VALUES(?1, ?2, ?3, ?4, NULL, NULL, ?5)
                ON CONFLICT(cache_key) DO UPDATE SET
                    category=excluded.category,
                    rel_path=excluded.rel_path,
                    size_bytes=excluded.size_bytes,
                    last_accessed_ms=excluded.last_accessed_ms
                "#,
                params![cache_key, category, rel_path, size_bytes as i64, now_ms],
            )?;
            Ok(())
        })?;

        self.enforce_quota()?;

        Ok(CachedAsset {
            cache_key: cache_key.to_string(),
            path: abs_path,
            size_bytes,
            blurhash: None,
            accent_hex: None,
        })
    }

    /// Fetches a cached entry and refreshes its LRU timestamp.
    pub fn get(&self, cache_key: &str) -> Result<Option<CachedAsset>, StorageError> {
        let now_ms = Utc::now().timestamp_millis().max(0);
        let row = self.db.with_conn(|conn| {
            let found: Option<(String, i64, Option<String>, Option<String>)> = conn
                .query_row(
                    "SELECT rel_path, size_bytes, blurhash, accent_hex FROM cache_entries WHERE cache_key = ?1",
                    params![cache_key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            if found.is_some() {
                conn.execute(
                    "UPDATE cache_entries SET last_accessed_ms = ?2 WHERE cache_key = ?1",
                    params![cache_key, now_ms],
                )?;
            }
            Ok(found)
        })?;

        let Some((rel_path, size_bytes, blurhash, accent_hex)) = row else {
            return Ok(None);
        };
        let abs_path = self.root_dir.join(&rel_path);
        if !abs_path.exists() {
            let _ = self.db.with_conn(|conn| {
                conn.execute("DELETE FROM cache_entries WHERE cache_key = ?1", params![cache_key])?;
                Ok(())
            });
            return Ok(None);
        }

        Ok(Some(CachedAsset {
            cache_key: cache_key.to_string(),
            path: abs_path,
            size_bytes: size_bytes.max(0) as u64,
            blurhash,
            accent_hex,
        }))
    }

    /// Evicts oldest-accessed entries until total cache footprint fits within `quota_bytes`.
    /// Returns bytes freed.
    pub fn enforce_quota(&self) -> Result<u64, StorageError> {
        let mut freed: u64 = 0;
        let to_evict: Vec<(String, String, u64)> = self.db.with_conn(|conn| {
            let total: i64 = conn.query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM cache_entries",
                [],
                |r| r.get(0),
            )?;
            let mut current = total.max(0) as u64;
            if current <= self.quota_bytes {
                return Ok(Vec::new());
            }

            let mut stmt = conn.prepare(
                "SELECT cache_key, rel_path, size_bytes FROM cache_entries ORDER BY last_accessed_ms ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?.max(0) as u64,
                ))
            })?;

            let mut candidates = Vec::new();
            for row in rows {
                let item = row?;
                if current <= self.quota_bytes {
                    break;
                }
                current = current.saturating_sub(item.2);
                candidates.push(item);
            }
            Ok(candidates)
        })?;

        if to_evict.is_empty() {
            return Ok(0);
        }

        // Delete DB records and remove unreferenced content-addressed blobs on disk.
        self.db.with_conn(|conn| {
            for (key, rel_path, sz) in &to_evict {
                conn.execute("DELETE FROM cache_entries WHERE cache_key = ?1", params![key])?;
                let remaining_refs: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM cache_entries WHERE rel_path = ?1",
                    params![rel_path],
                    |r| r.get(0),
                )?;
                if remaining_refs == 0 {
                    let abs = self.root_dir.join(rel_path);
                    let _ = std::fs::remove_file(abs);
                }
                freed = freed.saturating_add(*sz);
            }
            Ok(())
        })?;

        Ok(freed)
    }

    pub fn usage_report(&self) -> Result<CacheUsageReport, StorageError> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT category, COUNT(*), COALESCE(SUM(size_bytes), 0) FROM cache_entries GROUP BY category",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                    r.get::<_, i64>(2)?.max(0) as u64,
                ))
            })?;
            let mut report = CacheUsageReport {
                quota_bytes: self.quota_bytes,
                ..CacheUsageReport::default()
            };
            for row in rows {
                let (cat, count, bytes) = row?;
                report.entry_count += count;
                report.total_bytes += bytes;
                report.by_category_bytes.insert(cat, bytes);
            }
            Ok(report)
        })
    }

    pub fn clear_category(&self, category: Option<&str>) -> Result<u64, StorageError> {
        let targets: Vec<(String, String, u64)> = self.db.with_conn(|conn| {
            let mut out = Vec::new();
            if let Some(cat) = category {
                let mut stmt = conn.prepare(
                    "SELECT cache_key, rel_path, size_bytes FROM cache_entries WHERE category = ?1",
                )?;
                let rows = stmt.query_map(params![cat], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?.max(0) as u64,
                    ))
                })?;
                for r in rows {
                    out.push(r?);
                }
            } else {
                let mut stmt =
                    conn.prepare("SELECT cache_key, rel_path, size_bytes FROM cache_entries")?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?.max(0) as u64,
                    ))
                })?;
                for r in rows {
                    out.push(r?);
                }
            }
            Ok(out)
        })?;

        let mut freed = 0u64;
        self.db.with_conn(|conn| {
            for (key, rel_path, sz) in &targets {
                conn.execute("DELETE FROM cache_entries WHERE cache_key = ?1", params![key])?;
                let refs: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM cache_entries WHERE rel_path = ?1",
                    params![rel_path],
                    |r| r.get(0),
                )?;
                if refs == 0 {
                    let _ = std::fs::remove_file(self.root_dir.join(rel_path));
                }
                freed = freed.saturating_add(*sz);
            }
            Ok(())
        })?;
        Ok(freed)
    }
}

/// Extracts a restrained, low-saturation accent color (saturation <= 35%) suited for
/// Netflix × Apple TV dark cinema aesthetics without neon bleed.
fn extract_muted_cinema_accent(thumb: &image::RgbaImage) -> String {
    let mut r_acc: u64 = 0;
    let mut g_acc: u64 = 0;
    let mut b_acc: u64 = 0;
    let mut count: u64 = 0;

    for (_, _, px) in thumb.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        if a < 128 {
            continue;
        }
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        if max_c < 25 || min_c > 235 {
            continue;
        }
        r_acc += u64::from(r);
        g_acc += u64::from(g);
        b_acc += u64::from(b);
        count += 1;
    }

    if count == 0 {
        return "#3A3F4B".to_string();
    }

    let r = (r_acc / count) as f32;
    let g = (g_acc / count) as f32;
    let b = (b_acc / count) as f32;

    // Desaturate gently toward neutral luminance so accent never looks loud on dark surfaces.
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let mix = 0.35;
    let mr = (luma + (r - luma) * mix).clamp(32.0, 180.0) as u8;
    let mg = (luma + (g - luma) * mix).clamp(32.0, 180.0) as u8;
    let mb = (luma + (b - luma) * mix).clamp(32.0, 180.0) as u8;
    format!("#{mr:02X}{mg:02X}{mb:02X}")
}
