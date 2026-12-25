//! Conflict-free incremental sync via per-device append-only JSONL oplogs on WebDAV,
//! with a clean SyncBackend abstraction ready for an optional NAS Rust Companion Docker service.

use crate::db::LocalDatabase;
use crate::StorageError;
use async_trait::async_trait;
use core_domain::OplogEntry;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub backend_used: String,
    pub pushed_ops: usize,
    pub pulled_ops: usize,
    pub applied_lww_updates: usize,
}

/// Abstract sync transport so WebDAV oplog sync and optional NAS Companion service share one contract.
#[async_trait]
pub trait SyncBackend: Send + Sync {
    fn name(&self) -> &str;
    async fn health_check(&self) -> bool;
    async fn push_device_oplog(
        &self,
        device_id: &str,
        batch_id: &str,
        jsonl: &str,
    ) -> Result<(), StorageError>;
    async fn pull_remote_oplogs(&self, local_device_id: &str) -> Result<Vec<OplogEntry>, StorageError>;
}

/// Serializes oplog entries into append-only JSON Lines.
pub fn encode_oplog_jsonl(entries: &[OplogEntry]) -> Result<String, StorageError> {
    let mut out = String::new();
    for entry in entries {
        out.push_str(&serde_json::to_string(entry)?);
        out.push('\n');
    }
    Ok(out)
}

/// Parses JSON Lines oplog payloads, skipping empty lines gracefully.
pub fn decode_oplog_jsonl(jsonl: &str) -> Result<Vec<OplogEntry>, StorageError> {
    let mut out = Vec::new();
    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push(serde_json::from_str::<OplogEntry>(trimmed)?);
    }
    Ok(out)
}

/// Compacts a snapshot into gzipped JSON to minimize remote WebDAV storage usage.
pub fn compress_snapshot<T: Serialize>(snapshot: &T) -> Result<Vec<u8>, StorageError> {
    let raw = serde_json::to_vec(snapshot)?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&raw)?;
    Ok(enc.finish()?)
}

pub fn decompress_snapshot<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, StorageError> {
    let mut dec = GzDecoder::new(bytes);
    let mut raw = Vec::new();
    dec.read_to_end(&mut raw)?;
    Ok(serde_json::from_slice(&raw)?)
}

/// Standard WebDAV incremental sync backend writing isolated per-device oplog shards.
pub struct WebDavSyncBackend {
    client: Client,
    base_url: String,
    username: Option<String>,
    password: Option<String>,
    known_peer_devices: Vec<String>,
}

impl WebDavSyncBackend {
    pub fn new(
        base_url: impl Into<String>,
        username: Option<String>,
        password: Option<String>,
        known_peer_devices: Vec<String>,
    ) -> Result<Self, StorageError> {
        let client = Client::builder().timeout(Duration::from_secs(20)).build()?;
        Ok(Self {
            client,
            base_url: base_url.into().trim_end_matches('/').to_string(),
            username,
            password,
            known_peer_devices,
        })
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match (&self.username, &self.password) {
            (Some(u), p) => req.basic_auth(u, p.as_deref()),
            _ => req,
        }
    }

    async fn ensure_dir(&self, rel: &str) -> Result<(), StorageError> {
        let url = format!("{}/{}", self.base_url, rel.trim_matches('/'));
        let mkcol = Method::from_bytes(b"MKCOL").expect("valid WebDAV method");
        let resp = self.apply_auth(self.client.request(mkcol, &url)).send().await?;
        // 201 Created, 405 Already Exists, 301/200 are all acceptable for idempotent MKCOL.
        if resp.status().is_success() || resp.status() == StatusCode::METHOD_NOT_ALLOWED {
            Ok(())
        } else {
            Err(StorageError::Sync(format!(
                "WebDAV MKCOL {url} failed with {}",
                resp.status()
            )))
        }
    }
}

#[async_trait]
impl SyncBackend for WebDavSyncBackend {
    fn name(&self) -> &str {
        "webdav_oplog"
    }

    async fn health_check(&self) -> bool {
        let req = self.apply_auth(self.client.request(Method::OPTIONS, &self.base_url));
        req.send().await.is_ok_and(|r| r.status().is_success())
    }

    async fn push_device_oplog(
        &self,
        device_id: &str,
        batch_id: &str,
        jsonl: &str,
    ) -> Result<(), StorageError> {
        self.ensure_dir("devices").await?;
        self.ensure_dir(&format!("devices/{device_id}")).await?;

        let url = format!("{}/devices/{device_id}/oplog-{batch_id}.jsonl", self.base_url);
        let resp = self
            .apply_auth(
                self.client
                    .put(&url)
                    .header("Content-Type", "application/x-ndjson; charset=utf-8")
                    .body(jsonl.to_string()),
            )
            .send()
            .await?;

        if resp.status().is_success() {
            Ok(())
        } else {
            Err(StorageError::Sync(format!(
                "WebDAV PUT {url} failed with {}",
                resp.status()
            )))
        }
    }

    async fn pull_remote_oplogs(&self, local_device_id: &str) -> Result<Vec<OplogEntry>, StorageError> {
        let mut all = Vec::new();
        for peer in &self.known_peer_devices {
            if peer == local_device_id {
                continue;
            }
            let url = format!("{}/devices/{peer}/latest.jsonl", self.base_url);
            let resp = self.apply_auth(self.client.get(&url)).send().await;
            if let Ok(r) = resp {
                if r.status().is_success() {
                    if let Ok(text) = r.text().await {
                        if let Ok(mut parsed) = decode_oplog_jsonl(&text) {
                            all.append(&mut parsed);
                        }
                    }
                }
            }
        }
        Ok(all)
    }
}

/// Optional NAS Rust Companion Docker backend; automatically falls back to WebDAV when unreachable.
pub struct CompanionWithFallbackSync {
    companion_url: Option<String>,
    companion_token: Option<String>,
    client: Client,
    fallback: Box<dyn SyncBackend>,
}

impl CompanionWithFallbackSync {
    pub fn new(
        companion_url: Option<String>,
        companion_token: Option<String>,
        fallback: Box<dyn SyncBackend>,
    ) -> Result<Self, StorageError> {
        let client = Client::builder().timeout(Duration::from_secs(5)).build()?;
        Ok(Self {
            companion_url: companion_url.map(|u| u.trim_end_matches('/').to_string()),
            companion_token,
            client,
            fallback,
        })
    }

    async fn companion_available(&self) -> bool {
        let Some(url) = &self.companion_url else {
            return false;
        };
        let mut req = self.client.get(format!("{url}/api/v1/health"));
        if let Some(tok) = &self.companion_token {
            req = req.bearer_auth(tok);
        }
        req.send().await.is_ok_and(|r| r.status().is_success())
    }
}

#[async_trait]
impl SyncBackend for CompanionWithFallbackSync {
    fn name(&self) -> &str {
        if self.companion_url.is_some() {
            "companion_with_webdav_fallback"
        } else {
            self.fallback.name()
        }
    }

    async fn health_check(&self) -> bool {
        self.companion_available().await || self.fallback.health_check().await
    }

    async fn push_device_oplog(
        &self,
        device_id: &str,
        batch_id: &str,
        jsonl: &str,
    ) -> Result<(), StorageError> {
        if self.companion_available().await {
            if let Some(url) = &self.companion_url {
                let mut req = self
                    .client
                    .post(format!("{url}/api/v1/sync/oplog/{device_id}/{batch_id}"))
                    .header("Content-Type", "application/x-ndjson")
                    .body(jsonl.to_string());
                if let Some(tok) = &self.companion_token {
                    req = req.bearer_auth(tok);
                }
                if let Ok(r) = req.send().await {
                    if r.status().is_success() {
                        return Ok(());
                    }
                }
            }
        }
        self.fallback.push_device_oplog(device_id, batch_id, jsonl).await
    }

    async fn pull_remote_oplogs(&self, local_device_id: &str) -> Result<Vec<OplogEntry>, StorageError> {
        if self.companion_available().await {
            if let Some(url) = &self.companion_url {
                let mut req = self
                    .client
                    .get(format!("{url}/api/v1/sync/oplog?exclude_device={local_device_id}"));
                if let Some(tok) = &self.companion_token {
                    req = req.bearer_auth(tok);
                }
                if let Ok(r) = req.send().await {
                    if r.status().is_success() {
                        if let Ok(entries) = r.json::<Vec<OplogEntry>>().await {
                            return Ok(entries);
                        }
                    }
                }
            }
        }
        self.fallback.pull_remote_oplogs(local_device_id).await
    }
}

/// Runs one full push + pull conflict-free HLC oplog synchronization cycle.
pub async fn run_sync_cycle(
    db: &LocalDatabase,
    backend: &dyn SyncBackend,
    local_device_id: &str,
) -> Result<SyncReport, StorageError> {
    let pending = db.pending_oplog_entries()?;
    let pushed_ops = pending.len();

    if !pending.is_empty() {
        let jsonl = encode_oplog_jsonl(&pending)?;
        let batch_id = uuid::Uuid::new_v4().simple().to_string();
        backend
            .push_device_oplog(local_device_id, &batch_id, &jsonl)
            .await?;
        let ids: Vec<String> = pending.iter().map(|op| op.op_id.clone()).collect();
        db.mark_oplog_synced(&ids)?;
    }

    let remote_ops = backend.pull_remote_oplogs(local_device_id).await?;
    let pulled_ops = remote_ops.len();
    let mut applied_lww_updates = 0;

    for op in &remote_ops {
        if db.apply_oplog_entry(op, true)? {
            applied_lww_updates += 1;
        }
    }

    Ok(SyncReport {
        backend_used: backend.name().to_string(),
        pushed_ops,
        pulled_ops,
        applied_lww_updates,
    })
}
