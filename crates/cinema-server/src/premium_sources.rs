//! Biro Unified 4K Zero-Watermark Multi-Channel Hub Engine:
//! - Route A: PanSou (盘搜) API + Quark/UC/115/Aliyun/OpenList Temporary Transfer & Auto-Clean Direct 4K Links
//! - Route B: Stremio Addon 4K Stream Aggregator + Local `rqbit` HTTP Range Magnet Streaming Bridge (PC)
//! - Route C: Emby / Jellyfin Media Server Hub (Health Probe, Search & Original 4K Direct Stream)
//! - Route 4: MoonTV / LibreTV / TVBox / `tv-resources` JSON Subscription Importer & Watermark Source Weighting

use crate::catalog::{WebMediaCard, WebPlayableStream};
use crate::vod::VodSourceConfig;
use core_domain::{DynamicRange, MediaKind};
use core_metadata::parser::parse_media_filename;
use core_sources::stremio::StremioAddonClient;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
/// Quark / UC PC desktop client UA — required by `drive-pc.quark.cn/file/download` to avoid HTTP 400 code=23018 (100MB web size limit)!
const QUARK_PC_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudDriveAccount {
    pub id: String,
    /// `"quark" | "uc" | "115" | "aliyun" | "openlist"`
    pub provider: String,
    pub label: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Cookie (Quark/UC/115) or Refresh Token (Aliyun) or OpenList Bearer Token.
    #[serde(default)]
    pub credential: String,
    /// Optional base URL (used for OpenList / AList mounts).
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_checked_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanSouHubConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Primary PanSou HTTP server base URL (e.g. `http://127.0.0.1:8888` or `https://so.252035.xyz`).
    #[serde(default)]
    pub api_url: String,
    /// Optional backup PanSou node URLs for automatic failover when primary is slow/throttled.
    #[serde(default)]
    pub backup_api_urls: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_clean_temp: bool,
    #[serde(default = "default_temp_dir_name")]
    pub temp_folder_name: String,
    #[serde(default)]
    pub drives: Vec<CloudDriveAccount>,
}

impl Default for PanSouHubConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_url: String::new(),
            backup_api_urls: Vec::new(),
            auto_clean_temp: true,
            temp_folder_name: default_temp_dir_name(),
            drives: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CloudFileOverride {
    pub file_id: Option<String>,
    pub file_token: Option<String>,
    pub parent_dir_fid: Option<String>,
    pub file_name: Option<String>,
    pub client_mode: Option<String>, // "desktop" | "mobile" | "web"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudShareFileItem {
    pub fid: String,
    #[serde(default)]
    pub fid_token: String,
    pub parent_dir_fid: String,
    pub folder: String,
    pub name: String,
    pub size: u64,
    pub episode_guess: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedStremioAddon {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    pub manifest_url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub has_debrid_hint: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StremioMagnetConfig {
    #[serde(default)]
    pub addons: Vec<SavedStremioAddon>,
    #[serde(default)]
    pub rqbit_enabled: bool,
    #[serde(default = "default_rqbit_url")]
    pub rqbit_url: String,
    /// Strictly OFF by default so mobile devices rely on HTTP/Debrid instead of heavy P2P seeding.
    #[serde(default)]
    pub allow_mobile_p2p: bool,
    #[serde(default = "default_true")]
    pub auto_delete_on_stop: bool,
}

impl Default for StremioMagnetConfig {
    fn default() -> Self {
        Self {
            addons: Vec::new(),
            rqbit_enabled: false,
            rqbit_url: default_rqbit_url(),
            allow_mobile_p2p: false,
            auto_delete_on_stop: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbyServerProfile {
    pub id: String,
    pub name: String,
    /// `"emby"` or `"jellyfin"`
    pub flavor: String,
    pub base_url: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub api_token: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub server_version: String,
    #[serde(default)]
    pub last_latency_ms: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubConfig {
    /// `"4k_first"` | `"emby_first"` | `"free_fast"`
    #[serde(default = "default_priority_policy")]
    pub priority_policy: String,
    #[serde(default)]
    pub pansou: PanSouHubConfig,
    #[serde(default)]
    pub stremio_magnet: StremioMagnetConfig,
    #[serde(default)]
    pub emby_servers: Vec<EmbyServerProfile>,
    /// VOD source IDs explicitly marked as watermark-heavy / downranked by the user.
    #[serde(default)]
    pub watermark_demoted_vods: Vec<String>,
}

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            priority_policy: default_priority_policy(),
            pansou: PanSouHubConfig::default(),
            stremio_magnet: StremioMagnetConfig::default(),
            emby_servers: Vec::new(),
            watermark_demoted_vods: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempTransferRecord {
    pub id: String,
    pub provider: String,
    pub drive_id: String,
    pub file_id: String,
    pub title: String,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanSouHit {
    pub provider: String,
    pub title: String,
    pub share_url: String,
    pub passcode: String,
    pub quality_tag: String,
    pub quality_score: i32,
    pub source_note: String,
    pub can_direct_play: bool,
    #[serde(default)]
    pub verified_alive: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PanSouSearchResult {
    pub hits: Vec<PanSouHit>,
    pub total_before_filter: usize,
    pub filtered_dead_count: usize,
    pub auto_filtered: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PremiumStreamItem {
    pub channel: String, // "emby" | "pansou" | "stremio" | "magnet"
    pub label: String,
    pub quality: String,
    pub url: String,
    pub playable_immediately: bool,
    pub share_url: Option<String>,
    pub passcode: Option<String>,
    pub provider: Option<String>,
    pub magnet: Option<String>,
    pub score: i32,
}

fn default_true() -> bool {
    true
}

fn default_temp_dir_name() -> String {
    "BiroTempCache".to_string()
}

fn default_rqbit_url() -> String {
    "http://127.0.0.1:3030".to_string()
}

fn default_priority_policy() -> String {
    "4k_first".to_string()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn mask_secret(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().rev().take(4).copied().collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}••••{tail}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrapedMediaMeta {
    pub title: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub rating: Option<f32>,
    pub year: Option<String>,
    pub genres: Vec<String>,
    pub overview: String,
    pub kind: String,
    pub imdb_id: Option<String>,
}

/// Input accepted by the universal media normalizer / auto-scraper for ANY source
/// (PanSou cloud share, Magnet/Stremio torrent, Emby/Jellyfin, WebDAV/AList, local file, or VOD).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResolveMediaInput {
    #[serde(default)]
    pub id: String,
    #[serde(default, alias = "title")]
    pub raw_title: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub share_title: String,
    #[serde(default)]
    pub source_kind: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub quality_hint: String,
    #[serde(default)]
    pub url: String,
}

/// Canonical scraped & reconstructed media card retaining ALL original source/quality/codec metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedMediaMeta {
    pub title: String,
    pub original_title: Option<String>,
    pub raw_name: String,
    pub kind: String,
    pub year: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub episode_label: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub rating: Option<f32>,
    pub genres: Vec<String>,
    pub overview: String,
    pub imdb_id: Option<String>,
    pub matched_card_id: Option<String>,
    pub source_label: String,
    pub quality_tag: String,
    pub spec_badges: Vec<String>,
}

/// Manages persistence and live queries for Biro's A+B+C 4K Zero-Watermark Hub.
pub struct PremiumHubManager {
    config_path: PathBuf,
    http: Client,
    config: RwLock<HubConfig>,
    temp_transfers: RwLock<Vec<TempTransferRecord>>,
    active_torrents: RwLock<Vec<(String, u64)>>, // (rqbit_url, torrent_id)
    pansou_cache: RwLock<HashMap<String, (Instant, PanSouSearchResult)>>,
    imdb_cache: RwLock<HashMap<String, (Instant, Option<String>)>>,
    meta_cache: RwLock<HashMap<String, (Instant, Option<ScrapedMediaMeta>)>>,
    share_files_cache: RwLock<HashMap<String, (Instant, Value)>>,
}

impl PremiumHubManager {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        let config_path = data_dir.join("biro_hub_config.json");
        let loaded = std::fs::read_to_string(&config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<HubConfig>(&raw).ok())
            .unwrap_or_default();
        let http = Client::builder()
            .timeout(Duration::from_secs(28))
            .pool_idle_timeout(Duration::from_secs(15))
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| Client::new());
        Arc::new(Self {
            config_path,
            http,
            config: RwLock::new(loaded),
            temp_transfers: RwLock::new(Vec::new()),
            active_torrents: RwLock::new(Vec::new()),
            pansou_cache: RwLock::new(HashMap::new()),
            imdb_cache: RwLock::new(HashMap::new()),
            meta_cache: RwLock::new(HashMap::new()),
            share_files_cache: RwLock::new(HashMap::new()),
        })
    }

    pub fn snapshot(&self) -> HubConfig {
        self.config
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Returns a UI-safe JSON snapshot with credentials masked (`has_credential` + `credential_masked`).
    pub fn ui_summary_json(&self) -> Value {
        let cfg = self.snapshot();
        let temp_count = self.temp_transfers.read().map(|v| v.len()).unwrap_or(0);
        let active_p2p = self.active_torrents.read().map(|v| v.len()).unwrap_or(0);

        let drives: Vec<Value> = cfg
            .pansou
            .drives
            .iter()
            .map(|d| {
                json!({
                    "id": d.id,
                    "provider": d.provider,
                    "label": d.label,
                    "enabled": d.enabled,
                    "has_credential": !d.credential.trim().is_empty(),
                    "credential_masked": mask_secret(&d.credential),
                    "endpoint_url": d.endpoint_url,
                    "status": if d.status.is_empty() {
                        if d.credential.trim().is_empty() { "未授权" } else { "已配置" }
                    } else { &d.status },
                    "last_checked_ms": d.last_checked_ms,
                })
            })
            .collect();

        let emby_servers: Vec<Value> = cfg
            .emby_servers
            .iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "name": s.name,
                    "flavor": s.flavor,
                    "base_url": s.base_url,
                    "user_id": s.user_id,
                    "enabled": s.enabled,
                    "has_token": !s.api_token.trim().is_empty(),
                    "token_masked": mask_secret(&s.api_token),
                    "status": if s.status.is_empty() { "未检测" } else { &s.status },
                    "server_version": s.server_version,
                    "last_latency_ms": s.last_latency_ms,
                })
            })
            .collect();

        json!({
            "priority_policy": cfg.priority_policy,
            "pansou": {
                "enabled": cfg.pansou.enabled,
                "api_url": cfg.pansou.api_url,
                "backup_api_urls": cfg.pansou.backup_api_urls,
                "auto_clean_temp": cfg.pansou.auto_clean_temp,
                "temp_folder_name": cfg.pansou.temp_folder_name,
                "drives": drives,
                "pending_temp_count": temp_count,
            },
            "stremio_magnet": {
                "addons": cfg.stremio_magnet.addons,
                "rqbit_enabled": cfg.stremio_magnet.rqbit_enabled,
                "rqbit_url": cfg.stremio_magnet.rqbit_url,
                "allow_mobile_p2p": cfg.stremio_magnet.allow_mobile_p2p,
                "auto_delete_on_stop": cfg.stremio_magnet.auto_delete_on_stop,
                "active_torrents": active_p2p,
            },
            "emby_servers": emby_servers,
            "watermark_demoted_vods": cfg.watermark_demoted_vods,
        })
    }

    fn persist_locked(&self, cfg: &HubConfig) -> Result<(), String> {
        if let Some(parent) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(cfg)
            .map_err(|e| format!("serialize hub config failed: {e}"))?;
        std::fs::write(&self.config_path, body)
            .map_err(|e| format!("write hub config failed: {e}"))
    }

    pub fn update_policy(&self, policy: &str) -> Result<HubConfig, String> {
        let norm = match policy {
            "emby_first" => "emby_first",
            "free_fast" => "free_fast",
            _ => "4k_first",
        };
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.priority_policy = norm.to_string();
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub fn save_pansou_settings(
        &self,
        enabled: bool,
        api_url: String,
        auto_clean_temp: bool,
        temp_folder_name: Option<String>,
    ) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.pansou.enabled = enabled;
        let parsed_urls = parse_pansou_node_urls(&api_url);
        if let Some((first, rest)) = parsed_urls.split_first() {
            guard.pansou.api_url = first.clone();
            guard.pansou.backup_api_urls = rest.to_vec();
        } else {
            guard.pansou.api_url = api_url.trim().trim_end_matches('/').to_string();
            guard.pansou.backup_api_urls.clear();
        }
        guard.pansou.auto_clean_temp = auto_clean_temp;
        if let Some(folder) = temp_folder_name {
            let clean = folder.trim();
            if !clean.is_empty() {
                guard.pansou.temp_folder_name = clean.to_string();
            }
        }
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub fn upsert_cloud_drive(&self, mut drive: CloudDriveAccount) -> Result<HubConfig, String> {
        drive.provider = drive.provider.trim().to_ascii_lowercase();
        if !matches!(
            drive.provider.as_str(),
            "quark"
                | "uc"
                | "baidu"
                | "aliyun"
                | "115"
                | "123"
                | "tianyi"
                | "xunlei"
                | "mobile"
                | "pikpak"
                | "openlist"
        ) {
            return Err(format!("不支持的网盘类型: {}", drive.provider));
        }
        if drive.id.trim().is_empty() {
            drive.id = format!("drive:{}:{}", drive.provider, now_ms() % 1_000_000);
        }
        if drive.label.trim().is_empty() {
            drive.label = match drive.provider.as_str() {
                "quark" => "夸克网盘".to_string(),
                "uc" => "UC 网盘".to_string(),
                "baidu" => "百度网盘".to_string(),
                "aliyun" => "阿里云盘".to_string(),
                "115" => "115 网盘".to_string(),
                "123" => "123 云盘".to_string(),
                "tianyi" => "天翼云盘".to_string(),
                "xunlei" => "迅雷云盘".to_string(),
                "mobile" => "移动云盘".to_string(),
                "pikpak" => "PikPak".to_string(),
                _ => "OpenList / AList".to_string(),
            };
        }
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        if let Some(existing) = guard.pansou.drives.iter_mut().find(|d| d.id == drive.id) {
            // Preserve existing credential if user left credential blank while editing label/toggle
            if drive.credential.trim().is_empty() {
                drive.credential = existing.credential.clone();
            }
            *existing = drive;
        } else {
            guard.pansou.drives.push(drive);
        }
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub fn remove_cloud_drive(&self, drive_id: &str) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.pansou.drives.retain(|d| d.id != drive_id);
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub async fn upsert_emby_server(&self, mut server: EmbyServerProfile) -> Result<HubConfig, String> {
        server.base_url = server.base_url.trim().trim_end_matches('/').to_string();
        if !server.base_url.starts_with("http://") && !server.base_url.starts_with("https://") {
            return Err("媒体服地址必须以 http:// 或 https:// 开头".to_string());
        }
        server.flavor = if server.flavor.eq_ignore_ascii_case("emby") {
            "emby".to_string()
        } else {
            "jellyfin".to_string()
        };
        if server.id.trim().is_empty() {
            server.id = format!("{}:{}", server.flavor, now_ms() % 1_000_000);
        }
        if server.name.trim().is_empty() {
            server.name = format!("{} 4K 媒体服", server.flavor.to_uppercase());
        }

        // Preserve existing token if blank on edit
        if server.api_token.trim().is_empty() {
            if let Ok(g) = self.config.read() {
                if let Some(old) = g.emby_servers.iter().find(|s| s.id == server.id) {
                    server.api_token = old.api_token.clone();
                }
            }
        }

        // Run fast non-blocking connectivity probe so the card shows real latency & server version immediately
        if let Ok((ver, latency)) = self.probe_emby_endpoint(&server.base_url).await {
            server.server_version = ver;
            server.last_latency_ms = Some(latency);
            server.status = format!("在线 · {}ms", latency);
        } else {
            server.status = "已保存 · 待连测".to_string();
        }

        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        if let Some(existing) = guard.emby_servers.iter_mut().find(|s| s.id == server.id) {
            *existing = server;
        } else {
            guard.emby_servers.push(server);
        }
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub fn remove_emby_server(&self, server_id: &str) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.emby_servers.retain(|s| s.id != server_id);
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub async fn install_stremio_addon(&self, manifest_url: &str) -> Result<SavedStremioAddon, String> {
        let trimmed = manifest_url.trim();
        let client = StremioAddonClient::from_manifest_url(trimmed).map_err(|e| e.to_string())?;
        let manifest = client.fetch_manifest().await.map_err(|e| e.to_string())?;
        let low = trimmed.to_ascii_lowercase();
        let has_debrid_hint = low.contains("realdebrid")
            || low.contains("rd=")
            || low.contains("torbox")
            || low.contains("alldebrid")
            || low.contains("premiumize")
            || low.contains("debrid");
        let saved = SavedStremioAddon {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            manifest_url: trimmed.to_string(),
            enabled: true,
            has_debrid_hint,
        };
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        if let Some(existing) = guard
            .stremio_magnet
            .addons
            .iter_mut()
            .find(|a| a.id == saved.id || a.manifest_url == saved.manifest_url)
        {
            *existing = saved.clone();
        } else {
            guard.stremio_magnet.addons.push(saved.clone());
        }
        self.persist_locked(&guard)?;
        Ok(saved)
    }

    pub fn remove_stremio_addon(&self, addon_id: &str) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.stremio_magnet.addons.retain(|a| a.id != addon_id);
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub fn save_rqbit_settings(
        &self,
        enabled: bool,
        rqbit_url: String,
        allow_mobile_p2p: bool,
        auto_delete_on_stop: bool,
    ) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.stremio_magnet.rqbit_enabled = enabled;
        let clean = rqbit_url.trim().trim_end_matches('/');
        if !clean.is_empty() {
            guard.stremio_magnet.rqbit_url = clean.to_string();
        }
        guard.stremio_magnet.allow_mobile_p2p = allow_mobile_p2p;
        guard.stremio_magnet.auto_delete_on_stop = auto_delete_on_stop;
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    pub fn toggle_watermark_demote(&self, vod_id: &str, demoted: bool) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.watermark_demoted_vods.retain(|id| id != vod_id);
        if demoted {
            guard.watermark_demoted_vods.push(vod_id.to_string());
        }
        self.persist_locked(&guard)?;
        Ok(guard.clone())
    }

    // ======================== Route C: Emby / Jellyfin Live Search & Direct Stream ========================

    pub async fn probe_emby_endpoint(&self, base_url: &str) -> Result<(String, u32), String> {
        let started = Instant::now();
        let url = format!("{}/System/Info/Public", base_url.trim_end_matches('/'));
        let resp = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(4))
            .send()
            .await
            .map_err(|e| format!("连接媒体服失败: {e}"))?
            .error_for_status()
            .map_err(|e| format!("媒体服返回异常: {e}"))?;
        let val: Value = resp.json().await.map_err(|e| format!("解析媒体服信息失败: {e}"))?;
        let ver = val
            .get("Version")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        Ok((ver, started.elapsed().as_millis() as u32))
    }

    pub async fn search_emby_streams(&self, title: &str) -> Vec<PremiumStreamItem> {
        let servers: Vec<EmbyServerProfile> = self
            .snapshot()
            .emby_servers
            .into_iter()
            .filter(|s| s.enabled && !s.base_url.is_empty() && !s.api_token.is_empty())
            .collect();
        if servers.is_empty() || title.trim().is_empty() {
            return Vec::new();
        }

        let mut futs = Vec::new();
        for srv in servers {
            let http = self.http.clone();
            let q = title.trim().to_string();
            futs.push(async move {
                let mut out = Vec::new();
                let search_url = if srv.user_id.trim().is_empty() {
                    format!(
                        "{}/Items?SearchTerm={}&Recursive=true&IncludeItemTypes=Movie,Episode&Fields=MediaSources&Limit=6&api_key={}",
                        srv.base_url,
                        urlencoding_simple(&q),
                        urlencoding_simple(&srv.api_token)
                    )
                } else {
                    format!(
                        "{}/Users/{}/Items?SearchTerm={}&Recursive=true&IncludeItemTypes=Movie,Episode&Fields=MediaSources&Limit=6&api_key={}",
                        srv.base_url,
                        urlencoding_simple(&srv.user_id),
                        urlencoding_simple(&q),
                        urlencoding_simple(&srv.api_token)
                    )
                };
                let Ok(resp) = http
                    .get(&search_url)
                    .timeout(Duration::from_secs(4))
                    .send()
                    .await
                else {
                    return out;
                };
                let Ok(val) = resp.json::<Value>().await else {
                    return out;
                };
                let Some(items) = val.get("Items").and_then(|v| v.as_array()) else {
                    return out;
                };
                for item in items.iter().take(4) {
                    let Some(item_id) = item.get("Id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let item_name = item.get("Name").and_then(|v| v.as_str()).unwrap_or(&q);
                    let sources = item
                        .get("MediaSources")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let source_id = sources
                        .first()
                        .and_then(|ms| ms.get("Id").and_then(|v| v.as_str()))
                        .unwrap_or(item_id);
                    let source_name = sources
                        .first()
                        .and_then(|ms| ms.get("Name").and_then(|v| v.as_str()))
                        .unwrap_or(item_name);
                    let (q_tag, q_score) = classify_quality_tag(source_name);
                    let stream_url = format!(
                        "{}/Videos/{}/stream?Static=true&MediaSourceId={}&api_key={}",
                        srv.base_url,
                        urlencoding_simple(item_id),
                        urlencoding_simple(source_id),
                        urlencoding_simple(&srv.api_token)
                    );
                    out.push(PremiumStreamItem {
                        channel: "emby".to_string(),
                        label: format!("{} · {}", srv.name, item_name),
                        quality: format!("{q_tag} · 原盘无水印"),
                        url: stream_url,
                        playable_immediately: true,
                        share_url: None,
                        passcode: None,
                        provider: Some(srv.flavor.clone()),
                        magnet: None,
                        score: 960 + q_score,
                    });
                }
                out
            });
        }

        let mut all = Vec::new();
        for batch in futures_util::future::join_all(futs).await {
            all.extend(batch);
        }
        all
    }

    // ======================== Route A: PanSou Search & Quark/UC Temp Transfer ========================

    async fn fetch_pansou_once(&self, base: &str, kw: &str) -> Result<Value, String> {
        let get_url = format!("{base}/api/search?kw={}&res=merge", urlencoding_simple(kw));
        let mut last_err = String::new();
        for attempt in 0..2 {
            // Cold TG-channel searches on public PanSou take 10–18s; allow 22s per attempt with clean connection
            let req = if attempt == 0 {
                self.http
                    .get(&get_url)
                    .header("Accept", "application/json")
                    .header("Connection", "close")
                    .timeout(Duration::from_secs(22))
            } else {
                self.http
                    .post(format!("{base}/api/search"))
                    .header("Accept", "application/json")
                    .header("Connection", "close")
                    .timeout(Duration::from_secs(20))
                    .json(&json!({ "kw": kw, "res": "merge" }))
            };
            match req.send().await {
                Ok(r) if r.status().is_success() => match r.text().await {
                    Ok(txt) if !txt.trim().is_empty() => match serde_json::from_str::<Value>(&txt) {
                        Ok(v) => return Ok(v),
                        Err(e) => last_err = format!("PanSou JSON 解析失败: {e}"),
                    },
                    Ok(_) => last_err = "PanSou 返回空响应".to_string(),
                    Err(e) => last_err = format!("PanSou 响应读取中断: {e}"),
                },
                Ok(r) => last_err = format!("PanSou HTTP {}", r.status()),
                Err(e) => last_err = format!("PanSou 请求失败: {e}"),
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }
        Err(last_err)
    }

    pub async fn search_pansou(&self, keyword: &str) -> Result<Vec<PanSouHit>, String> {
        Ok(self.search_pansou_with_stats(keyword, true).await?.hits)
    }

    /// Probes a Quark or UC public share link (`code == 0 && stoken != ""`) in ~80ms without needing cookies.
    async fn probe_quark_uc_share_alive(&self, provider: &str, share_url: &str, passcode: &str) -> bool {
        let Some(pwd_id) = extract_quark_uc_pwd_id(share_url) else {
            return false;
        };
        let is_uc = provider == "uc";
        let api_base = if is_uc {
            "https://pc-api.uc.cn/1/clouddrive"
        } else {
            "https://drive-pc.quark.cn/1/clouddrive"
        };
        let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
        let referer = format!("{origin}/");
        let resp = self
            .http
            .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
            .header("Origin", origin)
            .header("Referer", &referer)
            .timeout(Duration::from_millis(2800))
            .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }))
            .send()
            .await;
        let Ok(r) = resp else {
            return false;
        };
        let Ok(v) = r.json::<Value>().await else {
            return false;
        };
        v.get("code").and_then(|c| c.as_i64()) == Some(0)
            && v.pointer("/data/stoken")
                .and_then(|s| s.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false)
    }

    pub async fn search_pansou_with_stats(
        &self,
        keyword: &str,
        auto_filter_dead: bool,
    ) -> Result<PanSouSearchResult, String> {
        let cfg = self.snapshot().pansou;
        if cfg.api_url.trim().is_empty() {
            return Err("请先在个人中心填写 PanSou 盘搜服务地址".to_string());
        }
        let kw = keyword.trim();
        if kw.is_empty() {
            return Ok(PanSouSearchResult {
                hits: Vec::new(),
                total_before_filter: 0,
                filtered_dead_count: 0,
                auto_filtered: auto_filter_dead,
            });
        }
        let enabled_drives: HashSet<String> = cfg
            .drives
            .iter()
            .filter(|d| d.enabled && (!d.credential.trim().is_empty() || d.provider == "openlist"))
            .map(|d| d.provider.clone())
            .collect();

        let norm_kw = normalize_search_title(kw);
        let search_kw = if norm_kw.is_empty() { kw } else { norm_kw.as_str() };
        let cache_key = format!("{}|{}", search_kw.to_ascii_lowercase(), auto_filter_dead);
        if let Ok(cache) = self.pansou_cache.read() {
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(1800) {
                    let mut res = cached.clone();
                    for h in res.hits.iter_mut() {
                        h.can_direct_play = is_provider_direct_ready(&h.provider, &enabled_drives);
                    }
                    res.hits.sort_by(|a, b| {
                        b.verified_alive
                            .cmp(&a.verified_alive)
                            .then_with(|| b.can_direct_play.cmp(&a.can_direct_play))
                            .then_with(|| b.quality_score.cmp(&a.quality_score))
                    });
                    return Ok(res);
                }
            }
        }

        // Multi-node PanSou automatic failover: try primary node first, seamlessly switch to backups on error or 0 hits!
        let mut nodes: Vec<String> = Vec::new();
        let primary = cfg.api_url.trim().trim_end_matches('/').to_string();
        if !primary.is_empty() {
            nodes.push(primary);
        }
        for b in &cfg.backup_api_urls {
            let clean = b.trim().trim_end_matches('/').to_string();
            if !clean.is_empty() && !nodes.contains(&clean) {
                nodes.push(clean);
            }
        }
        let mut hits = Vec::new();
        let mut last_err = String::new();
        for base in &nodes {
            match self.fetch_pansou_once(base, search_kw).await {
                Ok(body) => {
                    hits = parse_pansou_response(&body, &enabled_drives);
                    if hits.is_empty() && search_kw != kw {
                        if let Ok(raw_body) = self.fetch_pansou_once(base, kw).await {
                            hits = parse_pansou_response(&raw_body, &enabled_drives);
                        }
                    }
                    if !hits.is_empty() {
                        break;
                    }
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }
        if hits.is_empty() && !last_err.is_empty() {
            return Err(last_err);
        }

        let total_before_filter = hits.len();
        let mut filtered_dead_count = 0usize;

        if auto_filter_dead && !hits.is_empty() {
            let mut verifiable: Vec<PanSouHit> = Vec::new();
            let mut others: Vec<PanSouHit> = Vec::new();
            for h in hits {
                if matches!(h.provider.as_str(), "quark" | "uc") {
                    verifiable.push(h);
                } else {
                    others.push(h);
                }
            }
            let sem = Arc::new(tokio::sync::Semaphore::new(8));
            let probe_slice: Vec<PanSouHit> = verifiable.into_iter().take(28).collect();
            let futs = probe_slice.into_iter().map(|mut h| {
                let sem_c = sem.clone();
                async move {
                    let _permit = sem_c.acquire().await.ok();
                    let alive = self
                        .probe_quark_uc_share_alive(&h.provider, &h.share_url, &h.passcode)
                        .await;
                    h.verified_alive = alive;
                    (alive, h)
                }
            });
            let probed = futures_util::future::join_all(futs).await;
            let mut alive_hits = Vec::new();
            for (alive, h) in probed {
                if alive {
                    alive_hits.push(h);
                } else {
                    filtered_dead_count += 1;
                }
            }
            alive_hits.extend(others.into_iter().take(12));
            alive_hits.sort_by(|a, b| {
                b.verified_alive
                    .cmp(&a.verified_alive)
                    .then_with(|| b.can_direct_play.cmp(&a.can_direct_play))
                    .then_with(|| b.quality_score.cmp(&a.quality_score))
            });
            hits = alive_hits;
        }

        let result = PanSouSearchResult {
            hits,
            total_before_filter,
            filtered_dead_count,
            auto_filtered: auto_filter_dead,
        };

        if !result.hits.is_empty() {
            if let Ok(mut cache) = self.pansou_cache.write() {
                if cache.len() > 120 {
                    cache.clear();
                }
                cache.insert(cache_key, (Instant::now(), result.clone()));
            }
        }
        Ok(result)
    }

    /// Lists playable video files inside a cloud share (Quark / UC / Aliyun) up to 3 levels deep (15m cached),
    /// powering the Player's integrated cloud directory browser inside the existing Episodes popover!
    pub async fn list_cloud_share_files(
        &self,
        provider: &str,
        share_url: &str,
        passcode: &str,
    ) -> Result<Value, String> {
        let prov = provider.trim().to_ascii_lowercase();
        let cache_key = format!("{prov}|{}|{}", share_url.trim(), passcode.trim());
        if let Ok(cache) = self.share_files_cache.read() {
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(900) {
                    return Ok(cached.clone());
                }
            }
        }

        let cfg = self.snapshot().pansou;
        let drive = cfg
            .drives
            .iter()
            .find(|d| d.enabled && d.provider == prov && !d.credential.trim().is_empty())
            .cloned();

        let mut files: Vec<CloudShareFileItem> = Vec::new();
        match prov.as_str() {
            "quark" | "uc" => {
                let is_uc = prov == "uc";
                let api_base = if is_uc {
                    "https://pc-api.uc.cn/1/clouddrive"
                } else {
                    "https://drive-pc.quark.cn/1/clouddrive"
                };
                let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
                let referer = format!("{origin}/");
                let cookie = drive.as_ref().map(|d| d.credential.as_str()).unwrap_or("");
                let pwd_id = extract_quark_uc_pwd_id(share_url)
                    .ok_or_else(|| "无法从分享链接提取 pwd_id".to_string())?;
                let token_resp: Value = self
                    .http
                    .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
                    .header("Cookie", cookie)
                    .header("Origin", origin)
                    .header("Referer", &referer)
                    .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }))
                    .send()
                    .await
                    .map_err(|e| format!("获取分享令牌失败: {e}"))?
                    .json()
                    .await
                    .map_err(|e| format!("分享令牌解析失败: {e}"))?;
                let stoken = token_resp
                    .pointer("/data/stoken")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "分享已失效或提取码错误".to_string())?
                    .to_string();

                let mut queue: Vec<(String, String, u8)> = vec![("0".to_string(), "根目录".to_string(), 0)];
                let mut visited_dirs = 0usize;
                while let Some((dir_fid, folder_lbl, depth)) = queue.pop() {
                    if visited_dirs >= 16 || files.len() >= 400 {
                        break;
                    }
                    visited_dirs += 1;
                    let Ok(items) = self
                        .fetch_quark_uc_share_dir(api_base, origin, &referer, cookie, &pwd_id, &stoken, &dir_fid)
                        .await
                    else {
                        continue;
                    };
                    for f in items {
                        if is_playable_video_item(&f) {
                            let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let fid = f.get("fid").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let fid_token = f.get("share_fid_token").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let size = f.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                            if !fid.is_empty() {
                                files.push(CloudShareFileItem {
                                    fid,
                                    fid_token,
                                    parent_dir_fid: dir_fid.clone(),
                                    folder: folder_lbl.clone(),
                                    episode_guess: guess_episode_number_from_filename(&name),
                                    name,
                                    size,
                                });
                            }
                        } else if is_dir_item(&f) && depth < 3 {
                            if let Some(sub_fid) = f.get("fid").and_then(|v| v.as_str()) {
                                let sub_name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("子目录").to_string();
                                queue.push((sub_fid.to_string(), sub_name, depth + 1));
                            }
                        }
                    }
                }
            }
            "aliyun" => {
                let share_id = extract_share_segment(share_url)
                    .ok_or_else(|| "无法从阿里云盘链接提取 share_id".to_string())?;
                let st_resp: Value = self
                    .http
                    .post("https://api.alipan.com/v2/share_link/get_share_token")
                    .json(&json!({ "share_id": share_id, "share_pwd": passcode.trim() }))
                    .send()
                    .await
                    .map_err(|e| format!("阿里云盘分享校验失败: {e}"))?
                    .json()
                    .await
                    .map_err(|e| format!("阿里云盘响应解析失败: {e}"))?;
                let share_token = st_resp
                    .get("share_token")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "阿里云盘分享已失效或提取码错误".to_string())?
                    .to_string();
                let mut queue: Vec<(String, String, u8)> = vec![("root".to_string(), "根目录".to_string(), 0)];
                let mut visited = 0usize;
                while let Some((pid, folder_lbl, depth)) = queue.pop() {
                    if visited >= 12 || files.len() >= 300 {
                        break;
                    }
                    visited += 1;
                    let Ok(resp) = self
                        .http
                        .post("https://api.alipan.com/adrive/v2/file/list_by_share")
                        .header("x-share-token", &share_token)
                        .json(&json!({
                            "share_id": share_id,
                            "parent_file_id": pid,
                            "limit": 200,
                            "order_by": "name",
                            "order_direction": "ASC"
                        }))
                        .send()
                        .await
                    else {
                        continue;
                    };
                    let Ok(v) = resp.json::<Value>().await else {
                        continue;
                    };
                    for f in v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                        let ftype = f.get("type").and_then(|x| x.as_str()).unwrap_or("");
                        let name = f.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        let fid = f.get("file_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        if ftype == "folder" && depth < 3 && !fid.is_empty() {
                            queue.push((fid, name, depth + 1));
                        } else {
                            let mut norm = f.clone();
                            norm["file_name"] = json!(&name);
                            if is_playable_video_item(&norm) && !fid.is_empty() {
                                files.push(CloudShareFileItem {
                                    fid,
                                    fid_token: String::new(),
                                    parent_dir_fid: pid.clone(),
                                    folder: folder_lbl.clone(),
                                    episode_guess: guess_episode_number_from_filename(&name),
                                    name,
                                    size: f.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                                });
                            }
                        }
                    }
                }
            }
            _ => {
                return Err(format!("{} 暂不支持目录浏览，可直接自动选集播放", provider_cn_name(&prov)));
            }
        }

        files.sort_by(|a, b| {
            a.folder
                .cmp(&b.folder)
                .then_with(|| a.episode_guess.unwrap_or(u32::MAX).cmp(&b.episode_guess.unwrap_or(u32::MAX)))
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut folders: Vec<String> = Vec::new();
        for f in &files {
            if !folders.contains(&f.folder) {
                folders.push(f.folder.clone());
            }
        }
        let result = json!({
            "ok": true,
            "provider": prov,
            "total": files.len(),
            "folders": folders,
            "files": files,
        });
        if !files.is_empty() {
            if let Ok(mut cache) = self.share_files_cache.write() {
                if cache.len() > 64 {
                    cache.clear();
                }
                cache.insert(cache_key, (Instant::now(), result.clone()));
            }
        }
        Ok(result)
    }

    /// Resolves a Quark/UC/Aliyun/Baidu/123 public share link into a temporary direct 4K stream URL using the user's
    /// configured empty cloud drive account, recording the transferred file ID for auto-cleanup!
    pub async fn resolve_cloud_share_direct(
        &self,
        provider: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
        file_override: Option<CloudFileOverride>,
    ) -> Result<Value, String> {
        let cfg = self.snapshot().pansou;
        let prov = provider.trim().to_ascii_lowercase();
        let ov = file_override.unwrap_or_default();
        if prov == "123" {
            let opt_drive = cfg
                .drives
                .iter()
                .find(|d| d.enabled && d.provider == "123")
                .cloned();
            return self
                .resolve_123pan_direct(opt_drive.as_ref(), share_url, passcode, title, episode)
                .await;
        }
        let drive = cfg
            .drives
            .iter()
            .find(|d| d.enabled && d.provider == prov && (!d.credential.trim().is_empty() || prov == "openlist"))
            .ok_or_else(|| format!("尚未绑定 {}，请前往「我的 → 网盘 4K 直链」绑定后即可一键播放", provider_cn_name(&prov)))?
            .clone();

        match prov.as_str() {
            "quark" | "uc" => {
                self.resolve_quark_uc_temp_transfer(&drive, &cfg.temp_folder_name, share_url, passcode, title, episode, &ov)
                    .await
            }
            "aliyun" => {
                self.resolve_aliyun_temp_transfer(&drive, &cfg.temp_folder_name, share_url, passcode, title, episode, &ov)
                    .await
            }
            "baidu" => {
                self.resolve_baidu_temp_transfer(&drive, &cfg.temp_folder_name, share_url, passcode, title, episode)
                    .await
            }
            "openlist" => {
                if drive.endpoint_url.trim().is_empty() {
                    return Err("请先配置 OpenList / AList 服务地址".to_string());
                }
                Ok(json!({
                    "ok": true,
                    "provider": "openlist",
                    "stream_url": share_url,
                    "note": "OpenList 直链就绪"
                }))
            }
            _ => Err(format!(
                "{} 分享链接已匹配；当前自动免囤片直链原生支持 夸克 / UC / 阿里云盘 / 百度网盘 / 123云盘，其他网盘可一键复制或通过 OpenList 挂载直连",
                provider_cn_name(&prov)
            )),
        }
    }

    async fn resolve_aliyun_temp_transfer(
        &self,
        drive: &CloudDriveAccount,
        temp_folder_name: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
        ov: &CloudFileOverride,
    ) -> Result<Value, String> {
        let share_id = extract_share_segment(share_url)
            .ok_or_else(|| "无法从阿里云盘分享链接提取 share_id".to_string())?;
        let tok: Value = self
            .http
            .post("https://auth.alipan.com/v2/account/token")
            .json(&json!({
                "grant_type": "refresh_token",
                "refresh_token": drive.credential.trim()
            }))
            .send()
            .await
            .map_err(|e| format!("阿里云盘 Token 刷新失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("阿里云盘 Token 解析失败: {e}"))?;
        let access_token = tok
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "阿里云盘 Refresh Token 已失效，请重新获取".to_string())?
            .to_string();
        let default_drive_id = tok
            .get("default_drive_id")
            .or_else(|| tok.get("resource_drive_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if default_drive_id.is_empty() {
            return Err("无法获取阿里云盘 drive_id".to_string());
        }
        let bearer = format!("Bearer {access_token}");

        let st_resp: Value = self
            .http
            .post("https://api.alipan.com/v2/share_link/get_share_token")
            .json(&json!({ "share_id": share_id, "share_pwd": passcode.trim() }))
            .send()
            .await
            .map_err(|e| format!("阿里云盘分享校验失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("分享令牌解析失败: {e}"))?;
        let share_token = st_resp
            .get("share_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "阿里云盘分享已失效或提取码错误".to_string())?
            .to_string();

        let list_dir = |parent_id: String| {
            let http = self.http.clone();
            let sid = share_id.clone();
            let st = share_token.clone();
            async move {
                let r: Value = http
                    .post("https://api.alipan.com/adrive/v2/file/list_by_share")
                    .header("x-share-token", st)
                    .json(&json!({
                        "share_id": sid,
                        "parent_file_id": parent_id,
                        "limit": 200,
                        "order_by": "name",
                        "order_direction": "ASC"
                    }))
                    .send()
                    .await
                    .ok()?
                    .json()
                    .await
                    .ok()?;
                r.get("items").and_then(|v| v.as_array()).cloned()
            }
        };

        let (share_file_id, file_name) = if let Some(fid) = ov.file_id.as_deref().filter(|s| !s.trim().is_empty()) {
            (
                fid.trim().to_string(),
                ov.file_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(title)
                    .to_string(),
            )
        } else {
            let mut videos: Vec<(String, Value)> = Vec::new();
            let mut dirs: Vec<String> = Vec::new();
            for f in list_dir("root".to_string()).await.unwrap_or_default() {
                let ftype = f.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let mut normalized = f.clone();
                normalized["file_name"] = json!(name);
                if ftype == "folder" {
                    if let Some(fid) = f.get("file_id").and_then(|v| v.as_str()) {
                        dirs.push(fid.to_string());
                    }
                } else if is_playable_video_item(&normalized) {
                    videos.push(("root".to_string(), normalized));
                }
            }
            if videos.is_empty() {
                for dfid in dirs.into_iter().take(4) {
                    for f in list_dir(dfid.clone()).await.unwrap_or_default() {
                        let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let mut normalized = f.clone();
                        normalized["file_name"] = json!(name);
                        if is_playable_video_item(&normalized) {
                            videos.push((dfid.clone(), normalized));
                        }
                    }
                    if !videos.is_empty() {
                        break;
                    }
                }
            }
            let (_, picked) = pick_best_video_for_episode(&videos, episode)
                .ok_or_else(|| "阿里云盘分享中未找到可播放视频".to_string())?;
            (
                picked.get("file_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                picked.get("name").and_then(|v| v.as_str()).unwrap_or(title).to_string(),
            )
        };

        let mk_dir: Value = self
            .http
            .post("https://api.alipan.com/adrive/v2/file/createWithFolders")
            .header("Authorization", &bearer)
            .json(&json!({
                "drive_id": default_drive_id,
                "parent_file_id": "root",
                "name": temp_folder_name,
                "type": "folder",
                "check_name_mode": "refuse"
            }))
            .send()
            .await
            .map_err(|e| format!("创建阿里云盘临时目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("临时目录响应解析失败: {e}"))?;
        let temp_dir_id = mk_dir
            .get("file_id")
            .and_then(|v| v.as_str())
            .unwrap_or("root")
            .to_string();

        let copy_resp: Value = self
            .http
            .post("https://api.alipan.com/adrive/v3/batch")
            .header("Authorization", &bearer)
            .header("x-share-token", &share_token)
            .json(&json!({
                "resource": "file",
                "requests": [{
                    "id": "0",
                    "method": "POST",
                    "url": "/file/copy",
                    "headers": { "Content-Type": "application/json" },
                    "body": {
                        "file_id": share_file_id,
                        "share_id": share_id,
                        "auto_rename": true,
                        "to_parent_file_id": temp_dir_id,
                        "to_drive_id": default_drive_id
                    }
                }]
            }))
            .send()
            .await
            .map_err(|e| format!("阿里云盘临时转存失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("转存响应解析失败: {e}"))?;
        let saved_fid = copy_resp
            .pointer("/responses/0/body/file_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "阿里云盘临时转存失败（请检查空间或账号权限）".to_string())?
            .to_string();

        if let Ok(mut ledger) = self.temp_transfers.write() {
            ledger.push(TempTransferRecord {
                id: format!("tmp:{}", now_ms()),
                provider: "aliyun".to_string(),
                drive_id: drive.id.clone(),
                file_id: format!("{default_drive_id}|{saved_fid}"),
                title: file_name.clone(),
                created_at_ms: now_ms(),
            });
        }

        let dl_fut = self
            .http
            .post("https://api.alipan.com/v2/file/get_download_url")
            .header("Authorization", &bearer)
            .json(&json!({
                "drive_id": default_drive_id,
                "file_id": saved_fid,
                "expire_sec": 7200
            }))
            .send();
        let hls_fut = self
            .http
            .post("https://api.alipan.com/v2/file/get_video_preview_play_info")
            .header("Authorization", &bearer)
            .json(&json!({
                "drive_id": default_drive_id,
                "file_id": saved_fid,
                "category": "live_transcoding",
                "template_id": "",
                "get_subtitle_info": false
            }))
            .send();
        let (dl_res, hls_res) = tokio::join!(dl_fut, hls_fut);

        let direct_url = match dl_res {
            Ok(r) => r
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v.get("url").and_then(|u| u.as_str()).map(ToString::to_string)),
            Err(_) => None,
        };
        let mut hls_url: Option<String> = None;
        let mut hls_res_label = String::new();
        if let Ok(r) = hls_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(tasks) = v
                    .pointer("/video_preview_play_info/live_transcoding_task_list")
                    .and_then(|x| x.as_array())
                {
                    let rank = |tid: &str| match tid {
                        "QHD" => 50,
                        "FHD" => 40,
                        "HD" => 30,
                        "SD" => 20,
                        _ => 10,
                    };
                    let mut best: Option<(i32, String, String)> = None;
                    for t in tasks {
                        let u = t.get("url").and_then(|x| x.as_str()).unwrap_or("").trim();
                        if u.is_empty() {
                            continue;
                        }
                        let tid = t.get("template_id").and_then(|x| x.as_str()).unwrap_or("FHD");
                        let sc = rank(tid);
                        if best.as_ref().map(|(b, _, _)| sc > *b).unwrap_or(true) {
                            best = Some((sc, tid.to_string(), u.to_string()));
                        }
                    }
                    if let Some((_, lbl, u)) = best {
                        hls_res_label = lbl;
                        hls_url = Some(u);
                    }
                }
            }
        }

        let audio_risk = is_audio_risk_filename(&file_name);
        let prefer_safe_hls = audio_risk || ov.client_mode.as_deref() == Some("mobile");
        let (chosen_url, is_hls) = if prefer_safe_hls && hls_url.is_some() {
            (hls_url.clone().unwrap(), true)
        } else if let Some(du) = direct_url.clone() {
            (du, false)
        } else if let Some(hu) = hls_url.clone() {
            (hu, true)
        } else {
            return Err("阿里云盘未返回有效直链".to_string());
        };
        let needs_native_audio = !is_hls && audio_risk;

        Ok(json!({
            "ok": true,
            "provider": "aliyun",
            "file_name": file_name,
            "temp_file_id": saved_fid,
            "stream_url": chosen_url,
            "raw_download_url": direct_url,
            "hls_url": hls_url,
            "hls_resolution": hls_res_label,
            "is_hls": is_hls,
            "needs_native_audio": needs_native_audio,
            "headers": {
                "Referer": "https://www.alipan.com/",
                "User-Agent": USER_AGENT
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn resolve_baidu_temp_transfer(
        &self,
        drive: &CloudDriveAccount,
        temp_folder_name: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let surl_raw = extract_share_segment(share_url)
            .ok_or_else(|| "无法从百度网盘链接提取分享码".to_string())?;
        let surl = surl_raw.strip_prefix('1').unwrap_or(&surl_raw).to_string();
        let cookie = drive.credential.trim().to_string();
        let mut combined_cookie = cookie.clone();

        if !passcode.trim().is_empty() {
            if let Ok(v_resp) = self
                .http
                .post(format!(
                    "https://pan.baidu.com/share/verify?surl={}&web=1&channel=chunlei&clienttype=0",
                    urlencoding_simple(&surl)
                ))
                .header("Cookie", &cookie)
                .header("Referer", "https://pan.baidu.com/")
                .form(&[("pwd", passcode.trim()), ("vcode", ""), ("vcode_str", "")])
                .send()
                .await
            {
                if let Ok(vj) = v_resp.json::<Value>().await {
                    if let Some(randsk) = vj.get("randsk").and_then(|v| v.as_str()) {
                        combined_cookie = format!("{cookie}; BDCLND={randsk}");
                    }
                }
            }
        }

        let list_resp: Value = self
            .http
            .get(format!(
                "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&root=1&shorturl={}&page=1&num=100",
                urlencoding_simple(&surl)
            ))
            .header("Cookie", &combined_cookie)
            .header("Referer", share_url)
            .send()
            .await
            .map_err(|e| format!("拉取百度网盘分享目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("百度网盘分享目录解析失败: {e}"))?;

        let shareid = list_resp
            .get("share_id")
            .or_else(|| list_resp.get("shareid"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let uk = list_resp
            .get("uk")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mut videos: Vec<(String, Value)> = Vec::new();
        let mut sub_dirs: Vec<String> = Vec::new();
        for f in list_resp.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
            let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            if is_dir {
                if let Some(path) = f.get("path").and_then(|v| v.as_str()) {
                    sub_dirs.push(path.to_string());
                }
            } else if is_playable_video_item(&norm) {
                videos.push(("root".to_string(), norm));
            }
        }
        if videos.is_empty() && shareid > 0 && uk > 0 {
            for dir_path in sub_dirs.into_iter().take(3) {
                if let Ok(sr) = self
                    .http
                    .get(format!(
                        "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&shareid={}&uk={}&dir={}&page=1&num=100",
                        shareid,
                        uk,
                        urlencoding_simple(&dir_path)
                    ))
                    .header("Cookie", &combined_cookie)
                    .header("Referer", share_url)
                    .send()
                    .await
                {
                    if let Ok(sj) = sr.json::<Value>().await {
                        for f in sj.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                            let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
                            let mut norm = f.clone();
                            norm["file_name"] = json!(name);
                            if is_playable_video_item(&norm) {
                                videos.push((dir_path.clone(), norm));
                            }
                        }
                    }
                }
                if !videos.is_empty() {
                    break;
                }
            }
        }

        let (_, picked) = pick_best_video_for_episode(&videos, episode)
            .ok_or_else(|| "百度网盘分享中未发现可播视频（可能已失效或需要提取码）".to_string())?;
        let fs_id = picked.get("fs_id").and_then(|v| v.as_u64()).unwrap_or(0);
        let file_name = picked
            .get("server_filename")
            .and_then(|v| v.as_str())
            .unwrap_or(title)
            .to_string();
        if fs_id == 0 || shareid == 0 || uk == 0 {
            return Err("百度网盘分享缺少转存参数，请确认 Cookie 含 BDUSS 与 STOKEN".to_string());
        }

        let target_dir = format!("/{}", temp_folder_name.trim_matches('/'));
        let _ = self
            .http
            .post("https://pan.baidu.com/api/create?a=commit&channel=chunlei&web=1&clienttype=0")
            .header("Cookie", &cookie)
            .header("Referer", "https://pan.baidu.com/disk/main")
            .form(&[("path", target_dir.as_str()), ("isdir", "1"), ("block_list", "[]")])
            .send()
            .await;

        let tr_resp: Value = self
            .http
            .post(format!(
                "https://pan.baidu.com/share/transfer?shareid={shareid}&from={uk}&ondup=newcopy&async=0&channel=chunlei&web=1&clienttype=0"
            ))
            .header("Cookie", &combined_cookie)
            .header("Referer", share_url)
            .form(&[
                ("fsidlist", format!("[{fs_id}]")),
                ("path", target_dir.clone()),
            ])
            .send()
            .await
            .map_err(|e| format!("百度网盘临时转存失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("百度网盘转存响应解析失败: {e}"))?;

        let saved_path = tr_resp
            .pointer("/extra/list/0/to")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{target_dir}/{file_name}"));
        let saved_fsid = tr_resp
            .pointer("/extra/list/0/to_fs_id")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if let Ok(mut ledger) = self.temp_transfers.write() {
            ledger.push(TempTransferRecord {
                id: format!("tmp:{}", now_ms()),
                provider: "baidu".to_string(),
                drive_id: drive.id.clone(),
                file_id: saved_path.clone(),
                title: file_name.clone(),
                created_at_ms: now_ms(),
            });
        }

        let meta_url = if saved_fsid > 0 {
            format!("https://pan.baidu.com/api/filemetas?dlink=1&target=[{}]", saved_fsid)
        } else {
            format!(
                "https://pan.baidu.com/api/filemetas?dlink=1&target={}",
                urlencoding_simple(&json!([saved_path]).to_string())
            )
        };
        let meta_resp: Value = self
            .http
            .get(&meta_url)
            .header("Cookie", &cookie)
            .header("User-Agent", "netdisk;P2SP;3.0.0.8")
            .send()
            .await
            .map_err(|e| format!("获取百度网盘直链失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("百度网盘直链解析失败: {e}"))?;
        let dlink = meta_resp
            .pointer("/info/0/dlink")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "百度网盘未返回直链（请确认 Cookie 含有效 BDUSS/STOKEN 且空间充足）".to_string())?
            .to_string();

        Ok(json!({
            "ok": true,
            "provider": "baidu",
            "file_name": file_name,
            "temp_file_id": saved_path,
            "stream_url": dlink,
            "headers": {
                "Cookie": cookie,
                "User-Agent": "netdisk;P2SP;3.0.0.8",
                "Referer": "https://pan.baidu.com/"
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn resolve_123pan_direct(
        &self,
        drive: Option<&CloudDriveAccount>,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let share_key = extract_share_segment(share_url)
            .ok_or_else(|| "无法从 123 云盘链接提取分享码".to_string())?;
        let mut req = self
            .http
            .get(format!(
                "https://www.123pan.com/b/api/share/get?limit=100&next=1&orderBy=file_name&orderDirection=asc&shareKey={}&SharePwd={}&ParentFileId=0&Page=1",
                urlencoding_simple(&share_key),
                urlencoding_simple(passcode.trim()),
            ))
            .header("Referer", "https://www.123pan.com/");
        if let Some(d) = drive {
            if !d.credential.trim().is_empty() {
                req = req.header("Authorization", format!("Bearer {}", d.credential.trim()));
            }
        }
        let list_resp: Value = req
            .send()
            .await
            .map_err(|e| format!("拉取 123 云盘目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("123 云盘目录解析失败: {e}"))?;
        let mut videos: Vec<(String, Value)> = Vec::new();
        for f in list_resp
            .pointer("/data/InfoList")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let name = f.get("FileName").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            norm["size"] = f.get("Size").cloned().unwrap_or(json!(0));
            if is_playable_video_item(&norm) {
                videos.push(("0".to_string(), norm));
            }
        }
        let (_, picked) = pick_best_video_for_episode(&videos, episode)
            .ok_or_else(|| "123 云盘该分享暂未直接发现视频文件".to_string())?;
        let file_id = picked.get("FileId").and_then(|v| v.as_u64()).unwrap_or(0);
        let s3_key = picked.get("S3KeyFlag").and_then(|v| v.as_str()).unwrap_or("");
        let etag = picked.get("Etag").and_then(|v| v.as_str()).unwrap_or("");
        let size = picked.get("Size").and_then(|v| v.as_u64()).unwrap_or(0);
        let file_name = picked.get("FileName").and_then(|v| v.as_str()).unwrap_or(title).to_string();

        let dl_resp: Value = self
            .http
            .post("https://www.123pan.com/b/api/share/download/info")
            .header("Referer", "https://www.123pan.com/")
            .json(&json!({
                "ShareKey": share_key,
                "FileID": file_id,
                "S3KeyFlag": s3_key,
                "Size": size,
                "Etag": etag
            }))
            .send()
            .await
            .map_err(|e| format!("获取 123 云盘直链失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("123 云盘直链解析失败: {e}"))?;
        let direct_url = dl_resp
            .pointer("/data/DownloadURL")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "123 云盘未返回直链（大文件可能需要登录 Token 或限流）".to_string())?
            .to_string();

        Ok(json!({
            "ok": true,
            "provider": "123",
            "file_name": file_name,
            "stream_url": direct_url,
            "headers": {
                "Referer": "https://www.123pan.com/",
                "User-Agent": USER_AGENT
            },
            "auto_clean_scheduled": false
        }))
    }

    async fn fetch_quark_uc_share_dir(
        &self,
        api_base: &str,
        origin: &str,
        referer: &str,
        cookie: &str,
        pwd_id: &str,
        stoken: &str,
        pdir_fid: &str,
    ) -> Result<Vec<Value>, String> {
        let mut all_items = Vec::new();
        for page in 1..=3 {
            let detail_resp: Value = self
                .http
                .get(format!(
                    "{api_base}/share/sharepage/detail?pr=ucpro&fr=pc&pwd_id={}&stoken={}&pdir_fid={}&force=0&_page={page}&_size=200&_sort=file_type:asc,file_name:asc",
                    urlencoding_simple(pwd_id),
                    urlencoding_simple(stoken),
                    urlencoding_simple(pdir_fid),
                ))
                .header("Cookie", cookie)
                .header("Origin", origin)
                .header("Referer", referer)
                .send()
                .await
                .map_err(|e| format!("拉取分享目录失败: {e}"))?
                .json()
                .await
                .map_err(|e| format!("分享目录解析失败: {e}"))?;
            let list = detail_resp
                .pointer("/data/list")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let got = list.len();
            all_items.extend(list);
            if got < 200 {
                break;
            }
        }
        Ok(all_items)
    }

    async fn resolve_quark_uc_temp_transfer(
        &self,
        drive: &CloudDriveAccount,
        temp_folder_name: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
        ov: &CloudFileOverride,
    ) -> Result<Value, String> {
        let is_uc = drive.provider == "uc";
        let api_base = if is_uc {
            "https://pc-api.uc.cn/1/clouddrive"
        } else {
            "https://drive-pc.quark.cn/1/clouddrive"
        };
        let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
        let referer = format!("{origin}/");
        let pwd_id = extract_quark_uc_pwd_id(share_url)
            .ok_or_else(|| "无法从分享链接提取 pwd_id，请确认是有效的夸克/UC 分享链接".to_string())?;

        // Step 1: Exchange share pwd_id + passcode for stoken
        let token_resp: Value = self
            .http
            .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }))
            .send()
            .await
            .map_err(|e| format!("获取分享令牌失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("分享令牌响应解析失败: {e}"))?;
        let stoken = token_resp
            .pointer("/data/stoken")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                let msg = token_resp.get("message").and_then(|v| v.as_str()).unwrap_or("分享已失效或提取码错误");
                format!("分享校验失败: {msg}")
            })?
            .to_string();

        // Step 2: Recursively inspect root + up to 3 subfolder levels to find exact episode or largest 4K video
        let mut videos: Vec<(String, Value)> = Vec::new();
        let mut dirs_l1: Vec<(String, String)> = Vec::new();
        let root_items = self
            .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, "0")
            .await?;
        for f in root_items {
            if is_playable_video_item(&f) {
                videos.push(("0".to_string(), f));
            } else if is_dir_item(&f) {
                if let Some(fid) = f.get("fid").and_then(|v| v.as_str()) {
                    let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    dirs_l1.push((fid.to_string(), name));
                }
            }
        }
        let sort_dirs_priority = |dirs: &mut Vec<(String, String)>| {
            dirs.sort_by_key(|(_, name)| {
                let low = name.to_ascii_lowercase();
                if low.contains("剧场") || low.contains("合集") || low.contains("彩蛋") || low.contains("花絮") || low.contains("特辑") || low.contains("pv") || low.contains("ova") {
                    2u8
                } else if low.contains("4k") || low.contains("2160") || low.contains("正片") || low.contains("臻彩") {
                    0u8
                } else {
                    1u8
                }
            });
        };
        let done_scanning = |vids: &[(String, Value)]| -> bool {
            if vids.is_empty() {
                return false;
            }
            match episode.filter(|&e| e > 0) {
                Some(ep) => has_exact_episode_match(vids, ep),
                None => true,
            }
        };
        if !done_scanning(&videos) {
            sort_dirs_priority(&mut dirs_l1);
            let mut dirs_l2: Vec<(String, String)> = Vec::new();
            for (dir_fid, _) in dirs_l1.into_iter().take(10) {
                if let Ok(sub) = self
                    .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &dir_fid)
                    .await
                {
                    for f in sub {
                        if is_playable_video_item(&f) {
                            videos.push((dir_fid.clone(), f));
                        } else if is_dir_item(&f) {
                            if let Some(fid) = f.get("fid").and_then(|v| v.as_str()) {
                                let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                dirs_l2.push((fid.to_string(), name));
                            }
                        }
                    }
                }
                if done_scanning(&videos) {
                    break;
                }
            }
            if !done_scanning(&videos) {
                sort_dirs_priority(&mut dirs_l2);
                let mut dirs_l3: Vec<(String, String)> = Vec::new();
                for (dir_fid, _) in dirs_l2.into_iter().take(8) {
                    if let Ok(sub) = self
                        .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &dir_fid)
                        .await
                    {
                        for f in sub {
                            if is_playable_video_item(&f) {
                                videos.push((dir_fid.clone(), f));
                            } else if is_dir_item(&f) {
                                if let Some(fid) = f.get("fid").and_then(|v| v.as_str()) {
                                    let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                    dirs_l3.push((fid.to_string(), name));
                                }
                            }
                        }
                    }
                    if done_scanning(&videos) {
                        break;
                    }
                }
                if !done_scanning(&videos) {
                    sort_dirs_priority(&mut dirs_l3);
                    for (dir_fid, _) in dirs_l3.into_iter().take(6) {
                        if let Ok(sub) = self
                            .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &dir_fid)
                            .await
                        {
                            for f in sub {
                                if is_playable_video_item(&f) {
                                    videos.push((dir_fid.clone(), f));
                                }
                            }
                        }
                        if done_scanning(&videos) {
                            break;
                        }
                    }
                }
            }
        }

        let (parent_dir_fid, share_fid, share_fid_token, file_name, episodes_found) =
            if let Some(ov_fid) = ov.file_id.as_deref().filter(|s| !s.trim().is_empty()) {
                (
                    ov.parent_dir_fid
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("0")
                        .to_string(),
                    ov_fid.trim().to_string(),
                    ov.file_token.clone().unwrap_or_default(),
                    ov.file_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(title)
                        .to_string(),
                    1usize,
                )
            } else {
                let (pdir, video_item) = pick_best_video_for_episode(&videos, episode)
                    .ok_or_else(|| "该网盘分享中未找到可播放视频文件（可能为压缩包或空目录）".to_string())?;
                (
                    pdir.to_string(),
                    video_item.get("fid").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    video_item
                        .get("share_fid_token")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    video_item
                        .get("file_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(title)
                        .to_string(),
                    videos.len(),
                )
            };
        if share_fid.is_empty() {
            return Err("分享文件缺少 fid".to_string());
        }

        // Step 3: Ensure temporary folder exists in user's empty drive
        let temp_dir_fid = self
            .ensure_quark_uc_temp_folder(api_base, origin, &referer, &drive.credential, temp_folder_name)
            .await?;

        // Step 4: Save file into temporary folder
        let save_resp: Value = self
            .http
            .post(format!("{api_base}/share/sharepage/save?pr=ucpro&fr=pc"))
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({
                "fid_list": [share_fid],
                "fid_token_list": [share_fid_token],
                "to_pdir_fid": temp_dir_fid,
                "pwd_id": pwd_id,
                "stoken": stoken,
                "pdir_fid": parent_dir_fid,
                "scene": "link"
            }))
            .send()
            .await
            .map_err(|e| format!("临时转存失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("临时转存响应解析失败: {e}"))?;

        if save_resp.get("code").and_then(|c| c.as_i64()).unwrap_or(0) != 0 {
            let msg = save_resp.get("message").and_then(|v| v.as_str()).unwrap_or("网盘拒绝转存（请检查 Cookie 登录态或空间容量）");
            return Err(format!("临时转存失败: {msg}"));
        }

        let task_id = save_resp
            .pointer("/data/task_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // Poll save task up to 10 times (4s total) to get newly saved file fid
        let mut saved_fid = save_resp
            .pointer("/data/save_as/save_as_top_fids/0")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if saved_fid.is_empty() && !task_id.is_empty() {
            for retry in 0..10 {
                tokio::time::sleep(Duration::from_millis(400)).await;
                if let Ok(t_resp) = self
                    .http
                    .get(format!("{api_base}/task?pr=ucpro&fr=pc&task_id={task_id}&retry_index={retry}"))
                    .header("Cookie", &drive.credential)
                    .header("Origin", origin)
                    .header("Referer", &referer)
                    .send()
                    .await
                {
                    if let Ok(tv) = t_resp.json::<Value>().await {
                        if let Some(fid) = tv
                            .pointer("/data/save_as/save_as_top_fids/0")
                            .and_then(|v| v.as_str())
                        {
                            saved_fid = fid.to_string();
                            break;
                        }
                        if tv.pointer("/data/status").and_then(|v| v.as_i64()) == Some(3) {
                            let emsg = tv.pointer("/data/message").and_then(|v| v.as_str()).unwrap_or("网盘容量不足或单日转存受限");
                            return Err(format!("临时转存失败: {emsg}"));
                        }
                    }
                }
            }
        }
        if saved_fid.is_empty() {
            return Err("网盘临时转存等待超时，请确认网盘 Cookie 有效且容量充足".to_string());
        }

        // Record temp transfer for automatic cleanup when playback ends!
        if let Ok(mut ledger) = self.temp_transfers.write() {
            ledger.push(TempTransferRecord {
                id: format!("tmp:{}", now_ms()),
                provider: drive.provider.clone(),
                drive_id: drive.id.clone(),
                file_id: saved_fid.clone(),
                title: file_name.clone(),
                created_at_ms: now_ms(),
            });
        }

        // Step 5: Concurrently fetch BOTH raw lossless download URL (using QUARK_PC_UA to bypass 100MB web limit!)
        // AND browser-safe 4K HLS v2/play stream!
        let dl_fut = self
            .http
            .post(format!("{api_base}/file/download?pr=ucpro&fr=pc"))
            .header("User-Agent", QUARK_PC_UA)
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({ "fids": [saved_fid] }))
            .send();

        let hls_fut = self
            .http
            .post(format!("{api_base}/file/v2/play?pr=ucpro&fr=pc"))
            .header("User-Agent", QUARK_PC_UA)
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({
                "fid": saved_fid,
                "resolutions": "normal,low,high,super,2k,4k",
                "supports": "fmp4,m3u8"
            }))
            .send();

        let (dl_res, hls_res) = tokio::join!(dl_fut, hls_fut);

        let mut direct_url: Option<String> = None;
        let mut dl_err_msg = String::new();
        if let Ok(r) = dl_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(u) = v.pointer("/data/0/download_url").and_then(|s| s.as_str()).filter(|s| !s.is_empty()) {
                    direct_url = Some(u.to_string());
                } else if let Some(m) = v.get("message").and_then(|s| s.as_str()) {
                    dl_err_msg = m.to_string();
                }
            }
        }

        let mut hls_url: Option<String> = None;
        let mut hls_res_label = String::new();
        if let Ok(r) = hls_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(list) = v.pointer("/data/video_list").and_then(|x| x.as_array()) {
                    let rank = |res_name: &str| -> i32 {
                        match res_name.to_ascii_lowercase().as_str() {
                            "4k" => 60,
                            "2k" => 50,
                            "super" => 40,
                            "high" => 30,
                            "low" => 20,
                            "normal" => 10,
                            _ => 5,
                        }
                    };
                    let mut best: Option<(i32, String, String)> = None;
                    for item in list {
                        let url = item
                            .pointer("/video_info/url")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .trim();
                        if url.is_empty() {
                            continue;
                        }
                        let rname = item
                            .get("resolution")
                            .and_then(|s| s.as_str())
                            .unwrap_or("high");
                        let sc = rank(rname);
                        if best.as_ref().map(|(b, _, _)| sc > *b).unwrap_or(true) {
                            best = Some((sc, rname.to_string(), url.to_string()));
                        }
                    }
                    if let Some((_, rlbl, u)) = best {
                        hls_res_label = rlbl;
                        hls_url = Some(u);
                    }
                }
            }
        }

        let lower_name = file_name.to_ascii_lowercase();
        let is_browser_native_mp4 = lower_name.ends_with(".mp4") || lower_name.ends_with(".m4v") || lower_name.ends_with(".webm");
        let is_ddp_or_mkv = is_audio_risk_filename(&file_name);
        let prefer_safe_hls = !is_browser_native_mp4 || is_ddp_or_mkv || ov.client_mode.as_deref() == Some("mobile");

        let (chosen_url, is_hls) = if prefer_safe_hls && hls_url.is_some() {
            (hls_url.clone().unwrap(), true)
        } else if let Some(du) = direct_url.clone() {
            (du, false)
        } else if let Some(hu) = hls_url.clone() {
            (hu, true)
        } else {
            return Err(if dl_err_msg.is_empty() {
                "获取网盘播放直链失败（Cookie 可能已过期，请重新复制网盘 Cookie）".to_string()
            } else {
                format!("获取网盘播放直链失败: {dl_err_msg}")
            });
        };
        let needs_native_audio = !is_hls && is_ddp_or_mkv;

        Ok(json!({
            "ok": true,
            "provider": drive.provider,
            "file_name": file_name,
            "temp_file_id": saved_fid,
            "stream_url": chosen_url,
            "raw_download_url": direct_url,
            "hls_url": hls_url,
            "hls_resolution": hls_res_label,
            "is_hls": is_hls,
            "needs_native_audio": needs_native_audio,
            "episodes_found": episodes_found,
            "headers": {
                "Cookie": drive.credential,
                "Origin": origin,
                "Referer": referer,
                "User-Agent": QUARK_PC_UA
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn ensure_quark_uc_temp_folder(
        &self,
        api_base: &str,
        origin: &str,
        referer: &str,
        cookie: &str,
        folder_name: &str,
    ) -> Result<String, String> {
        let list_resp: Value = self
            .http
            .get(format!("{api_base}/file/sort?pr=ucpro&fr=pc&pdir_fid=0&_page=1&_size=100"))
            .header("Cookie", cookie)
            .header("Origin", origin)
            .header("Referer", referer)
            .send()
            .await
            .map_err(|e| format!("读取网盘根目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("根目录响应解析失败: {e}"))?;

        if list_resp.get("code").and_then(|c| c.as_i64()).unwrap_or(0) != 0 {
            let msg = list_resp.get("message").and_then(|v| v.as_str()).unwrap_or("网盘 Cookie 无效或已过期");
            return Err(format!("读取网盘失败: {msg}"));
        }

        if let Some(items) = list_resp.pointer("/data/list").and_then(|v| v.as_array()) {
            for it in items {
                let is_dir = it.get("dir").and_then(|v| v.as_bool()).unwrap_or(false);
                let name = it.get("file_name").and_then(|v| v.as_str()).unwrap_or("");
                if is_dir && name == folder_name {
                    if let Some(fid) = it.get("fid").and_then(|v| v.as_str()) {
                        return Ok(fid.to_string());
                    }
                }
            }
        }

        let mk_resp: Value = self
            .http
            .post(format!("{api_base}/file?pr=ucpro&fr=pc"))
            .header("Cookie", cookie)
            .header("Origin", origin)
            .header("Referer", referer)
            .json(&json!({
                "pdir_fid": "0",
                "file_name": folder_name,
                "dir_path": "",
                "dir_init_lock": false
            }))
            .send()
            .await
            .map_err(|e| format!("创建临时目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("创建目录响应解析失败: {e}"))?;

        mk_resp
            .pointer("/data/fid")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| "无法创建网盘临时目录（请检查 Cookie 是否有效）".to_string())
    }

    /// Deletes all tracked temporary cloud drive files so the user's empty drive never fills up.
    pub async fn cleanup_temp_transfers(&self) -> Value {
        let records: Vec<TempTransferRecord> = {
            let Ok(mut ledger) = self.temp_transfers.write() else {
                return json!({ "ok": false, "cleaned": 0 });
            };
            std::mem::take(&mut *ledger)
        };
        let cfg = self.snapshot().pansou;
        let mut cleaned = 0usize;
        let mut failed = 0usize;

        for rec in records {
            let Some(drive) = cfg.drives.iter().find(|d| d.id == rec.drive_id) else {
                continue;
            };
            let ok = if drive.provider == "aliyun" {
                let mut parts = rec.file_id.splitn(2, '|');
                let did = parts.next().unwrap_or("");
                let fid = parts.next().unwrap_or("");
                if let Ok(tok_r) = self
                    .http
                    .post("https://auth.alipan.com/v2/account/token")
                    .json(&json!({ "grant_type": "refresh_token", "refresh_token": drive.credential.trim() }))
                    .send()
                    .await
                {
                    if let Ok(tv) = tok_r.json::<Value>().await {
                        if let Some(at) = tv.get("access_token").and_then(|v| v.as_str()) {
                            self.http
                                .post("https://api.alipan.com/v2/recyclebin/trash")
                                .header("Authorization", format!("Bearer {at}"))
                                .json(&json!({ "drive_id": did, "file_id": fid }))
                                .send()
                                .await
                                .map(|r| r.status().is_success())
                                .unwrap_or(false)
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else if drive.provider == "baidu" {
                self.http
                    .post("https://pan.baidu.com/api/filemanager?opera=delete&async=0&channel=chunlei&web=1&clienttype=0")
                    .header("Cookie", &drive.credential)
                    .header("Referer", "https://pan.baidu.com/disk/main")
                    .form(&[("filelist", json!([rec.file_id]).to_string())])
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false)
            } else {
                let is_uc = drive.provider == "uc";
                let api_base = if is_uc {
                    "https://pc-api.uc.cn/1/clouddrive"
                } else {
                    "https://drive-pc.quark.cn/1/clouddrive"
                };
                let referer = if is_uc {
                    "https://drive.uc.cn/"
                } else {
                    "https://pan.quark.cn/"
                };
                self.http
                    .post(format!("{api_base}/file/delete?pr=ucpro&fr=pc"))
                    .header("Cookie", &drive.credential)
                    .header("Referer", referer)
                    .json(&json!({
                        "action_type": 2,
                        "filelist": [rec.file_id],
                        "exclude_fids": []
                    }))
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false)
            };
            if ok {
                cleaned += 1;
            } else {
                failed += 1;
            }
        }
        json!({ "ok": true, "cleaned": cleaned, "failed": failed })
    }

    // ======================== Route B: Stremio Addons & Local rqbit Magnet Streaming ========================

    pub async fn query_stremio_streams(&self, media_kind: &str, item_id: &str) -> Vec<PremiumStreamItem> {
        let addons: Vec<SavedStremioAddon> = self
            .snapshot()
            .stremio_magnet
            .addons
            .into_iter()
            .filter(|a| a.enabled)
            .collect();
        if addons.is_empty() || item_id.trim().is_empty() {
            return Vec::new();
        }
        let stremio_type = match media_kind {
            "series" | "anime" | "variety" => "series",
            _ => "movie",
        };
        let mut futs = Vec::new();
        for addon in addons {
            let mt = stremio_type.to_string();
            let iid = item_id.to_string();
            futs.push(async move {
                let mut out = Vec::new();
                let Ok(client) = StremioAddonClient::from_manifest_url(&addon.manifest_url) else {
                    return out;
                };
                let Ok(cands) = client.fetch_streams(&addon.id, &mt, &iid).await else {
                    return out;
                };
                for c in cands.into_iter().take(6) {
                    let is_http = c.url.starts_with("http://") || c.url.starts_with("https://");
                    let is_magnet = c.url.starts_with("magnet:");
                    if !is_http && !is_magnet {
                        continue;
                    }
                    let (q_tag, q_score) = classify_quality_tag(&c.label);
                    out.push(PremiumStreamItem {
                        channel: if is_http { "stremio".into() } else { "magnet".into() },
                        label: format!("{} · {}", addon.name, c.label.chars().take(36).collect::<String>()),
                        quality: format!("{q_tag} · 无水印"),
                        url: if is_http { c.url.clone() } else { String::new() },
                        playable_immediately: is_http,
                        share_url: None,
                        passcode: None,
                        provider: Some(addon.id.clone()),
                        magnet: if is_magnet { Some(c.url) } else { None },
                        score: (if is_http { 920 } else { 840 }) + q_score,
                    });
                }
                out
            });
        }

        let mut all = Vec::new();
        for batch in futures_util::future::join_all(futs).await {
            all.extend(batch);
        }
        all
    }

    pub async fn probe_rqbit(&self, custom_url: Option<&str>) -> Value {
        let base = custom_url
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .unwrap_or_else(|| self.snapshot().stremio_magnet.rqbit_url);
        let started = Instant::now();
        match self
            .http
            .get(format!("{base}/torrents"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let count = resp
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| v.get("torrents").and_then(|t| t.as_array()).map(|a| a.len()))
                    .unwrap_or(0);
                json!({
                    "ok": true,
                    "online": true,
                    "url": base,
                    "latency_ms": started.elapsed().as_millis() as u64,
                    "active_torrents": count,
                })
            }
            Ok(resp) => json!({
                "ok": false,
                "online": false,
                "url": base,
                "error": format!("HTTP {}", resp.status().as_u16()),
            }),
            Err(e) => json!({
                "ok": false,
                "online": false,
                "url": base,
                "error": format!("未检测到本地 rqbit 服务（{e}）"),
            }),
        }
    }

    /// Ensures local `rqbit` daemon is running if configured on localhost, auto-spawning from
    /// `%LOCALAPPDATA%\Biro\tools\rqbit.exe` (or sibling binary / PATH) so magnet streaming self-heals.
    async fn ensure_rqbit_running(&self, base: &str) -> Result<(), String> {
        if self
            .http
            .get(format!("{base}/torrents"))
            .timeout(Duration::from_millis(1200))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            return Ok(());
        }

        let is_local = base.contains("127.0.0.1") || base.contains("localhost");
        if !is_local {
            return Err(format!("无法连接远程 rqbit 服务 ({base})，请检查服务是否在线"));
        }

        let listen_addr = reqwest::Url::parse(base)
            .ok()
            .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
            .unwrap_or_else(|| "127.0.0.1:3030".to_string());

        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit.exe"));
            candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("rqbit.exe"));
                candidates.push(dir.join("tools").join("rqbit.exe"));
                candidates.push(dir.join("rqbit"));
            }
        }
        candidates.push(PathBuf::from(if cfg!(windows) { "rqbit.exe" } else { "rqbit" }));

        let bin = candidates
            .into_iter()
            .find(|p| p.components().count() == 1 || p.is_file())
            .ok_or_else(|| "未检测到本机 rqbit 引擎，请在「我的 → 扩展源与磁力」配置 rqbit".to_string())?;

        let cache_dir = std::env::temp_dir().join("biro_rqbit_stream");
        let _ = std::fs::create_dir_all(&cache_dir);

        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("--http-api-listen-addr")
            .arg(&listen_addr)
            .arg("server")
            .arg("start")
            .arg("--disable-persistence")
            .arg(&cache_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = cmd.spawn();

        for _ in 0..15 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if self
                .http
                .get(format!("{base}/torrents"))
                .timeout(Duration::from_millis(800))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
            {
                return Ok(());
            }
        }
        Err(format!("本机 rqbit 引擎未能启动（{base}），请检查防火墙或端口占用"))
    }

    /// Starts streaming a magnet link through local `rqbit` HTTP Range streaming server (PC Desktop).
    pub async fn start_rqbit_magnet_stream(&self, magnet_url: &str) -> Result<Value, String> {
        let cfg = self.snapshot().stremio_magnet;
        if !cfg.rqbit_enabled {
            return Err("尚未启用本地 rqbit 磁力边下边播引擎，请前往「我的 → 扩展源与磁力」开启".to_string());
        }
        let base = cfg.rqbit_url.trim_end_matches('/');
        self.ensure_rqbit_running(base).await?;

        // Enrich bare magnet links with public trackers so rqbit resolves metadata in 1-3s instead of waiting on cold DHT
        let mut enriched_magnet = magnet_url.trim().to_string();
        if enriched_magnet.starts_with("magnet:?") && !enriched_magnet.contains("&tr=") {
            for tr in [
                "udp://tracker.opentrackr.org:1337/announce",
                "udp://open.stealth.si:80/announce",
                "udp://tracker.torrent.eu.org:451/announce",
                "udp://exodus.desync.com:6969/announce",
                "http://tracker.opentrackr.org:1337/announce",
            ] {
                enriched_magnet.push_str("&tr=");
                enriched_magnet.push_str(&urlencoding_simple(tr));
            }
        }

        let add_resp: Value = self
            .http
            .post(format!("{base}/torrents?overwrite=true"))
            .timeout(Duration::from_secs(28))
            .body(enriched_magnet)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "该磁力种子元数据获取超时（做种人数偏少或网络受限），已自动尝试切换其他 4K 线路".to_string()
                } else {
                    format!("提交磁力任务到 rqbit 失败: {e}")
                }
            })?
            .error_for_status()
            .map_err(|e| format!("rqbit 拒绝该磁力链接: {e}"))?
            .json()
            .await
            .map_err(|e| format!("解析 rqbit 任务失败: {e}"))?;

        let torrent_id = add_resp
            .get("id")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "rqbit 未返回任务 ID".to_string())?;

        // Find largest video file inside torrent (poll briefly if magnet metadata is still resolving)
        let mut files = add_resp
            .pointer("/details/files")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if files.is_empty() {
            for _ in 0..10 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if let Ok(r) = self
                    .http
                    .get(format!("{base}/torrents/{torrent_id}"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    if let Ok(v) = r.json::<Value>().await {
                        if let Some(arr) = v.get("files").and_then(|x| x.as_array()) {
                            if !arr.is_empty() {
                                files = arr.clone();
                                break;
                            }
                        }
                    }
                }
            }
        }
        let (file_idx, file_name) = files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let n = f.get("name").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase();
                n.ends_with(".mp4") || n.ends_with(".mkv") || n.ends_with(".webm") || n.ends_with(".mov") || n.ends_with(".ts")
            })
            .max_by_key(|(_, f)| f.get("length").and_then(|v| v.as_u64()).unwrap_or(0))
            .map(|(i, f)| (i, f.get("name").and_then(|v| v.as_str()).unwrap_or("video").to_string()))
            .unwrap_or((0, "video".to_string()));

        if let Ok(mut list) = self.active_torrents.write() {
            list.push((base.to_string(), torrent_id));
        }

        let stream_url = format!("{base}/torrents/{torrent_id}/stream/{file_idx}");
        Ok(json!({
            "ok": true,
            "torrent_id": torrent_id,
            "file_idx": file_idx,
            "file_name": file_name,
            "stream_url": stream_url,
            "is_hls": false,
        }))
    }

    pub async fn cleanup_rqbit_torrents(&self) -> Value {
        let items: Vec<(String, u64)> = {
            let Ok(mut list) = self.active_torrents.write() else {
                return json!({ "ok": false, "removed": 0 });
            };
            std::mem::take(&mut *list)
        };
        let mut removed = 0usize;
        for (base, tid) in items {
            if self
                .http
                .post(format!("{base}/torrents/{tid}/delete"))
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
            {
                removed += 1;
            }
        }
        json!({ "ok": true, "removed": removed })
    }

    // ======================== Unified Cross-Channel 4K Stream Fusion ========================

    /// Resolves a title to an IMDb ID (`tt...`) via Stremio's free official Cinemeta catalog (cached 1h),
    /// so Stremio addons (Torrentio / MediaFusion / Comet) automatically work for EVERY Douban/VOD title!
    async fn resolve_imdb_id_for_title(&self, title: &str, kind: &str) -> Option<String> {
        let clean = normalize_search_title(title);
        if clean.is_empty() {
            return None;
        }
        let stremio_type = match kind {
            "series" | "anime" | "variety" => "series",
            _ => "movie",
        };
        let key = format!("{}:{}", stremio_type, clean.to_ascii_lowercase());
        if let Ok(cache) = self.imdb_cache.read() {
            if let Some((ts, cached)) = cache.get(&key) {
                if ts.elapsed() < Duration::from_secs(3600) {
                    return cached.clone();
                }
            }
        }
        let url = format!(
            "https://v3-cinemeta.strem.io/catalog/{}/top/search={}.json",
            stremio_type,
            urlencoding_simple(&clean)
        );
        let found = match self.http.get(&url).timeout(Duration::from_secs(4)).send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| {
                    v.get("metas")
                        .and_then(|m| m.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|first| first.get("imdb_id").or_else(|| first.get("id")))
                        .and_then(|id| id.as_str())
                        .filter(|s| s.starts_with("tt"))
                        .map(|s| s.to_string())
                }),
            _ => None,
        };
        if let Ok(mut cache) = self.imdb_cache.write() {
            if cache.len() > 200 {
                cache.clear();
            }
            cache.insert(key, (Instant::now(), found.clone()));
        }
        found
    }

    /// Scrapes poster, backdrop, rating, year, genres & synopsis for a title via Douban Suggest + Cinemeta (1h cached).
    pub async fn scrape_title_metadata(&self, raw_title: &str) -> Option<ScrapedMediaMeta> {
        let clean = extract_clean_media_title(raw_title);
        if clean.is_empty() {
            return None;
        }
        let cache_key = clean.to_ascii_lowercase();
        if let Ok(cache) = self.meta_cache.read() {
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(3600) {
                    return cached.clone();
                }
            }
        }

        let enc = urlencoding_simple(&clean);
        let douban_fut = async {
            let url = format!("https://movie.douban.com/j/subject_suggest?q={enc}");
            let resp = self
                .http
                .get(&url)
                .header("Referer", "https://movie.douban.com/")
                .timeout(Duration::from_millis(3200))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let arr: Value = resp.json().await.ok()?;
            let first = arr.as_array()?.first()?.clone();
            let title = first.get("title").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let img = first
                .get("img")
                .and_then(|v| v.as_str())
                .filter(|s| s.starts_with("http"))
                .map(ToString::to_string);
            let year = first
                .get("year")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let sub = first
                .get("sub_title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let kind = match first.get("type").and_then(|v| v.as_str()).unwrap_or("movie") {
                "tv" => "series",
                _ => "movie",
            }
            .to_string();
            Some((title, img, year, sub, kind))
        };

        // Bangumi excels at resolving English/Romaji anime & donghua scene filenames (e.g. "Renegade Immortal" -> "仙逆")
        let bangumi_fut = async {
            let url = format!("https://api.bgm.tv/search/subject/{enc}?responseGroup=small&max_results=3");
            let resp = self
                .http
                .get(&url)
                .header("User-Agent", "BiroCinema/1.0 (https://github.com/Bireo/Biro)")
                .timeout(Duration::from_millis(3200))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let v: Value = resp.json().await.ok()?;
            let list = v.get("list")?.as_array()?;
            let picked = list
                .iter()
                .find(|it| {
                    let t = it.get("type").and_then(|x| x.as_u64()).unwrap_or(0);
                    t == 2 || t == 6
                })
                .or_else(|| list.first())?;
            let name_cn = picked.get("name_cn").and_then(|x| x.as_str()).unwrap_or("").trim();
            let name_orig = picked.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
            let title = if !name_cn.is_empty() {
                name_cn.to_string()
            } else {
                name_orig.to_string()
            };
            if title.is_empty() {
                return None;
            }
            let img = picked
                .pointer("/images/large")
                .or_else(|| picked.pointer("/images/common"))
                .and_then(|x| x.as_str())
                .filter(|s| s.starts_with("http"))
                .map(|s| s.replacen("http://", "https://", 1));
            let bgm_type = picked.get("type").and_then(|x| x.as_u64()).unwrap_or(2);
            let kind = if bgm_type == 2 { "anime" } else { "series" }.to_string();
            let air_year = picked
                .get("air_date")
                .and_then(|x| x.as_str())
                .filter(|s| s.len() >= 4)
                .map(|s| s[..4].to_string());
            Some((title, img, air_year, kind))
        };

        let cinemeta_fut = async {
            for stype in ["series", "movie"] {
                let url = format!("https://v3-cinemeta.strem.io/catalog/{stype}/top/search={enc}.json");
                let Ok(resp) = self.http.get(&url).timeout(Duration::from_millis(3200)).send().await else {
                    continue;
                };
                if !resp.status().is_success() {
                    continue;
                }
                let Ok(v) = resp.json::<Value>().await else {
                    continue;
                };
                let Some(first) = v.get("metas").and_then(|m| m.as_array()).and_then(|a| a.first()) else {
                    continue;
                };
                let title = first.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let poster = first
                    .get("poster")
                    .and_then(|x| x.as_str())
                    .filter(|s| s.starts_with("http"))
                    .map(ToString::to_string);
                let backdrop = first
                    .get("background")
                    .and_then(|x| x.as_str())
                    .filter(|s| s.starts_with("http"))
                    .map(ToString::to_string);
                let rating = first
                    .get("imdbRating")
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|&r| r > 0.0 && r <= 10.0);
                let year = first
                    .get("releaseInfo")
                    .and_then(|x| x.as_str())
                    .map(|s| s.chars().take(4).collect::<String>())
                    .filter(|s| s.len() == 4);
                let genres: Vec<String> = first
                    .get("genres")
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|g| g.as_str().map(ToString::to_string)).take(3).collect())
                    .unwrap_or_default();
                let overview = first
                    .get("description")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let imdb_id = first
                    .get("imdb_id")
                    .or_else(|| first.get("id"))
                    .and_then(|x| x.as_str())
                    .filter(|s| s.starts_with("tt"))
                    .map(ToString::to_string);
                return Some(ScrapedMediaMeta {
                    title,
                    poster_url: poster,
                    backdrop_url: backdrop,
                    rating,
                    year,
                    genres,
                    overview,
                    kind: if stype == "series" { "series".into() } else { "movie".into() },
                    imdb_id,
                });
            }
            None
        };

        let (db, bgm, cm) = tokio::join!(douban_fut, bangumi_fut, cinemeta_fut);
        let mut merged = match (db, cm) {
            (Some((db_title, db_img, db_year, db_sub, db_kind)), Some(mut cm_meta)) => {
                if !db_title.is_empty() {
                    cm_meta.title = db_title;
                }
                if cm_meta.poster_url.is_none() || db_img.is_some() {
                    cm_meta.poster_url = db_img.or(cm_meta.poster_url);
                }
                if cm_meta.year.is_none() {
                    cm_meta.year = db_year;
                }
                if cm_meta.overview.is_empty() && !db_sub.is_empty() {
                    cm_meta.overview = format!("别名 / 原名：{db_sub}");
                }
                if cm_meta.kind == "movie" && db_kind == "series" {
                    cm_meta.kind = db_kind;
                }
                Some(cm_meta)
            }
            (Some((db_title, db_img, db_year, db_sub, db_kind)), None) => Some(ScrapedMediaMeta {
                title: if db_title.is_empty() { clean.clone() } else { db_title },
                poster_url: db_img,
                backdrop_url: None,
                rating: None,
                year: db_year,
                genres: Vec::new(),
                overview: if db_sub.is_empty() {
                    String::new()
                } else {
                    format!("原名：{db_sub}")
                },
                kind: db_kind,
                imdb_id: None,
            }),
            (None, Some(cm_meta)) => Some(cm_meta),
            (None, None) => None,
        };

        // Fuse Bangumi Chinese title + cover art when Douban missed an English/Romaji title (e.g. Renegade Immortal -> 仙逆)
        if let Some((bgm_title, bgm_img, bgm_year, bgm_kind)) = bgm {
            let bgm_has_cjk = bgm_title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            match merged.as_mut() {
                Some(m) => {
                    let cur_has_cjk = m.title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
                    if !cur_has_cjk && bgm_has_cjk {
                        m.title = bgm_title;
                        m.kind = bgm_kind;
                    }
                    if m.poster_url.is_none() {
                        m.poster_url = bgm_img;
                    }
                    if m.year.is_none() {
                        m.year = bgm_year;
                    }
                }
                None => {
                    merged = Some(ScrapedMediaMeta {
                        title: bgm_title,
                        poster_url: bgm_img,
                        backdrop_url: None,
                        rating: None,
                        year: bgm_year,
                        genres: Vec::new(),
                        overview: String::new(),
                        kind: bgm_kind,
                        imdb_id: None,
                    });
                }
            }
        }

        if let Ok(mut cache) = self.meta_cache.write() {
            if cache.len() > 256 {
                cache.clear();
            }
            cache.insert(cache_key, (Instant::now(), merged.clone()));
        }
        merged
    }

    /// Universal metadata parser & auto-scraper for ANY media source (PanSou cloud share, Magnet/Stremio,
    /// Emby/Jellyfin, WebDAV/AList, local files, or VOD) while preserving all source/resolution/HDR/codec badges.
    pub async fn resolve_universal_media(
        &self,
        input: &ResolveMediaInput,
        catalog_hint: Option<&WebMediaCard>,
    ) -> ResolvedMediaMeta {
        let primary_raw = if !input.file_name.trim().is_empty() {
            input.file_name.trim()
        } else if !input.raw_title.trim().is_empty() {
            input.raw_title.trim()
        } else {
            input.share_title.trim()
        };
        let combined_raw = [
            input.share_title.trim(),
            input.raw_title.trim(),
            input.file_name.trim(),
            input.quality_hint.trim(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

        let parsed_file = parse_media_filename(primary_raw);
        let parsed_share = if !input.share_title.trim().is_empty() {
            Some(parse_media_filename(input.share_title.trim()))
        } else {
            None
        };
        let parsed_raw = if !input.raw_title.trim().is_empty() && input.raw_title.trim() != primary_raw {
            Some(parse_media_filename(input.raw_title.trim()))
        } else {
            None
        };

        // Pick best clean title candidate (prefer CJK clean title if available, else English scene title)
        let mut candidates: Vec<String> = Vec::new();
        for src in [
            input.share_title.trim(),
            input.raw_title.trim(),
            input.file_name.trim(),
        ] {
            if !src.is_empty() {
                let c = extract_clean_media_title(src);
                if !c.is_empty() && !candidates.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
                    candidates.push(c);
                }
            }
        }
        if !parsed_file.clean_title.is_empty()
            && !candidates.iter().any(|x| x.eq_ignore_ascii_case(&parsed_file.clean_title))
        {
            candidates.push(parsed_file.clean_title.clone());
        }

        let best_query = candidates
            .iter()
            .find(|c| c.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)))
            .or_else(|| candidates.first())
            .cloned()
            .unwrap_or_else(|| primary_raw.to_string());

        let original_en = candidates
            .iter()
            .find(|c| !c.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)))
            .cloned();

        let season = parsed_file
            .season
            .or_else(|| parsed_raw.as_ref().and_then(|p| p.season))
            .or_else(|| parsed_share.as_ref().and_then(|p| p.season));
        let episode = parsed_file
            .episode
            .or_else(|| parsed_raw.as_ref().and_then(|p| p.episode))
            .or_else(|| parsed_share.as_ref().and_then(|p| p.episode));
        let episode_label = if let Some(ep) = episode {
            if let Some(s) = season {
                if s > 1 {
                    format!("第{s}季 第{ep}集")
                } else {
                    format!("第{ep}集")
                }
            } else {
                format!("第{ep}集")
            }
        } else {
            extract_episode_span_badge(&combined_raw).unwrap_or_default()
        };

        let mut year = parsed_file
            .year
            .or_else(|| parsed_raw.as_ref().and_then(|p| p.year))
            .or_else(|| parsed_share.as_ref().and_then(|p| p.year))
            .map(|y| y.to_string());

        let mut kind = match parsed_file.inferred_kind {
            MediaKind::Anime => "anime",
            MediaKind::Series => "series",
            MediaKind::Variety => "variety",
            _ => "movie",
        }
        .to_string();

        // Build preserved source label, quality tag, and concise technical badges
        let source_label = infer_source_label(&input.source_kind, &input.provider, &input.id, &input.url);
        let (quality_tag, spec_badges) =
            extract_preserved_spec_badges(&combined_raw, &parsed_file.specs, &source_label);

        let mut title = best_query.clone();
        let mut poster_url: Option<String> = None;
        let mut backdrop_url: Option<String> = None;
        let mut rating: Option<f32> = None;
        let mut genres: Vec<String> = Vec::new();
        let mut overview = String::new();
        let mut imdb_id: Option<String> = None;
        let mut matched_card_id: Option<String> = None;

        if let Some(c) = catalog_hint {
            if !c.title.trim().is_empty() {
                title = c.title.clone();
            }
            poster_url = c.poster_url.clone();
            backdrop_url = c.backdrop_url.clone();
            rating = c.rating;
            if c.year.is_some() {
                year = c.year.clone();
            }
            genres = c.genres.clone();
            overview = c.overview.clone();
            kind = c.kind.clone();
            matched_card_id = Some(c.id.clone());
        }

        // Scrape online metadata whenever poster/backdrop or CJK title is still missing
        let needs_scrape = poster_url.is_none()
            || backdrop_url.is_none()
            || !title.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
        if needs_scrape && !best_query.trim().is_empty() {
            if let Some(sc) = self.scrape_title_metadata(&best_query).await {
                let sc_has_cjk = sc.title.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
                let cur_has_cjk = title.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
                if !sc.title.is_empty() && (matched_card_id.is_none() || (!cur_has_cjk && sc_has_cjk)) {
                    title = sc.title;
                }
                if poster_url.is_none() {
                    poster_url = sc.poster_url;
                }
                if backdrop_url.is_none() {
                    backdrop_url = sc.backdrop_url;
                }
                if rating.is_none() {
                    rating = sc.rating;
                }
                if year.is_none() {
                    year = sc.year;
                }
                if genres.is_empty() {
                    genres = sc.genres;
                }
                if overview.is_empty() {
                    overview = sc.overview;
                }
                if imdb_id.is_none() {
                    imdb_id = sc.imdb_id;
                }
                if kind == "movie" && sc.kind != "movie" {
                    kind = sc.kind;
                }
            }
        }

        if backdrop_url.is_none() {
            backdrop_url = poster_url.clone();
        }

        ResolvedMediaMeta {
            title,
            original_title: original_en,
            raw_name: primary_raw.to_string(),
            kind,
            year,
            season,
            episode,
            episode_label,
            poster_url,
            backdrop_url,
            rating,
            genres,
            overview,
            imdb_id,
            matched_card_id,
            source_label,
            quality_tag,
            spec_badges,
        }
    }

    /// Automatically scrapes & fuses real posters, clean titles, ratings, years, genres, synopses & rankings
    /// onto every PanSou / Emby / Stremio Hub search hit, matching existing VOD/Douban cards first (0ms)
    /// and falling back to Douban Suggest + Cinemeta when needed.
    pub async fn enrich_hub_search_with_metadata(
        &self,
        query: &str,
        results: &mut [WebMediaCard],
        hub: &mut Value,
    ) {
        let q_clean = extract_clean_media_title(query);
        let q_low = q_clean.to_ascii_lowercase();

        // Find best primary card from existing VOD/Douban results for instant 0ms metadata fusion
        let find_card_match = |clean_name: &str, cards: &[WebMediaCard]| -> Option<usize> {
            let needle = clean_name.to_ascii_lowercase();
            if needle.is_empty() {
                return None;
            }
            // Exact normalized match first
            if let Some((idx, _)) = cards.iter().enumerate().find(|(_, c)| {
                let ct = normalize_search_title(&c.title).to_ascii_lowercase();
                ct == needle || c.title.to_ascii_lowercase() == needle
            }) {
                return Some(idx);
            }
            // Substring match weighted by rating & poster presence
            cards
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    let ct = normalize_search_title(&c.title).to_ascii_lowercase();
                    (!ct.is_empty() && (ct.contains(&needle) || needle.contains(&ct)))
                        || c.original_title
                            .as_deref()
                            .map(|o| o.to_ascii_lowercase().contains(&needle))
                            .unwrap_or(false)
                })
                .max_by(|(_, a), (_, b)| {
                    let sa = (if a.poster_url.is_some() { 20 } else { 0 })
                        + (a.rating.unwrap_or(0.0) * 10.0) as i32
                        + (if a.overview.chars().count() > 16 { 10 } else { 0 });
                    let sb = (if b.poster_url.is_some() { 20 } else { 0 })
                        + (b.rating.unwrap_or(0.0) * 10.0) as i32
                        + (if b.overview.chars().count() > 16 { 10 } else { 0 });
                    sa.cmp(&sb)
                })
                .map(|(i, _)| i)
        };

        // Scrape fallback metadata for the search query itself if no VOD card has poster/overview
        let primary_card_idx = find_card_match(&q_clean, results);
        let need_query_scrape = primary_card_idx
            .map(|i| results[i].poster_url.is_none() || results[i].overview.trim().is_empty())
            .unwrap_or(true);
        let query_scraped = if need_query_scrape && !q_clean.is_empty() {
            self.scrape_title_metadata(&q_clean).await
        } else {
            None
        };

        // Collect any distinct unmatched Hub titles (up to 3) to scrape concurrently
        let mut extra_titles: Vec<String> = Vec::new();
        let mut seen_t: HashSet<String> = HashSet::new();
        seen_t.insert(q_low.clone());
        if let Some(arr) = hub.get("pansou_hits").and_then(|v| v.as_array()) {
            for h in arr.iter().take(12) {
                let raw = h.get("title").and_then(|v| v.as_str()).unwrap_or("");
                let ct = extract_clean_media_title(raw);
                let cl = ct.to_ascii_lowercase();
                if !cl.is_empty()
                    && !seen_t.contains(&cl)
                    && find_card_match(&ct, results).is_none()
                    && extra_titles.len() < 3
                {
                    seen_t.insert(cl);
                    extra_titles.push(ct);
                }
            }
        }
        let mut extra_map: HashMap<String, ScrapedMediaMeta> = HashMap::new();
        if !extra_titles.is_empty() {
            let futs = extra_titles.into_iter().map(|t| async move {
                let meta = self.scrape_title_metadata(&t).await;
                (t.to_ascii_lowercase(), meta)
            });
            for (k, m) in futures_util::future::join_all(futs).await {
                if let Some(meta) = m {
                    extra_map.insert(k, meta);
                }
            }
        }

        let mut has_pansou = false;
        let mut has_magnet = false;
        let mut has_emby = false;

        let apply_meta = |obj: &mut serde_json::Map<String, Value>,
                          raw_title: &str,
                          rank: usize,
                          fallback_desc: &str| {
            let clean = extract_clean_media_title(raw_title);
            let clean_low = clean.to_ascii_lowercase();
            let ep_badge = extract_episode_span_badge(raw_title);
            let matched_idx = find_card_match(&clean, results).or(primary_card_idx);

            let mut display_title = if clean.is_empty() {
                q_clean.clone()
            } else {
                clean.clone()
            };
            let mut poster_url: Option<String> = None;
            let mut backdrop_url: Option<String> = None;
            let mut rating: Option<f32> = None;
            let mut year: Option<String> = None;
            let mut genres: Vec<String> = Vec::new();
            let mut overview = String::new();
            let mut matched_card_id: Option<String> = None;
            let mut matched_kind: Option<String> = None;

            if let Some(idx) = matched_idx {
                let c = &results[idx];
                if !c.title.trim().is_empty() {
                    display_title = c.title.clone();
                }
                poster_url = c.poster_url.clone();
                backdrop_url = c.backdrop_url.clone();
                rating = c.rating;
                year = c.year.clone();
                genres = c.genres.clone();
                overview = c.overview.clone();
                matched_card_id = Some(c.id.clone());
                matched_kind = Some(c.kind.clone());
            }

            let scraped = extra_map.get(&clean_low).or(query_scraped.as_ref());
            if let Some(sc) = scraped {
                if (matched_idx.is_none() || display_title.is_empty()) && !sc.title.is_empty() {
                    display_title = sc.title.clone();
                }
                if poster_url.is_none() {
                    poster_url = sc.poster_url.clone();
                }
                if backdrop_url.is_none() {
                    backdrop_url = sc.backdrop_url.clone();
                }
                if rating.is_none() {
                    rating = sc.rating;
                }
                if year.is_none() {
                    year = sc.year.clone();
                }
                if genres.is_empty() {
                    genres = sc.genres.clone();
                }
                if overview.trim().is_empty() && !sc.overview.trim().is_empty() {
                    overview = sc.overview.clone();
                }
                if matched_kind.is_none() {
                    matched_kind = Some(sc.kind.clone());
                }
            }

            if overview.trim().is_empty() {
                overview = fallback_desc.to_string();
            }

            obj.insert("display_title".into(), json!(display_title));
            obj.insert("rank".into(), json!(rank));
            if let Some(p) = poster_url {
                obj.insert("poster_url".into(), json!(p));
            }
            if let Some(b) = backdrop_url {
                obj.insert("backdrop_url".into(), json!(b));
            }
            if let Some(r) = rating {
                obj.insert("rating".into(), json!(r));
            }
            if let Some(y) = year {
                obj.insert("year".into(), json!(y));
            }
            if !genres.is_empty() {
                obj.insert("genres".into(), json!(genres));
            }
            obj.insert("overview".into(), json!(overview));
            if let Some(ep) = ep_badge {
                obj.insert("resource_badge".into(), json!(ep));
            }
            if let Some(cid) = matched_card_id {
                obj.insert("matched_card_id".into(), json!(cid));
            }
            if let Some(mk) = matched_kind {
                obj.insert("matched_kind".into(), json!(mk));
            }
        };

        if let Some(arr) = hub.get_mut("pansou_hits").and_then(|v| v.as_array_mut()) {
            has_pansou = !arr.is_empty();
            for (idx, item) in arr.iter_mut().enumerate() {
                if let Some(obj) = item.as_object_mut() {
                    let raw = obj.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let prov = obj.get("provider").and_then(|v| v.as_str()).unwrap_or("quark").to_string();
                    let qtag = obj.get("quality_tag").and_then(|v| v.as_str()).unwrap_or("4K HDR").to_string();
                    let fb = format!("{} {} 零水印原画通道 · 免囤片临时转存直连，停播自动清理。", provider_cn_name(&prov), qtag);
                    apply_meta(obj, &raw, idx + 1, &fb);
                }
            }
        }

        if let Some(arr) = hub.get_mut("emby_items").and_then(|v| v.as_array_mut()) {
            has_emby = !arr.is_empty();
            for (idx, item) in arr.iter_mut().enumerate() {
                if let Some(obj) = item.as_object_mut() {
                    let raw = obj.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    apply_meta(obj, &raw, idx + 1, "Emby / Jellyfin 私人媒体服原画直出，无水印无压缩。");
                }
            }
        }

        if let Some(arr) = hub.get_mut("magnet_hits").and_then(|v| v.as_array_mut()) {
            has_magnet = !arr.is_empty();
            for (idx, item) in arr.iter_mut().enumerate() {
                if let Some(obj) = item.as_object_mut() {
                    let raw = obj.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let qtag = obj.get("quality").and_then(|v| v.as_str()).unwrap_or("4K 原盘").to_string();
                    let fb = format!("Stremio {} 零水印原盘流 · 自动唤醒本机 rqbit 边下边播，停播自动清理。", qtag);
                    apply_meta(obj, &raw, idx + 1, &fb);
                }
            }
        }

        // Badge the primary matching VOD card(s) so the main result list immediately shows 4K Hub readiness!
        if let Some(idx) = primary_card_idx {
            let card = &mut results[idx];
            if has_emby && !card.badges.iter().any(|b| b.contains("媒体服")) {
                card.badges.push("媒体服原画".into());
            }
            if has_pansou && !card.badges.iter().any(|b| b.contains("4K 网盘")) {
                card.badges.push("4K 网盘".into());
            }
            if has_magnet && !card.badges.iter().any(|b| b.contains("4K 磁力")) {
                card.badges.push("4K 磁力".into());
            }
        }
    }

    /// Concurrently searches ALL configured 4K Hub channels (PanSou + Emby/Jellyfin + Stremio/rqbit)
    /// for Global Search so zero resources are ever missed — even channels configured later auto-activate!
    pub async fn search_all_channels(&self, query: &str) -> Value {
        let kw = query.trim();
        if kw.is_empty() {
            return json!({
                "pansou_hits": [],
                "emby_items": [],
                "magnet_hits": [],
                "channels_active": []
            });
        }
        let cfg = self.snapshot();
        let mut active_channels: Vec<&'static str> = Vec::new();
        let has_emby = cfg.emby_servers.iter().any(|s| s.enabled && !s.base_url.trim().is_empty());
        let has_pansou = cfg.pansou.enabled && !cfg.pansou.api_url.trim().is_empty();
        let has_stremio = cfg.stremio_magnet.addons.iter().any(|a| a.enabled);
        if has_emby {
            active_channels.push("emby");
        }
        if has_pansou {
            active_channels.push("pansou");
        }
        if has_stremio {
            active_channels.push("stremio");
        }

        let emby_fut = async {
            if has_emby {
                self.search_emby_streams(kw).await
            } else {
                Vec::new()
            }
        };
        let pansou_fut = async {
            if has_pansou {
                self.search_pansou(kw).await.unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        let stremio_fut = async {
            if has_stremio {
                if let Some(imdb) = self.resolve_imdb_id_for_title(kw, "movie").await {
                    self.query_stremio_streams("movie", &imdb).await
                } else if let Some(imdb) = self.resolve_imdb_id_for_title(kw, "series").await {
                    self.query_stremio_streams("series", &format!("{imdb}:1:1")).await
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        };

        let (emby_items, pansou_hits, stremio_items) = tokio::join!(emby_fut, pansou_fut, stremio_fut);
        json!({
            "pansou_hits": pansou_hits.into_iter().take(12).collect::<Vec<_>>(),
            "emby_items": emby_items.into_iter().take(8).collect::<Vec<_>>(),
            "magnet_hits": stremio_items.into_iter().take(8).collect::<Vec<_>>(),
            "channels_active": active_channels,
        })
    }

    /// Concurrently queries enabled Emby (C), Stremio (B), and PanSou (A) channels for a title,
    /// returning unified selectable 4K Player streams (including on-demand PanSou & Magnet lines!),
    /// PanSou hits, and magnet candidates.
    pub async fn resolve_premium_for_detail(
        &self,
        title: &str,
        kind: &str,
        imdb_id: Option<&str>,
    ) -> (Vec<WebPlayableStream>, Vec<PanSouHit>, Vec<PremiumStreamItem>) {
        let cfg = self.snapshot();
        let has_stremio = cfg.stremio_magnet.addons.iter().any(|a| a.enabled);
        let emby_fut = self.search_emby_streams(title);
        let stremio_fut = async {
            if !has_stremio {
                return Vec::new();
            }
            let resolved_imdb = match imdb_id.filter(|s| s.starts_with("tt")) {
                Some(id) => Some(id.to_string()),
                None => self.resolve_imdb_id_for_title(title, kind).await,
            };
            if let Some(imdb) = resolved_imdb {
                let query_id = match kind {
                    "series" | "anime" | "variety" => format!("{imdb}:1:1"),
                    _ => imdb,
                };
                self.query_stremio_streams(kind, &query_id).await
            } else {
                Vec::new()
            }
        };
        let pansou_fut = async {
            if cfg.pansou.enabled && !cfg.pansou.api_url.trim().is_empty() {
                self.search_pansou(title).await.unwrap_or_default()
            } else {
                Vec::new()
            }
        };

        let (emby_items, stremio_items, pansou_hits) = tokio::join!(emby_fut, stremio_fut, pansou_fut);

        let mut combined: Vec<PremiumStreamItem> = Vec::new();
        combined.extend(emby_items);
        combined.extend(stremio_items);

        match cfg.priority_policy.as_str() {
            "emby_first" => combined.sort_by(|a, b| {
                let ea = if a.channel == "emby" { 1 } else { 0 };
                let eb = if b.channel == "emby" { 1 } else { 0 };
                eb.cmp(&ea).then_with(|| b.score.cmp(&a.score))
            }),
            _ => combined.sort_by(|a, b| b.score.cmp(&a.score)),
        }

        let mut playable = Vec::new();
        let mut magnets = Vec::new();
        for (idx, it) in combined.into_iter().enumerate() {
            if it.playable_immediately && !it.url.is_empty() {
                let is_hls = it.url.to_ascii_lowercase().contains(".m3u8");
                let source_kind = it.channel.clone();
                let note = match source_kind.as_str() {
                    "emby" => "Emby / Jellyfin 媒体服原画直出 · 零水印".to_string(),
                    "stremio" => "Stremio 4K 插件直链 · 零水印".to_string(),
                    _ => "高画质直连通道 · 零水印".to_string(),
                };
                playable.push(WebPlayableStream {
                    id: format!("hub:{}:{}", source_kind, idx),
                    label: format!("✦ {}", it.label),
                    quality: it.quality.clone(),
                    url: it.url,
                    format: if is_hls { "hls".into() } else { "mp4".into() },
                    specs: vec![it.quality, "无水印".into()],
                    bitrate_label: "原画直出".into(),
                    source_kind,
                    note,
                });
            } else if it.magnet.is_some() {
                magnets.push(it);
            }
        }

        // Convert top PanSou 4K cloud hits into selectable Player lines (lazy-resolved via /api/hub/pansou/resolve)
        let pansou_top: Vec<PanSouHit> = pansou_hits.into_iter().take(12).collect();
        for (idx, hit) in pansou_top.iter().take(6).enumerate() {
            let prov_cn = provider_cn_name(&hit.provider);
            let ep_badge = extract_episode_span_badge(&hit.title);
            let suffix = if hit.can_direct_play { "" } else { " (待绑定)" };
            let detail_tag = match ep_badge {
                Some(ep) => format!("{} · {}", hit.quality_tag, ep),
                None => hit.quality_tag.clone(),
            };
            let lazy_url = format!(
                "biro-hub://pansou?provider={}&share_url={}&passcode={}&title={}",
                urlencoding_simple(&hit.provider),
                urlencoding_simple(&hit.share_url),
                urlencoding_simple(&hit.passcode),
                urlencoding_simple(&hit.title),
            );
            playable.push(WebPlayableStream {
                id: format!("hub:pansou:{}:{}", hit.provider, idx),
                label: format!("✦ {prov_cn} #{} · {detail_tag}{suffix}", idx + 1),
                quality: format!("{} · 零水印", hit.quality_tag),
                url: lazy_url,
                format: "mp4".into(),
                specs: vec![hit.quality_tag.clone(), format!("{prov_cn}直链"), "无水印".into()],
                bitrate_label: "原盘直链".into(),
                source_kind: "pansou".into(),
                note: if hit.can_direct_play {
                    "点击即刻免囤片临时转存播放，停播自动清理".into()
                } else {
                    format!("请先在「我的 → 网盘 4K 直链」绑定 {prov_cn}")
                },
            });
        }

        // Convert top Stremio/rqbit 4K magnets into selectable Player lines (lazy-resolved via /api/hub/rqbit/stream)
        let magnets_top: Vec<PremiumStreamItem> = magnets.into_iter().take(8).collect();
        for (idx, m) in magnets_top.iter().take(4).enumerate() {
            if let Some(mag) = &m.magnet {
                let addon_name = m.label.split('·').next().unwrap_or("Stremio").trim();
                let lazy_url = format!("biro-hub://magnet?magnet={}", urlencoding_simple(mag));
                playable.push(WebPlayableStream {
                    id: format!("hub:magnet:{idx}"),
                    label: format!("✦ 磁力 #{} · {} · {addon_name}", idx + 1, m.quality),
                    quality: m.quality.clone(),
                    url: lazy_url,
                    format: "mp4".into(),
                    specs: vec![m.quality.clone(), "磁力流".into(), "无水印".into()],
                    bitrate_label: "P2P 原盘".into(),
                    source_kind: "magnet".into(),
                    note: "自动唤醒本机 rqbit 引擎边下边播，停播自动清理".into(),
                });
            }
        }

        (playable, pansou_top, magnets_top)
    }
}

fn is_audio_risk_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.ends_with(".mkv")
        || low.ends_with(".ts")
        || low.contains("ddp")
        || low.contains("eac3")
        || low.contains("ac3")
        || low.contains("dts")
        || low.contains("truehd")
        || low.contains("atmos")
}

pub fn parse_pansou_node_urls(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(|c| matches!(c, ',' | ';' | '，' | '；' | '\n' | '\r')) {
        let u = part.trim().trim_end_matches('/').to_string();
        if (u.starts_with("http://") || u.starts_with("https://")) && !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

pub fn guess_episode_number_from_filename(name: &str) -> Option<u32> {
    let low = name.to_ascii_lowercase();
    for tag in ["ep", "e"] {
        let bytes = low.as_bytes();
        let tbytes = tag.as_bytes();
        let mut i = 0;
        while i + tbytes.len() < bytes.len() {
            if &bytes[i..i + tbytes.len()] == tbytes {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphabetic() || (tag == "e" && bytes[i - 1].is_ascii_digit());
                let start = i + tbytes.len();
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if prev_ok && end > start && end - start <= 4 {
                    if let Ok(n) = low[start..end].parse::<u32>() {
                        if n > 0 && n < 5000 {
                            return Some(n);
                        }
                    }
                }
            }
            i += 1;
        }
    }
    if let Some(pos) = name.find('第') {
        let after = &name[pos + '第'.len_utf8()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let tail = &after[digits.len()..];
            if tail.starts_with('集') || tail.starts_with('话') || tail.starts_with('期') {
                if let Ok(n) = digits.parse::<u32>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

fn is_dir_item(f: &Value) -> bool {
    f.get("dir").and_then(|v| v.as_bool()).unwrap_or(false)
        || f.get("file_type").and_then(|v| v.as_i64()) == Some(0)
}

fn is_playable_video_item(f: &Value) -> bool {
    if is_dir_item(f) {
        return false;
    }
    let name = f
        .get("file_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.ends_with(".mp4")
        || name.ends_with(".mkv")
        || name.ends_with(".mov")
        || name.ends_with(".ts")
        || name.ends_with(".m4v")
        || name.ends_with(".webm")
}

fn episode_patterns_for(ep: u32) -> Vec<String> {
    let ep2 = format!("{ep:02}");
    let ep3 = format!("{ep:03}");
    vec![
        format!("e{ep2}"),
        format!("ep{ep2}"),
        format!("e{ep3}"),
        format!("ep{ep3}"),
        format!("第{ep}集"),
        format!("第{ep2}集"),
        format!("第{ep3}集"),
        format!(" {ep2}."),
        format!("-{ep2}."),
        format!("_{ep2}."),
        format!("[{ep2}]"),
        format!("({ep2})"),
        format!(" {ep3}."),
        format!("-{ep3}."),
        format!("_{ep3}."),
    ]
}

fn has_exact_episode_match(videos: &[(String, Value)], ep: u32) -> bool {
    let patterns = episode_patterns_for(ep);
    videos.iter().any(|(_, f)| {
        let low = f
            .get("file_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        patterns.iter().any(|p| low.contains(p))
    })
}

fn pick_best_video_for_episode<'a>(
    videos: &'a [(String, Value)],
    episode: Option<u32>,
) -> Option<(&'a str, &'a Value)> {
    if videos.is_empty() {
        return None;
    }
    if let Some(ep) = episode.filter(|&e| e > 0) {
        let patterns = episode_patterns_for(ep);
        if let Some((dir, item)) = videos
            .iter()
            .filter(|(_, f)| {
                let low = f
                    .get("file_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                patterns.iter().any(|p| low.contains(p))
            })
            .max_by_key(|(_, f)| f.get("size").and_then(|v| v.as_u64()).unwrap_or(0))
        {
            return Some((dir.as_str(), item));
        }
    }
    videos
        .iter()
        .max_by_key(|(_, f)| f.get("size").and_then(|v| v.as_u64()).unwrap_or(0))
        .map(|(d, f)| (d.as_str(), f))
}

/// Extracts a clean human-readable media title from noisy PanSou / Stremio / torrent release strings.
pub fn extract_clean_media_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // Strip leading hashtag labels like "#动漫名称：" / "#影视名称：" / "#资源："
    for prefix in [
        "#动漫名称：", "#动漫名称:", "#影视名称：", "#影视名称:", "#片名：", "#片名:",
        "#资源名称：", "#资源名称:", "名称：", "名称:", "片名：", "片名:",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    // Strip Stremio addon prefixes like "Torrentio · Torrentio 4k DV | HDR · Dune.Part.Two.2024..."
    if s.contains('·') {
        let parts: Vec<&str> = s.split('·').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2 {
            let first_low = parts[0].to_ascii_lowercase();
            if first_low.contains("torrentio")
                || first_low.contains("comet")
                || first_low.contains("mediafusion")
                || first_low.contains("knightcrawler")
                || first_low.contains("stremio")
                || first_low.contains("annatar")
            {
                s = parts.last().copied().unwrap_or(&s).to_string();
            }
        }
    }
    // Cut off PanSou inline description / drive suffixes ("描述：", "简介：", "夸克：", "百度：", "链接：")
    for cut in ["描述：", "描述:", "简介：", "简介:", "剧情：", "夸克：", "夸克:", "百度：", "UC：", "阿里：", "链接：", "http://", "https://"] {
        if let Some(idx) = s.find(cut) {
            if idx >= 1 {
                s = s[..idx].trim().to_string();
            }
        }
    }
    // Strip leading bracketed tags like "【4K】仙逆..."
    loop {
        let t = s.trim();
        let stripped = if let Some(rest) = t.strip_prefix('【') {
            rest.split_once('】').map(|(_, tail)| tail.trim())
        } else if let Some(rest) = t.strip_prefix('[') {
            rest.split_once(']').map(|(_, tail)| tail.trim())
        } else {
            None
        };
        if let Some(next) = stripped {
            if !next.is_empty() {
                s = next.to_string();
                continue;
            }
        }
        break;
    }
    // Strip video container extensions (.mkv/.mp4/.ts/.mov/.avi/.m2ts) before title parsing
    for ext in [".mkv", ".mp4", ".m4v", ".mov", ".avi", ".ts", ".m2ts", ".webm", ".flv", ".strm"] {
        if s.to_ascii_lowercase().ends_with(ext) && s.len() > ext.len() + 2 {
            s.truncate(s.len() - ext.len());
            break;
        }
    }
    // Replace torrent dots/underscores with spaces when no CJK chars are present
    let has_cjk = s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    if !has_cjk && (s.contains('.') || s.contains('_')) {
        let parsed = parse_media_filename(&s);
        if !parsed.clean_title.trim().is_empty() {
            return normalize_search_title(
                parsed
                    .clean_title
                    .trim()
                    .trim_matches(|c| matches!(c, '《' | '》' | '"' | '\'' | '-' | '|')),
            );
        }
        s = s.replace('.', " ").replace('_', " ");
    }
    // Cut at common quality/release/episode tokens
    let lower = s.to_ascii_lowercase();
    let mut cut_at = s.len();
    for tok in [
        " 4k", "4k臻彩", "4k hdr", "4k原盘", " 2160p", " 1080p", " 4320p", " 720p",
        " web-dl", " webdl", " webrip", " bluray", " remux", " hdr", " dv ", " dolby",
        " h265", " x265", " hevc", " h264", " x264", " 10bit", " ddp", " aac",
        " 臻彩", " 更新至", " 更至", " 全集", " 附合集", " [", " 【", " (", "（",
    ] {
        if let Some(idx) = lower.find(tok) {
            if idx >= 2 && idx < cut_at {
                cut_at = idx;
            }
        }
    }
    // Also cut at SxxExx / Sxx markers in mixed CJK/ASCII titles (e.g. "仙逆 S01E170")
    if let Some(m) = regex::Regex::new(r"(?i)[\s._\-]S\d{1,2}(?:E\d{1,4})?(?:[\s._\-]|$)")
        .ok()
        .and_then(|re| re.find(&s))
    {
        if m.start() >= 2 && m.start() < cut_at {
            cut_at = m.start();
        }
    }
    // Also cut at standalone release year like " 2024" / " 2023" for torrent filenames
    if !has_cjk {
        for yr in 1980..=2030 {
            let needle = format!(" {yr}");
            if let Some(idx) = lower.find(&needle) {
                if idx >= 2 && idx < cut_at {
                    cut_at = idx;
                }
            }
        }
    }
    s.truncate(cut_at);
    normalize_search_title(s.trim().trim_matches(|c| matches!(c, '《' | '》' | '"' | '\'' | '-' | '|')))
}

pub fn infer_source_label(source_kind: &str, provider: &str, id: &str, url: &str) -> String {
    let p = provider.trim().to_ascii_lowercase();
    let sk = source_kind.trim().to_ascii_lowercase();
    let idl = id.trim().to_ascii_lowercase();
    let ul = url.trim().to_ascii_lowercase();
    if p == "quark" || idl.contains("quark") || ul.contains("quark.cn") {
        "夸克".into()
    } else if p == "uc" || idl.contains("pansou:uc") || ul.contains("drive.uc.cn") {
        "UC".into()
    } else if p == "115" || ul.contains("115.com") || ul.contains("115cdn") {
        "115".into()
    } else if p == "aliyun" || p == "alipan" || ul.contains("alipan") || ul.contains("aliyundrive") {
        "阿里云盘".into()
    } else if p == "openlist" || sk == "alist" || sk == "webdav" {
        "WebDAV".into()
    } else if sk == "emby" || idl.starts_with("emby:") {
        "Emby".into()
    } else if sk == "jellyfin" || idl.starts_with("jellyfin:") {
        "Jellyfin".into()
    } else if sk == "magnet" || sk == "stremio" || idl.starts_with("magnet:") || ul.starts_with("magnet:") {
        "磁力".into()
    } else if sk == "pansou" || idl.starts_with("pansou:") || idl.starts_with("hub:") {
        "网盘".into()
    } else if sk == "local" || sk == "smb" || idl.starts_with("local:") || idl.starts_with("smb:") {
        "本地".into()
    } else {
        "在线".into()
    }
}

pub fn extract_preserved_spec_badges(
    combined_raw: &str,
    specs: &core_domain::MediaSpecs,
    source_label: &str,
) -> (String, Vec<String>) {
    let upper = combined_raw.to_ascii_uppercase();
    let res = if specs.resolution.as_deref() == Some("2160p")
        || upper.contains("2160P")
        || upper.contains("4K")
        || upper.contains("UHD")
    {
        "4K"
    } else if specs.resolution.as_deref() == Some("1080p") || upper.contains("1080P") {
        "1080P"
    } else if specs.resolution.as_deref() == Some("720p") || upper.contains("720P") {
        "720P"
    } else {
        ""
    };

    let has_dv = specs.dynamic_range.contains(&DynamicRange::DolbyVision)
        || upper.contains("DOVI")
        || upper.contains("DOLBY VISION")
        || upper.contains(".DV.")
        || upper.contains(" DV ");
    let has_hdr = specs.dynamic_range.contains(&DynamicRange::Hdr10Plus)
        || specs.dynamic_range.contains(&DynamicRange::Hdr10)
        || upper.contains("HDR");
    let has_10bit = upper.contains("10BIT") || upper.contains("MA10P") || upper.contains("HI10P");
    let has_remux = upper.contains("REMUX") || combined_raw.contains("原盘");

    let quality_tag: String = match (res, has_dv, has_hdr, has_remux) {
        ("4K", true, _, _) => "4K DV".into(),
        ("4K", false, true, _) => "4K HDR".into(),
        ("4K", false, false, true) => "4K 原盘".into(),
        ("4K", false, false, false) => "4K".into(),
        ("1080P", false, true, _) => "1080P HDR".into(),
        ("1080P", _, _, true) => "1080P 原盘".into(),
        (r, _, _, _) if !r.is_empty() => r.into(),
        _ => "高清".into(),
    };

    let mut badges: Vec<String> = Vec::new();
    if !source_label.is_empty() {
        badges.push(source_label.to_string());
    }
    if !quality_tag.is_empty() && quality_tag != "高清" {
        badges.push(quality_tag.clone());
    }
    if has_10bit && badges.len() < 3 {
        badges.push("10bit".into());
    } else if let Some(codec) = specs.video_codec.as_deref() {
        if (codec == "HEVC" || codec == "AV1") && badges.len() < 3 {
            badges.push(if codec == "HEVC" { "H265".into() } else { codec.into() });
        }
    }
    (quality_tag, badges)
}

/// Extracts clean episode coverage badges such as "更新至172集", "全172集", or "S01E01-E172".
pub fn extract_episode_span_badge(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw.chars().collect();
    let s = raw;
    for prefix in ["更新至", "更至", "更新", "全"] {
        if let Some(pos) = s.find(prefix) {
            let after = &s[pos + prefix.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                let tail = &after[digits.len()..];
                if tail.starts_with('集') || tail.starts_with('话') || tail.starts_with('期') {
                    let unit = tail.chars().next().unwrap_or('集');
                    let head = if prefix == "全" { "全" } else { "更新至" };
                    return Some(format!("{head}{digits}{unit}"));
                }
            }
        }
    }
    let low = s.to_ascii_lowercase();
    if let Some(pos) = low.find("s01e") {
        let slice: String = s[pos..].chars().take(15).collect();
        let trimmed = slice.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        if trimmed.len() >= 6 && chars.len() >= 6 {
            return Some(trimmed.to_string());
        }
    }
    None
}

pub fn normalize_search_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for sep in ['（', '(', '[', '【', '：', ':'] {
        if let Some(idx) = s.find(sep) {
            if idx >= 2 {
                s = s[..idx].trim().to_string();
            }
        }
    }
    let suffixes = [
        "普通话版", "国语版", "粤语版", "英语版", "日语版", "韩语版",
        "中字版", "中文字幕", "双语版", "国粤双语", "修复版", "导演剪辑版",
        "加长版", "未删减版", "完整版", "高清版", "蓝光版", "4K版", "4k版",
        "第一季", "第二季", "第三季", "第四季", "第五季",
        "第1季", "第2季", "第3季", "第4季", "第5季",
        "HD", "BD", "1080P", "4K", "国语", "粤语", "普通话",
    ];
    loop {
        let mut changed = false;
        for suffix in suffixes {
            if let Some(stripped) = s.strip_suffix(suffix) {
                let t = stripped.trim();
                if !t.is_empty() {
                    s = t.to_string();
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    s.trim().to_string()
}

// ======================== Pure Parsers & Quality Classifiers (100% Unit-Tested) ========================

pub fn classify_quality_tag(text: &str) -> (&'static str, i32) {
    let low = text.to_ascii_lowercase();
    if low.contains("remux") && (low.contains("4k") || low.contains("2160")) {
        ("4K Remux", 100)
    } else if low.contains("杜比视界") || low.contains("dolby") || low.contains("dv") {
        ("4K 杜比视界", 95)
    } else if low.contains("4k") || low.contains("2160p") || low.contains("uhd") {
        ("4K HDR", 90)
    } else if low.contains("hdr") || low.contains("高码") || low.contains("原盘") {
        ("高码原画", 80)
    } else if low.contains("1080") || low.contains("bd") || low.contains("蓝光") {
        ("1080P 原画", 65)
    } else {
        ("高清无水印", 45)
    }
}

pub fn extract_quark_uc_pwd_id(share_url: &str) -> Option<String> {
    extract_share_segment(share_url).filter(|id| id.len() >= 8)
}

pub fn extract_share_segment(share_url: &str) -> Option<String> {
    let idx = share_url.find("/s/")?;
    let rest = &share_url[idx + 3..];
    let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if id.is_empty() { None } else { Some(id) }
}

pub fn provider_cn_name(prov: &str) -> &'static str {
    match prov {
        "quark" => "夸克网盘",
        "uc" => "UC 网盘",
        "baidu" => "百度网盘",
        "aliyun" => "阿里云盘",
        "115" => "115 网盘",
        "123" => "123 云盘",
        "tianyi" => "天翼云盘",
        "xunlei" => "迅雷云盘",
        "mobile" => "移动云盘",
        "pikpak" => "PikPak",
        "openlist" => "OpenList",
        _ => "云盘",
    }
}

pub fn is_provider_direct_ready(provider: &str, enabled_drives: &HashSet<String>) -> bool {
    if provider == "123" {
        return true;
    }
    enabled_drives.contains(provider)
        && matches!(provider, "quark" | "uc" | "aliyun" | "baidu" | "openlist")
}

pub fn clean_pansou_title(raw: &str) -> String {
    let mut s = raw.trim().replace('\n', " ").replace('\r', " ");
    for prefix in ["资源标题：", "资源标题:", "名称：", "名称:", "片名：", "片名:"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    for cut in ["资源描述：", "资源描述:", "描述：", "描述:", "简介：", "简介:", "剧情：", "剧情:", "夸克：", "夸克:", "链接：", "链接:"] {
        if let Some(idx) = s.find(cut) {
            if idx >= 4 {
                s = s[..idx].trim().to_string();
            }
        }
    }
    let trimmed = s.trim_end_matches(|c: char| matches!(c, '.' | '。' | ' ' | '-' | '·' | ',' | '，'));
    let out: String = trimmed.chars().take(54).collect();
    if out.is_empty() {
        raw.trim().chars().take(54).collect()
    } else {
        out
    }
}

pub fn parse_pansou_response(body: &Value, enabled_drives: &HashSet<String>) -> Vec<PanSouHit> {
    let mut hits = Vec::new();
    let mut seen_urls = HashSet::new();

    // Standard PanSou format: `{ "data": { "merged_by_type": { "quark": [...], "115": [...], ... } } }`
    if let Some(map) = body
        .pointer("/data/merged_by_type")
        .and_then(|v| v.as_object())
    {
        for (prov, arr_val) in map {
            let provider = prov.to_ascii_lowercase();
            let Some(arr) = arr_val.as_array() else {
                continue;
            };
            for item in arr {
                let url = item
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if url.is_empty() || !seen_urls.insert(url.to_string()) {
                    continue;
                }
                let note = item
                    .get("note")
                    .or_else(|| item.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("4K 公开分享")
                    .trim();
                let clean_title = clean_pansou_title(note);
                let passcode = item
                    .get("password")
                    .or_else(|| item.get("pwd"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let (q_tag, q_score) = classify_quality_tag(note);
                let direct = is_provider_direct_ready(&provider, enabled_drives);
                hits.push(PanSouHit {
                    provider: provider.clone(),
                    title: clean_title,
                    share_url: url.to_string(),
                    passcode: passcode.to_string(),
                    quality_tag: q_tag.to_string(),
                    quality_score: q_score + if direct { 30 } else { 0 },
                    source_note: item
                        .get("source")
                        .and_then(|v| v.as_str())
                        .unwrap_or("PanSou")
                        .to_string(),
                    can_direct_play: direct,
                    verified_alive: provider == "openlist",
                });
            }
        }
    }

    hits.sort_by(|a, b| b.quality_score.cmp(&a.quality_score));
    hits
}

/// Parses MoonTV / LibreTV / TVBox / `ciweihaha/tv-resources` JSON subscriptions into Biro `VodSourceConfig`s.
pub fn parse_vod_subscription_json(raw_json: &str) -> Result<Vec<VodSourceConfig>, String> {
    let val: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("订阅 JSON 格式无效: {e}"))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let mut push_site = |key_opt: Option<&str>, name: &str, api: &str| {
        let clean_api = api.trim();
        if (!clean_api.starts_with("http://") && !clean_api.starts_with("https://"))
            || !seen.insert(clean_api.to_ascii_lowercase())
        {
            return;
        }
        let clean_name = name.trim();
        let label = if clean_name.is_empty() {
            "订阅影视源"
        } else {
            clean_name
        };
        let id = match key_opt.filter(|k| !k.trim().is_empty()) {
            Some(k) => format!("vod:sub:{}", k.trim()),
            None => format!("vod:sub:{}", out.len() + 1),
        };
        out.push(VodSourceConfig {
            id,
            name: label.to_string(),
            api_url: clean_api.to_string(),
            enabled: true,
            ad_free: false,
            priority: 18,
            last_latency_ms: None,
            status: "订阅导入 · 待测速".to_string(),
        });
    };

    // Format 1: MoonTV / LibreTV `{ "api_site": { "key": { "name": "...", "api": "..." } } }`
    if let Some(obj) = val.get("api_site").and_then(|v| v.as_object()) {
        for (k, entry) in obj {
            let name = entry.get("name").and_then(|v| v.as_str()).unwrap_or(k);
            let api = entry
                .get("api")
                .or_else(|| entry.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            push_site(Some(k), name, api);
        }
    }

    // Format 2: TVBox / LunaTV `{ "sites": [ { "key":..., "name":..., "api":... } ] }`
    for arr_key in ["sites", "sources", "vod_sources"] {
        if let Some(arr) = val.get(arr_key).and_then(|v| v.as_array()) {
            for item in arr {
                let k = item.get("key").or_else(|| item.get("id")).and_then(|v| v.as_str());
                let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let api = item
                    .get("api")
                    .or_else(|| item.get("api_url"))
                    .or_else(|| item.get("url"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                push_site(k, name, api);
            }
        }
    }

    // Format 3: Direct JSON array `[ { "name":..., "api":... } ]`
    if let Some(arr) = val.as_array() {
        for item in arr {
            let k = item.get("key").or_else(|| item.get("id")).and_then(|v| v.as_str());
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let api = item
                .get("api")
                .or_else(|| item.get("api_url"))
                .or_else(|| item.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            push_site(k, name, api);
        }
    }

    if out.is_empty() {
        return Err("未在订阅 JSON 中解析到有效的 HTTP/HTTPS MacCMS 采集接口".to_string());
    }
    Ok(out)
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_moontv_tvbox_and_array_subscriptions() {
        let moontv = r#"{"api_site":{"dy":{"name":"电影4K","api":"https://example.com/api.php/provide/vod"}}}"#;
        let res1 = parse_vod_subscription_json(moontv).unwrap();
        assert_eq!(res1.len(), 1);
        assert_eq!(res1[0].name, "电影4K");

        let tvbox = r#"{"sites":[{"key":"s1","name":"极速源","api":"https://a.example.com/vod"},{"key":"s2","name":"无效","api":"csp_XBPQ"}]}"#;
        let res2 = parse_vod_subscription_json(tvbox).unwrap();
        assert_eq!(res2.len(), 1);
        assert_eq!(res2[0].id, "vod:sub:s1");
    }

    #[test]
    fn parses_pansou_hits_and_ranks_4k_direct_first() {
        let sample = json!({
            "data": {
                "merged_by_type": {
                    "quark": [
                        {"url": "https://pan.quark.cn/s/abc123456789", "note": "沙丘2 2160p 4K Remux 杜比视界", "password": "8888", "source": "tg:4k"},
                        {"url": "https://pan.quark.cn/s/def123456789", "note": "沙丘2 1080p", "password": "", "source": "tg:hd"}
                    ],
                    "115": [
                        {"url": "https://115.com/s/sw123456789", "note": "沙丘2 4K HDR", "password": ""}
                    ]
                }
            }
        });
        let enabled: HashSet<String> = ["quark".to_string()].into_iter().collect();
        let hits = parse_pansou_response(&sample, &enabled);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].provider, "quark");
        assert!(hits[0].can_direct_play);
        assert_eq!(hits[0].quality_tag, "4K Remux");
        assert_eq!(
            extract_quark_uc_pwd_id("https://pan.quark.cn/s/abc123456789?entry=fun").as_deref(),
            Some("abc123456789")
        );
    }

    #[test]
    fn hub_config_persists_and_masks_secrets() {
        let tmp_dir = std::env::temp_dir().join(format!("biro_hub_test_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings(true, "http://127.0.0.1:8888/".into(), true, None)
            .unwrap();
        mgr.upsert_cloud_drive(CloudDriveAccount {
            id: "drive:quark:1".into(),
            provider: "quark".into(),
            label: "我的空夸克".into(),
            enabled: true,
            credential: "secret_cookie_value_12345678".into(),
            endpoint_url: String::new(),
            status: "已授权".into(),
            last_checked_ms: None,
        })
        .unwrap();
        let summary = mgr.ui_summary_json();
        assert_eq!(summary["pansou"]["api_url"], "http://127.0.0.1:8888");
        assert_eq!(summary["pansou"]["drives"][0]["has_credential"], true);
        assert!(!summary["pansou"]["drives"][0]["credential_masked"]
            .as_str()
            .unwrap()
            .contains("cookie_value"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn extracts_clean_titles_and_episode_spans_from_noisy_hub_entries() {
        assert_eq!(
            extract_clean_media_title("仙逆 4K臻彩MAX [附合集篇+剧场版][更新至172集]描述：乡村平凡少年王林"),
            "仙逆"
        );
        assert_eq!(
            extract_clean_media_title("Torrentio · Torrentio 4k DV | HDR · Dune.Part.Two.2024.2160p.WEB-DL.H265"),
            "Dune Part Two"
        );
        assert_eq!(
            extract_clean_media_title("Renegade.Immortal.S01E170.2023.2160p.WEB-DL.H265.10bit.DDP2.0-PanWEB.mkv"),
            "Renegade Immortal"
        );
        assert_eq!(
            extract_episode_span_badge("仙逆 4K臻彩MAX [更新至172集]").as_deref(),
            Some("更新至172集")
        );
        assert_eq!(
            parse_pansou_node_urls("https://my.node.com/ , https://so.252035.xyz;\nhttps://my.node.com"),
            vec!["https://my.node.com".to_string(), "https://so.252035.xyz".to_string()]
        );
        assert_eq!(
            guess_episode_number_from_filename("Renegade.Immortal.S01E170.2023.2160p.mkv"),
            Some(170)
        );
        assert_eq!(guess_episode_number_from_filename("仙逆 第08集 4K.mp4"), Some(8));
        let parsed = parse_media_filename("Renegade.Immortal.S01E170.2023.2160p.WEB-DL.H265.10bit.DDP2.0-PanWEB.mkv");
        assert_eq!(parsed.clean_title, "Renegade Immortal");
        assert_eq!(parsed.season, Some(1));
        assert_eq!(parsed.episode, Some(170));
        assert_eq!(parsed.year, Some(2023));
        let (qt, badges) = extract_preserved_spec_badges(
            "Renegade.Immortal.S01E170.2023.2160p.WEB-DL.H265.10bit.DDP2.0-PanWEB.mkv",
            &parsed.specs,
            "夸克",
        );
        assert_eq!(qt, "4K");
        assert_eq!(badges, vec!["夸克", "4K", "10bit"]);
    }
}
