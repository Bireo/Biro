//! Biro Unified 4K Zero-Watermark Multi-Channel Hub Engine:
//! - Route A: PanSou (盘搜) API + Quark/UC/115/Aliyun/OpenList Temporary Transfer & Auto-Clean Direct 4K Links
//! - Route B: Stremio Addon 4K Stream Aggregator + Local `rqbit` HTTP Range Magnet Streaming Bridge (PC)
//! - Route C: Emby / Jellyfin Media Server Hub (Health Probe, Search & Original 4K Direct Stream)
//! - Route 4: MoonTV / LibreTV / TVBox / `tv-resources` JSON Subscription Importer & Watermark Source Weighting

use crate::catalog::{WebMediaCard, WebPlayableStream};
use crate::vod::VodSourceConfig;
use base64::Engine as _;
use core_domain::{DynamicRange, MediaKind};
use core_metadata::parser::parse_media_filename;
use core_sources::stremio::StremioAddonClient;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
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
    /// Optional MediaFlow Proxy base URL (e.g. `https://mediaflow.example.com`) for wrapping external Stremio HTTP streams.
    #[serde(default)]
    pub mediaflow_proxy_url: String,
    /// Optional MediaFlow Proxy `api_password` query secret.
    #[serde(default)]
    pub mediaflow_api_password: String,
}

impl Default for StremioMagnetConfig {
    fn default() -> Self {
        Self {
            addons: Vec::new(),
            rqbit_enabled: false,
            rqbit_url: default_rqbit_url(),
            allow_mobile_p2p: false,
            auto_delete_on_stop: true,
            mediaflow_proxy_url: String::new(),
            mediaflow_api_password: String::new(),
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

/// Private proof that a direct URL was actually returned by a currently
/// configured add-on for the precise requested provider item.
#[derive(Clone,Debug)]
pub(crate) struct HubMediaGrant{
    pub issuer_id:String,
    pub generation:u64,
    pub resource_id:String,
    observed:Instant,
}

/// Manages persistence and live queries for Biro's configured source Hub.
pub struct PremiumHubManager {
    config_path: PathBuf,
    torrent_cache_dir: Arc<RwLock<PathBuf>>,
    http: Client,
    config: RwLock<HubConfig>,
    config_generation:std::sync::atomic::AtomicU64,
    direct_media_grants:RwLock<HashMap<String,HubMediaGrant>>,
    temp_transfers: RwLock<Vec<TempTransferRecord>>,
    active_torrents: RwLock<Vec<(String, u64)>>, // (rqbit_url, torrent_id)
    pansou_cache: RwLock<HashMap<String, (Instant, PanSouSearchResult)>>,
    detail_premium_cache: RwLock<HashMap<String, (Instant, Vec<WebPlayableStream>, Vec<PanSouHit>, Vec<PremiumStreamItem>)>>,
    pansou_cooldown_until: RwLock<Option<Instant>>,
    pansou_consecutive_fails: std::sync::atomic::AtomicU32,
    imdb_cache: RwLock<HashMap<String, (Instant, Option<String>)>>,
    meta_cache: RwLock<HashMap<String, (Instant, Option<ScrapedMediaMeta>)>>,
    share_files_cache: RwLock<HashMap<String, (Instant, Value)>>,
    dead_share_cache: RwLock<HashMap<String, Instant>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShareProbeStatus {
    Alive,
    ConfirmedDead,
    Unknown,
}

fn try_recover_hub_config_from_bak(config_path: &Path) -> Option<HubConfig> {
    let bak_path = config_path.with_extension("json.bak");
    let bak_raw = std::fs::read_to_string(&bak_path).ok()?;
    let cfg = serde_json::from_str::<HubConfig>(&bak_raw).ok()?;
    let restored = std::fs::copy(&bak_path, config_path).is_ok()
        || std::fs::write(config_path, &bak_raw).is_ok();
    if restored {
        let _ = std::fs::remove_file(&bak_path);
    }
    tracing::warn!(
        path = %config_path.display(),
        backup = %bak_path.display(),
        restored,
        "recovered biro hub config from .bak backup"
    );
    Some(cfg)
}

fn load_hub_config_safely(config_path: &Path) -> HubConfig {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(_) => {
            return try_recover_hub_config_from_bak(config_path).unwrap_or_default();
        }
    };
    match serde_json::from_str::<HubConfig>(&raw) {
        Ok(cfg) => cfg,
        Err(err) => {
            let corrupt_path = PathBuf::from(format!("{}.corrupt", config_path.display()));
            if std::fs::copy(config_path, &corrupt_path).is_err() {
                let _ = std::fs::write(&corrupt_path, &raw);
            }
            if let Some(recovered) = try_recover_hub_config_from_bak(config_path) {
                return recovered;
            }
            tracing::warn!(
                path = %config_path.display(),
                backup = %corrupt_path.display(),
                error = %err,
                "failed to parse biro hub config; backed up corrupt file and loaded defaults"
            );
            HubConfig::default()
        }
    }
}

impl PremiumHubManager {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        let config_path = data_dir.join("biro_hub_config.json");
        let loaded = load_hub_config_safely(&config_path);
        let http = Client::builder()
            .timeout(Duration::from_secs(28))
            .pool_idle_timeout(Duration::from_secs(15))
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| Client::new());
        Arc::new(Self {
            config_path,
            torrent_cache_dir: Arc::new(RwLock::new(data_dir.join("torrents"))),
            http,
            config: RwLock::new(loaded),
            config_generation:std::sync::atomic::AtomicU64::new(1),
            direct_media_grants:RwLock::new(HashMap::new()),
            temp_transfers: RwLock::new(Vec::new()),
            active_torrents: RwLock::new(Vec::new()),
            pansou_cache: RwLock::new(HashMap::new()),
            detail_premium_cache: RwLock::new(HashMap::new()),
            pansou_cooldown_until: RwLock::new(None),
            pansou_consecutive_fails: std::sync::atomic::AtomicU32::new(0),
            imdb_cache: RwLock::new(HashMap::new()),
            meta_cache: RwLock::new(HashMap::new()),
            share_files_cache: RwLock::new(HashMap::new()),
            dead_share_cache: RwLock::new(HashMap::new()),
        })
    }

    pub fn torrent_cache_dir(&self) -> PathBuf {
        self.torrent_cache_dir
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| std::env::temp_dir().join("biro_rqbit_stream"))
    }

    pub fn set_torrent_cache_dir(&self, dir: PathBuf) {
        if let Ok(mut g) = self.torrent_cache_dir.write() {
            *g = dir;
        }
    }

    fn is_share_dead(&self, share_url: &str) -> bool {
        let key = share_url.trim().to_string();
        if key.is_empty() {
            return false;
        }
        self.dead_share_cache
            .read()
            .ok()
            .and_then(|m| m.get(&key).map(|ts| ts.elapsed() < Duration::from_secs(1800)))
            .unwrap_or(false)
    }

    fn mark_share_dead(&self, share_url: &str) {
        let key = share_url.trim().to_string();
        if key.is_empty() {
            return;
        }
        if let Ok(mut m) = self.dead_share_cache.write() {
            if m.len() > 512 {
                m.retain(|_, ts| ts.elapsed() < Duration::from_secs(1800));
            }
            m.insert(key.clone(), Instant::now());
        }
        // Also prune the dead share out of warm pansou_cache entries immediately
        if let Ok(mut cache) = self.pansou_cache.write() {
            for (_, (_, res)) in cache.iter_mut() {
                res.hits.retain(|h| h.share_url.trim() != key);
            }
        }
    }

    pub fn snapshot(&self) -> HubConfig {
        self.snapshot_with_generation().0
    }
    fn snapshot_with_generation(&self)->(HubConfig,u64){
        let generation=||self.config_generation.load(std::sync::atomic::Ordering::Acquire);
        self.config.read().map(|g|(g.clone(),generation())).unwrap_or((HubConfig::default(),generation()))
    }
    pub(crate) fn grant_still_current(&self,grant:&HubMediaGrant)->bool{
        self.config.read().ok().is_some_and(|cfg|{
            self.config_generation.load(std::sync::atomic::Ordering::Acquire)==grant.generation
                &&cfg.stremio_magnet.addons.iter().any(|a|a.enabled&&a.id==grant.issuer_id)
        })
    }
    pub(crate) fn direct_media_grant(&self,raw:&str)->Option<HubMediaGrant>{
        let grant=self.direct_media_grants.read().ok()?.get(raw)?.clone();
        (grant.observed.elapsed()<Duration::from_secs(1800)&&self.grant_still_current(&grant)).then_some(grant)
    }
    fn admit_stremio_direct_results(&self,generation:u64,resource_id:&str,items:&[PremiumStreamItem]){
        let Ok(cfg)=self.config.read() else{return;};
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return;}
        let Ok(mut grants)=self.direct_media_grants.write()else{return;};
        grants.retain(|_,v|v.generation==generation&&v.observed.elapsed()<Duration::from_secs(1800));
        for item in items{
            let Some(issuer)=item.provider.as_ref()else{continue;};
            if item.channel!="stremio"||!item.playable_immediately||item.url.len()>8192
                ||!crate::media_security::safe_http_url(&item.url,false)
                ||!cfg.stremio_magnet.addons.iter().any(|a|a.enabled&&a.id==*issuer){continue;}
            if grants.len()>=2048&&!grants.contains_key(&item.url){
                if let Some(old)=grants.iter().min_by_key(|(_,v)|v.observed).map(|(k,_)|k.clone()){grants.remove(&old);}
            }
            // The exact URL and issuer are the admission; no public host-wide
            // permission or caller-supplied provider id is inferred.
            grants.insert(item.url.clone(),HubMediaGrant{issuer_id:issuer.clone(),generation,resource_id:resource_id.to_owned(),observed:Instant::now()});
        }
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
                "mediaflow_proxy_url": cfg.stremio_magnet.mediaflow_proxy_url,
                "has_mediaflow_password": !cfg.stremio_magnet.mediaflow_api_password.trim().is_empty(),
                "mediaflow_api_password_masked": mask_secret(&cfg.stremio_magnet.mediaflow_api_password),
                "presets": curated_stremio_presets(),
                "active_torrents": active_p2p,
            },
            "emby_servers": emby_servers,
            "watermark_demoted_vods": cfg.watermark_demoted_vods,
        })
    }

    fn persist_locked(&self, cfg: &HubConfig) -> Result<(), String> {
        // All callers hold the config write guard. A changed in-memory config
        // must revoke its old cache/grants even if saving to disk then fails.
        self.config_generation.fetch_add(1,std::sync::atomic::Ordering::AcqRel);
        if let Ok(mut values)=self.direct_media_grants.write(){values.clear();}
        if let Ok(mut values)=self.detail_premium_cache.write(){values.clear();}
        if let Ok(mut values)=self.pansou_cache.write(){values.clear();}
        if let Ok(mut values)=self.share_files_cache.write(){values.clear();}
        if let Ok(mut values)=self.dead_share_cache.write(){values.clear();}
        if let Ok(mut cooldown)=self.pansou_cooldown_until.write(){*cooldown=None;}
        self.pansou_consecutive_fails.store(0,std::sync::atomic::Ordering::Relaxed);
        if let Some(parent) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(cfg)
            .map_err(|e| format!("serialize hub config failed: {e}"))?;
        let tmp_path = self.config_path.with_extension("json.tmp");
        {
            let mut file = std::fs::File::create(&tmp_path)
                .map_err(|e| format!("create temp hub config failed: {e}"))?;
            if let Err(e) = file
                .write_all(body.as_bytes())
                .and_then(|_| file.flush())
                .and_then(|_| file.sync_all())
            {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("write temp hub config failed: {e}"));
            }
        }
        if let Err(first_err) = std::fs::rename(&tmp_path, &self.config_path) {
            if self.config_path.exists() {
                let bak_path = self.config_path.with_extension("json.bak");
                let _ = std::fs::remove_file(&bak_path);
                if std::fs::rename(&self.config_path, &bak_path).is_ok() {
                    match std::fs::rename(&tmp_path, &self.config_path) {
                        Ok(()) => {
                            let _ = std::fs::remove_file(&bak_path);
                            return Ok(());
                        }
                        Err(second_err) => {
                            let _ = std::fs::rename(&bak_path, &self.config_path);
                            let _ = std::fs::remove_file(&tmp_path);
                            return Err(format!("atomic replace hub config failed: {second_err}"));
                        }
                    }
                }
            }
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("write hub config failed: {first_err}"));
        }
        Ok(())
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
        let drive_is_active = if let Some(existing) = guard.pansou.drives.iter_mut().find(|d| d.id == drive.id) {
            // Preserve existing credential if user left credential blank while editing label/toggle
            if drive.credential.trim().is_empty() {
                drive.credential = existing.credential.clone();
            }
            let active = drive.enabled
                && (!drive.credential.trim().is_empty() || drive.provider == "openlist");
            *existing = drive;
            active
        } else {
            let active = drive.enabled
                && (!drive.credential.trim().is_empty() || drive.provider == "openlist");
            guard.pansou.drives.push(drive);
            active
        };
        if drive_is_active && !guard.pansou.api_url.trim().is_empty() {
            guard.pansou.enabled = true;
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
        mediaflow_proxy_url: Option<String>,
        mediaflow_api_password: Option<String>,
    ) -> Result<HubConfig, String> {
        let mut guard = self.config.write().map_err(|_| "hub lock poisoned".to_string())?;
        guard.stremio_magnet.rqbit_enabled = enabled;
        let clean = rqbit_url.trim().trim_end_matches('/');
        if !clean.is_empty() {
            guard.stremio_magnet.rqbit_url = clean.to_string();
        }
        guard.stremio_magnet.allow_mobile_p2p = allow_mobile_p2p;
        guard.stremio_magnet.auto_delete_on_stop = auto_delete_on_stop;
        if let Some(mf_url) = mediaflow_proxy_url {
            let trimmed = mf_url.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                guard.stremio_magnet.mediaflow_proxy_url.clear();
            } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                guard.stremio_magnet.mediaflow_proxy_url = trimmed.to_string();
            } else {
                return Err("MediaFlow 代理地址必须以 http:// 或 https:// 开头".to_string());
            }
        }
        if let Some(mf_pw) = mediaflow_api_password {
            let trimmed = mf_pw.trim();
            if !trimmed.is_empty() {
                guard.stremio_magnet.mediaflow_api_password = trimmed.to_string();
            } else if guard.stremio_magnet.mediaflow_proxy_url.is_empty() {
                guard.stremio_magnet.mediaflow_api_password.clear();
            }
        }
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

    /// Deep 3-state liveness probe for Quark / UC public share links:
    /// - `Alive`: valid `stoken` AND root/subfolders contain playable video content.
    /// - `ConfirmedDead`: explicit dead/expired/deleted API code, missing `stoken` on valid HTTP 200
    ///   error payload, or confirmed empty HTTP 200 share directory.
    /// - `Unknown`: network errors, timeouts, HTTP 429/5xx, JSON parse errors, or rate-limit/auth
    ///   responses — never treated as dead so transient failures cannot wipe search results.
    async fn probe_quark_uc_share_status(
        &self,
        provider: &str,
        share_url: &str,
        passcode: &str,
    ) -> ShareProbeStatus {
        if self.is_share_dead(share_url) {
            return ShareProbeStatus::ConfirmedDead;
        }
        let Some(pwd_id) = extract_quark_uc_pwd_id(share_url) else {
            return ShareProbeStatus::ConfirmedDead;
        };
        let is_uc = provider == "uc";
        let api_base = if is_uc {
            "https://pc-api.uc.cn/1/clouddrive"
        } else {
            "https://drive-pc.quark.cn/1/clouddrive"
        };
        let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
        let referer = format!("{origin}/");
        let user_cookie: Option<String> = self
            .snapshot()
            .pansou
            .drives
            .into_iter()
            .find(|d| d.enabled && d.provider == provider && !d.credential.trim().is_empty())
            .map(|d| d.credential.trim().to_string());

        let mut token_req = self
            .http
            .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
            .header("Origin", origin)
            .header("Referer", &referer)
            .timeout(Duration::from_millis(2400))
            .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }));
        if let Some(ref cookie) = user_cookie {
            token_req = token_req.header("Cookie", cookie.as_str());
        }
        let resp = token_req.send().await;
        let Ok(r) = resp else {
            return ShareProbeStatus::Unknown;
        };
        let http_status = r.status().as_u16();
        if http_status == 429 || http_status >= 500 {
            return ShareProbeStatus::Unknown;
        }
        let Ok(v) = r.json::<Value>().await else {
            return ShareProbeStatus::Unknown;
        };
        let stoken = match classify_quark_uc_token_response(http_status, &v) {
            Ok(s) => s,
            Err(status) => {
                if status == ShareProbeStatus::ConfirmedDead {
                    self.mark_share_dead(share_url);
                }
                return status;
            }
        };

        // Step 2: Check root directory actually has playable videos or non-empty video subfolders!
        let check_dir = |pdir_fid: String| {
            let http = self.http.clone();
            let url = format!(
                "{api_base}/share/sharepage/detail?pr=ucpro&fr=pc&pwd_id={}&stoken={}&pdir_fid={}&force=0&_page=1&_size=30",
                urlencoding_simple(&pwd_id),
                urlencoding_simple(&stoken),
                urlencoding_simple(&pdir_fid),
            );
            let orig = origin.to_string();
            let rf = referer.clone();
            let cookie_opt = user_cookie.clone();
            async move {
                let mut req = http
                    .get(&url)
                    .header("Origin", orig)
                    .header("Referer", rf)
                    .timeout(Duration::from_millis(2400));
                if let Some(ref cookie) = cookie_opt {
                    req = req.header("Cookie", cookie.as_str());
                }
                let r = req.send().await.map_err(|_| ShareProbeStatus::Unknown)?;
                let status_u16 = r.status().as_u16();
                if status_u16 == 429 || status_u16 >= 500 {
                    return Err(ShareProbeStatus::Unknown);
                }
                let v: Value = r.json().await.map_err(|_| ShareProbeStatus::Unknown)?;
                let msg = v
                    .get("message")
                    .or_else(|| v.get("msg"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                match v.get("code").and_then(|c| c.as_i64()) {
                    Some(0) => v
                        .pointer("/data/list")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .ok_or(ShareProbeStatus::Unknown),
                    Some(c) if is_quark_uc_transient_or_auth(c, msg) => {
                        Err(ShareProbeStatus::Unknown)
                    }
                    Some(c) if is_quark_uc_dead_code(c) => Err(ShareProbeStatus::ConfirmedDead),
                    _ => Err(ShareProbeStatus::Unknown),
                }
            }
        };

        let root_list = match check_dir("0".to_string()).await {
            Ok(list) => list,
            Err(status) => {
                if status == ShareProbeStatus::ConfirmedDead {
                    self.mark_share_dead(share_url);
                }
                return status;
            }
        };
        if root_list.is_empty() {
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        if root_list.iter().any(is_playable_video_item) {
            return ShareProbeStatus::Alive;
        }
        // Only folders at root: inspect up to 2 subfolders to confirm they are NOT empty copyright-wiped folders
        let sub_fids: Vec<String> = root_list
            .iter()
            .filter(|f| is_dir_item(f))
            .filter_map(|f| f.get("fid").and_then(|v| v.as_str()).map(ToString::to_string))
            .take(2)
            .collect();
        let mut saw_unknown = false;
        for sfid in sub_fids {
            match check_dir(sfid).await {
                Ok(sub_list) => {
                    if sub_list.iter().any(is_playable_video_item) {
                        return ShareProbeStatus::Alive;
                    }
                    // One more hop for 2-level season folders (e.g. Root -> Show -> Season 1 -> E01.mkv)
                    if let Some(deep_fid) = sub_list
                        .iter()
                        .filter(|f| is_dir_item(f))
                        .filter_map(|f| f.get("fid").and_then(|v| v.as_str()))
                        .next()
                    {
                        match check_dir(deep_fid.to_string()).await {
                            Ok(deep_list) => {
                                if deep_list
                                    .iter()
                                    .any(|f| is_playable_video_item(f) || is_dir_item(f))
                                {
                                    return ShareProbeStatus::Alive;
                                }
                            }
                            Err(ShareProbeStatus::Unknown) => saw_unknown = true,
                            Err(_) => {}
                        }
                    }
                }
                Err(ShareProbeStatus::Unknown) => saw_unknown = true,
                Err(_) => {}
            }
        }
        if saw_unknown {
            ShareProbeStatus::Unknown
        } else {
            self.mark_share_dead(share_url);
            ShareProbeStatus::ConfirmedDead
        }
    }

    /// Probes a Baidu Netdisk public share to filter cancelled/deleted (`errno=-21`/`105`/`-9`/`-7`/`140`)
    /// or empty shares before surfacing them to the user.
    async fn probe_baidu_share_status(
        &self,
        share_url: &str,
        passcode: &str,
    ) -> ShareProbeStatus {
        if self.is_share_dead(share_url) {
            return ShareProbeStatus::ConfirmedDead;
        }
        let Some(surl_raw) = extract_share_segment(share_url) else {
            return ShareProbeStatus::ConfirmedDead;
        };
        let surl = surl_raw.strip_prefix('1').unwrap_or(&surl_raw).to_string();
        let effective_pwd = if passcode.trim().is_empty() {
            extract_share_passcode_from_url(share_url).unwrap_or_default()
        } else {
            passcode.trim().to_string()
        };
        let user_cookie: String = self
            .snapshot()
            .pansou
            .drives
            .into_iter()
            .find(|d| d.enabled && d.provider == "baidu" && !d.credential.trim().is_empty())
            .map(|d| d.credential.trim().to_string())
            .unwrap_or_default();
        let mut combined_cookie = user_cookie.clone();

        if !effective_pwd.is_empty() {
            let verify_referer = format!("https://pan.baidu.com/share/init?surl={surl}");
            let mut v_req = self
                .http
                .post(format!(
                    "https://pan.baidu.com/share/verify?surl={}&app_id=250528&web=1&channel=chunlei&clienttype=0",
                    urlencoding_simple(&surl)
                ))
                .header("User-Agent", USER_AGENT)
                .header("Origin", "https://pan.baidu.com")
                .header("Referer", &verify_referer)
                .timeout(Duration::from_millis(2600))
                .form(&[("pwd", effective_pwd.as_str()), ("vcode", ""), ("vcode_str", "")]);
            if !user_cookie.is_empty() {
                v_req = v_req.header("Cookie", user_cookie.as_str());
            }
            let Ok(v_resp) = v_req.send().await else {
                return ShareProbeStatus::Unknown;
            };
            let mut bdclnd_from_header: Option<String> = None;
            for hdr in v_resp.headers().get_all(reqwest::header::SET_COOKIE) {
                if let Ok(raw_sc) = hdr.to_str() {
                    if let Some(val) = extract_cookie_value(raw_sc, "BDCLND") {
                        bdclnd_from_header = Some(val);
                        break;
                    }
                }
            }
            let Ok(vj) = v_resp.json::<Value>().await else {
                return ShareProbeStatus::Unknown;
            };
            let errno = vj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
            if matches!(errno, -21 | -9 | -7 | 105 | 140 | -12) {
                self.mark_share_dead(share_url);
                return ShareProbeStatus::ConfirmedDead;
            }
            if errno != 0 {
                return ShareProbeStatus::Unknown;
            }
            let bdclnd_from_json = vj
                .get("randsk")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(normalize_baidu_bdclnd);
            if let Some(bdclnd) = bdclnd_from_header.or(bdclnd_from_json) {
                combined_cookie = if user_cookie.is_empty() {
                    format!("BDCLND={bdclnd}")
                } else {
                    upsert_cookie_pair(&user_cookie, "BDCLND", &bdclnd)
                };
            }
        }

        let share_referer = format!("https://pan.baidu.com/s/1{surl}");
        let mut l_req = self
            .http
            .get(format!(
                "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&root=1&shorturl={}&page=1&num=20",
                urlencoding_simple(&surl)
            ))
            .header("User-Agent", USER_AGENT)
            .header("Referer", &share_referer)
            .timeout(Duration::from_millis(2600));
        if !combined_cookie.is_empty() {
            l_req = l_req.header("Cookie", combined_cookie.as_str());
        }
        let Ok(l_resp) = l_req.send().await else {
            return ShareProbeStatus::Unknown;
        };
        let Ok(lj) = l_resp.json::<Value>().await else {
            return ShareProbeStatus::Unknown;
        };
        let list_errno = lj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
        if matches!(list_errno, -21 | -9 | -7 | 105 | 140 | -1) {
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        if list_errno != 0 {
            return ShareProbeStatus::Unknown;
        }
        let Some(arr) = lj.get("list").and_then(|v| v.as_array()) else {
            return ShareProbeStatus::Unknown;
        };
        if arr.is_empty() {
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        let has_playable_or_dir = arr.iter().any(|f| {
            let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            if is_dir {
                return true;
            }
            let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            is_playable_video_item(&norm)
        });
        if has_playable_or_dir {
            ShareProbeStatus::Alive
        } else {
            self.mark_share_dead(share_url);
            ShareProbeStatus::ConfirmedDead
        }
    }

    pub async fn search_pansou_with_stats(
        &self,
        keyword: &str,
        auto_filter_dead: bool,
    ) -> Result<PanSouSearchResult, String> {
        let cfg = self.snapshot().pansou;
        if !cfg.enabled {
            return Err("PanSou 盘搜开关未开启，请在个人中心开启后再试".to_string());
        }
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
                    res.hits.retain(|h| !self.is_share_dead(&h.share_url));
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
                if matches!(h.provider.as_str(), "quark" | "uc" | "baidu") {
                    verifiable.push(h);
                } else {
                    others.push(h);
                }
            }
            let sem = Arc::new(tokio::sync::Semaphore::new(10));
            let probe_slice: Vec<PanSouHit> = verifiable.into_iter().take(24).collect();
            let mut statuses = vec![ShareProbeStatus::Unknown; probe_slice.len()];
            let mut futs = futures_util::stream::FuturesUnordered::new();
            for (idx, h) in probe_slice.iter().enumerate() {
                let sem_c = sem.clone();
                let provider = h.provider.clone();
                let share_url = h.share_url.clone();
                let passcode = h.passcode.clone();
                futs.push(async move {
                    let _permit = sem_c.acquire().await.ok();
                    let status = tokio::time::timeout(
                        Duration::from_millis(3500),
                        async {
                            if provider == "baidu" {
                                self.probe_baidu_share_status(&share_url, &passcode).await
                            } else {
                                self.probe_quark_uc_share_status(&provider, &share_url, &passcode).await
                            }
                        },
                    )
                    .await
                    .unwrap_or(ShareProbeStatus::Unknown);
                    (idx, status)
                });
            }
            let probe_deadline = tokio::time::Instant::now() + Duration::from_millis(7500);
            use futures_util::StreamExt;
            while let Ok(Some((idx, status))) =
                tokio::time::timeout_at(probe_deadline, futs.next()).await
            {
                statuses[idx] = status;
            }
            // Any items whose probe did not finish before `probe_deadline` remain `Unknown`
            // and are retained (ranked after `Alive`) rather than silently dropped.
            let probed: Vec<(PanSouHit, ShareProbeStatus)> =
                probe_slice.into_iter().zip(statuses).collect();
            let (kept_hits, dead_cnt) = apply_probe_outcomes(probed, others);
            filtered_dead_count = dead_cnt;
            hits = kept_hits;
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

        let res = match prov.as_str() {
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
        };
        if let Err(ref err_msg) = res {
            if err_msg.contains("未找到可播放视频")
                || err_msg.contains("分享已失效")
                || err_msg.contains("分享地址已失效")
                || err_msg.contains("已被取消")
                || err_msg.contains("分享校验失败")
                || err_msg.contains("已过期")
                || err_msg.contains("不存在")
                || err_msg.contains("提取码错误")
            {
                self.mark_share_dead(share_url);
            }
        }
        res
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
        let hls_is_m3u8 = hls_url
            .as_deref()
            .map(|u| {
                let l = u.to_ascii_lowercase();
                l.contains(".m3u8") || l.contains("m3u8")
            })
            .unwrap_or(false);
        let (chosen_url, is_hls, browser_compat) = if prefer_safe_hls && hls_url.is_some() {
            (hls_url.clone().unwrap(), hls_is_m3u8, true)
        } else if let Some(du) = direct_url.clone() {
            (du, false, false)
        } else if let Some(hu) = hls_url.clone() {
            (hu, hls_is_m3u8, true)
        } else {
            return Err("阿里云盘未返回有效直链".to_string());
        };
        let needs_native_audio = !browser_compat && !is_hls && audio_risk;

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
            "browser_compat": browser_compat,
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
        let share_referer = format!("https://pan.baidu.com/s/1{surl}");
        let effective_pwd = if passcode.trim().is_empty() {
            extract_share_passcode_from_url(share_url).unwrap_or_default()
        } else {
            passcode.trim().to_string()
        };
        let cookie = drive.credential.trim().to_string();
        let mut combined_cookie = cookie.clone();

        if !effective_pwd.is_empty() {
            let verify_referer = format!("https://pan.baidu.com/share/init?surl={surl}");
            if let Ok(v_resp) = self
                .http
                .post(format!(
                    "https://pan.baidu.com/share/verify?surl={}&app_id=250528&web=1&channel=chunlei&clienttype=0",
                    urlencoding_simple(&surl)
                ))
                .header("User-Agent", USER_AGENT)
                .header("Cookie", &cookie)
                .header("Origin", "https://pan.baidu.com")
                .header("Referer", &verify_referer)
                .form(&[("pwd", effective_pwd.as_str()), ("vcode", ""), ("vcode_str", "")])
                .send()
                .await
            {
                let mut bdclnd_from_header: Option<String> = None;
                for hdr in v_resp.headers().get_all(reqwest::header::SET_COOKIE) {
                    if let Ok(raw_sc) = hdr.to_str() {
                        if let Some(val) = extract_cookie_value(raw_sc, "BDCLND") {
                            bdclnd_from_header = Some(val);
                            break;
                        }
                    }
                }
                let v_text = v_resp.text().await.unwrap_or_default();
                let mut bdclnd_from_json: Option<String> = None;
                if let Ok(vj) = serde_json::from_str::<Value>(&v_text) {
                    let errno = vj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
                    if errno != 0 {
                        return Err(baidu_errno_message(errno, "校验提取码"));
                    }
                    bdclnd_from_json = vj
                        .get("randsk")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| normalize_baidu_bdclnd(s));
                }
                if let Some(bdclnd) = bdclnd_from_header.or(bdclnd_from_json) {
                    combined_cookie = upsert_cookie_pair(&cookie, "BDCLND", &bdclnd);
                }
            }
        }

        let list_text = self
            .http
            .get(format!(
                "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&root=1&shorturl={}&page=1&num=100",
                urlencoding_simple(&surl)
            ))
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &combined_cookie)
            .header("Referer", &share_referer)
            .send()
            .await
            .map_err(|e| format!("拉取百度网盘分享目录失败: {e}"))?
            .text()
            .await
            .map_err(|e| format!("读取百度网盘分享目录响应失败: {e}"))?;
        let list_resp: Value = serde_json::from_str(&list_text)
            .map_err(|e| format!("百度网盘分享目录解析失败: {e}"))?;
        let list_errno = list_resp.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
        if list_errno != 0 {
            return Err(baidu_errno_message(list_errno, "读取分享目录"));
        }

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
        let mut current_dirs: Vec<String> = Vec::new();
        for f in list_resp.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
            let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            if is_dir {
                if let Some(path) = f.get("path").and_then(|v| v.as_str()) {
                    current_dirs.push(path.to_string());
                }
            } else if is_playable_video_item(&norm) {
                videos.push(("root".to_string(), norm));
            }
        }
        let needs_more_baidu = |vids: &[(String, Value)]| -> bool {
            if vids.is_empty() {
                return true;
            }
            match episode.filter(|&e| e > 0) {
                Some(ep) => !has_exact_episode_match(vids, ep),
                None => false,
            }
        };
        if needs_more_baidu(&videos) && shareid > 0 && uk > 0 {
            for _depth in 0..3 {
                if current_dirs.is_empty() || !needs_more_baidu(&videos) {
                    break;
                }
                let mut next_dirs: Vec<String> = Vec::new();
                for dir_path in current_dirs.into_iter().take(6) {
                    if let Ok(sr) = self
                        .http
                        .get(format!(
                            "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&shareid={}&uk={}&dir={}&page=1&num=100",
                            shareid,
                            uk,
                            urlencoding_simple(&dir_path)
                        ))
                        .header("User-Agent", USER_AGENT)
                        .header("Cookie", &combined_cookie)
                        .header("Referer", &share_referer)
                        .send()
                        .await
                    {
                        if let Ok(stxt) = sr.text().await {
                            if let Ok(sj) = serde_json::from_str::<Value>(&stxt) {
                                if sj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
                                    continue;
                                }
                                for f in sj.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                                    let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
                                    let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
                                    let mut norm = f.clone();
                                    norm["file_name"] = json!(name);
                                    if is_dir {
                                        if let Some(path) = f.get("path").and_then(|v| v.as_str()) {
                                            next_dirs.push(path.to_string());
                                        }
                                    } else if is_playable_video_item(&norm) {
                                        videos.push((dir_path.clone(), norm));
                                    }
                                }
                            }
                        }
                    }
                    if !needs_more_baidu(&videos) {
                        break;
                    }
                }
                current_dirs = next_dirs;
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

        // Fetch bdstoken so /api/create and /share/transfer pass Baidu's CSRF validation.
        let mut bdstoken: Option<String> = None;
        if let Ok(tok_resp) = self
            .http
            .get("https://pan.baidu.com/api/gettemplatevariable?fields=%5B%22bdstoken%22%5D")
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &cookie)
            .header("Referer", "https://pan.baidu.com/disk/main")
            .send()
            .await
        {
            if let Ok(tok_txt) = tok_resp.text().await {
                if let Ok(tv) = serde_json::from_str::<Value>(&tok_txt) {
                    if let Some(tok) = tv
                        .pointer("/result/bdstoken")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        bdstoken = Some(tok.to_string());
                    }
                }
            }
        }
        let bds_qs = bdstoken
            .as_deref()
            .map(|t| format!("&bdstoken={}", urlencoding_simple(t)))
            .unwrap_or_default();

        let target_dir = format!("/{}", temp_folder_name.trim_matches('/'));
        let _ = self
            .http
            .post(format!(
                "https://pan.baidu.com/api/create?a=commit&channel=chunlei&web=1&clienttype=0{bds_qs}"
            ))
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &cookie)
            .header("Referer", "https://pan.baidu.com/disk/main")
            .form(&[("path", target_dir.as_str()), ("isdir", "1"), ("block_list", "[]")])
            .send()
            .await;

        let tr_text = self
            .http
            .post(format!(
                "https://pan.baidu.com/share/transfer?shareid={shareid}&from={uk}&ondup=newcopy&async=0&channel=chunlei&web=1&clienttype=0{bds_qs}"
            ))
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &combined_cookie)
            .header("Origin", "https://pan.baidu.com")
            .header("Referer", &share_referer)
            .form(&[
                ("fsidlist", format!("[{fs_id}]")),
                ("path", target_dir.clone()),
            ])
            .send()
            .await
            .map_err(|e| format!("百度网盘临时转存失败: {e}"))?
            .text()
            .await
            .map_err(|e| format!("读取百度网盘转存响应失败: {e}"))?;
        let tr_resp: Value = serde_json::from_str(&tr_text)
            .map_err(|e| format!("百度网盘转存响应解析失败: {e}"))?;
        let tr_errno = tr_resp.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
        if tr_errno != 0 {
            return Err(baidu_errno_message(tr_errno, "临时转存"));
        }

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

        let target_param = if saved_fsid > 0 {
            format!("[{saved_fsid}]")
        } else {
            urlencoding_simple(&json!([saved_path]).to_string())
        };
        let meta_url_1 = format!("https://pan.baidu.com/api/filemetas?dlink=1&target={target_param}");
        let mut dlink: Option<String> = None;
        if let Ok(mr) = self
            .http
            .get(&meta_url_1)
            .header("Cookie", &cookie)
            .header("User-Agent", "netdisk;P2SP;3.0.0.8")
            .header("Referer", "https://pan.baidu.com/disk/main")
            .send()
            .await
        {
            if let Ok(mtxt) = mr.text().await {
                if let Ok(mv) = serde_json::from_str::<Value>(&mtxt) {
                    dlink = mv
                        .pointer("/info/0/dlink")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                }
            }
        }
        if dlink.is_none() {
            let meta_url_2 = format!(
                "https://pan.baidu.com/api/filemetas?dlink=1&thumb=0&extra=0&target={target_param}"
            );
            let retry_txt = self
                .http
                .get(&meta_url_2)
                .header("Cookie", &cookie)
                .header("User-Agent", "netdisk;P2SP;3.0.0.8")
                .header("Referer", "https://pan.baidu.com/disk/main")
                .send()
                .await
                .map_err(|e| format!("获取百度网盘直链失败: {e}"))?
                .text()
                .await
                .map_err(|e| format!("读取百度网盘直链响应失败: {e}"))?;
            let meta_resp: Value = serde_json::from_str(&retry_txt)
                .map_err(|e| format!("百度网盘直链解析失败: {e}"))?;
            let meta_errno = meta_resp.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
            if meta_errno != 0 {
                return Err(baidu_errno_message(meta_errno, "获取直链"));
            }
            dlink = meta_resp
                .pointer("/info/0/dlink")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
        }
        let dlink = dlink
            .ok_or_else(|| "百度网盘未返回直链（请确认 Cookie 含有效 BDUSS/STOKEN 且空间充足）".to_string())?;

        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, browser_compat) =
            analyze_media_compat(&file_name);
        let needs_remux = !browser_compat;
        let needs_native_audio = !browser_compat && is_ddp_or_mkv;

        Ok(json!({
            "ok": true,
            "provider": "baidu",
            "file_name": file_name,
            "temp_file_id": saved_path,
            "stream_url": dlink,
            "raw_download_url": dlink,
            "is_hls": false,
            "is_mkv": is_mkv,
            "is_dolby_vision": is_dolby_vision,
            "browser_compat": browser_compat,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "headers": {
                "Cookie": cookie,
                "User-Agent": "netdisk;P2SP;3.0.0.8",
                "Referer": "https://pan.baidu.com/"
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn fetch_123pan_json(
        &self,
        origins: &[String],
        path_and_query: &str,
        post_body: Option<&Value>,
        drive: Option<&CloudDriveAccount>,
    ) -> Result<(String, Value), String> {
        let mut last_err = String::new();
        for origin in origins {
            let url = format!("{origin}{path_and_query}");
            let mut req = match post_body {
                Some(body) => self.http.post(&url).json(body),
                None => self.http.get(&url),
            }
            .header("User-Agent", USER_AGENT)
            .header("Origin", origin.as_str())
            .header("Referer", format!("{origin}/"));
            if let Some(d) = drive {
                if !d.credential.trim().is_empty() {
                    req = req.header("Authorization", format!("Bearer {}", d.credential.trim()));
                }
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("{origin} 请求失败: {e}");
                    continue;
                }
            };
            let status = resp.status();
            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    last_err = format!("{origin} 读取响应失败: {e}");
                    continue;
                }
            };
            if !status.is_success() {
                let snippet: String = text.trim().chars().take(80).collect();
                last_err = format!("{origin} 返回 HTTP {} ({snippet})", status.as_u16());
                continue;
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(val) => {
                    let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
                    if code == 0 {
                        return Ok((origin.clone(), val));
                    }
                    let msg = val
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("接口返回异常");
                    // Valid JSON business error from a reachable 123Pan node: stop immediately
                    // instead of trying fallback domains that may mask it with HTTP 404 HTML.
                    return Err(pan123_business_error(code, msg));
                }
                Err(_) => {
                    let snippet: String = text.trim().chars().take(80).collect();
                    last_err = format!("{origin} 返回非 JSON 响应（可能域名变更或触发风控）: {snippet}");
                }
            }
        }
        Err(if last_err.is_empty() {
            "123 云盘所有节点均请求失败".to_string()
        } else {
            last_err
        })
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
        let effective_pwd = if passcode.trim().is_empty() {
            extract_share_passcode_from_url(share_url).unwrap_or_default()
        } else {
            passcode.trim().to_string()
        };
        let origins = extract_123pan_candidate_origins(share_url);
        let root_path = format!(
            "/b/api/share/get?limit=100&next=1&orderBy=file_name&orderDirection=asc&shareKey={}&SharePwd={}&ParentFileId=0&Page=1",
            urlencoding_simple(&share_key),
            urlencoding_simple(&effective_pwd),
        );
        let (working_origin, list_resp) = self
            .fetch_123pan_json(&origins, &root_path, None, drive)
            .await
            .map_err(|e| format!("拉取 123 云盘目录失败: {e}"))?;

        let mut videos: Vec<(String, Value)> = Vec::new();
        let mut current_folders: Vec<u64> = Vec::new();
        for f in list_resp
            .pointer("/data/InfoList")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let is_folder = f.get("Type").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            let name = f.get("FileName").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            norm["size"] = f.get("Size").cloned().unwrap_or(json!(0));
            if is_folder {
                if let Some(fid) = f.get("FileId").and_then(|v| v.as_u64()) {
                    current_folders.push(fid);
                }
            } else if is_playable_video_item(&norm) {
                videos.push(("0".to_string(), norm));
            }
        }

        let needs_more_123 = |vids: &[(String, Value)]| -> bool {
            if vids.is_empty() {
                return true;
            }
            match episode.filter(|&e| e > 0) {
                Some(ep) => !has_exact_episode_match(vids, ep),
                None => false,
            }
        };
        if needs_more_123(&videos) {
            let sub_origins = vec![working_origin.clone()];
            for _depth in 0..2 {
                if current_folders.is_empty() || !needs_more_123(&videos) {
                    break;
                }
                let mut next_folders: Vec<u64> = Vec::new();
                for parent_fid in current_folders.into_iter().take(6) {
                    let sub_path = format!(
                        "/b/api/share/get?limit=100&next=1&orderBy=file_name&orderDirection=asc&shareKey={}&SharePwd={}&ParentFileId={}&Page=1",
                        urlencoding_simple(&share_key),
                        urlencoding_simple(&effective_pwd),
                        parent_fid,
                    );
                    if let Ok((_, sub_resp)) =
                        self.fetch_123pan_json(&sub_origins, &sub_path, None, drive).await
                    {
                        for f in sub_resp
                            .pointer("/data/InfoList")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default()
                        {
                            let is_folder = f.get("Type").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
                            let name = f.get("FileName").and_then(|v| v.as_str()).unwrap_or("");
                            let mut norm = f.clone();
                            norm["file_name"] = json!(name);
                            norm["size"] = f.get("Size").cloned().unwrap_or(json!(0));
                            if is_folder {
                                if let Some(fid) = f.get("FileId").and_then(|v| v.as_u64()) {
                                    next_folders.push(fid);
                                }
                            } else if is_playable_video_item(&norm) {
                                videos.push((parent_fid.to_string(), norm));
                            }
                        }
                    }
                    if !needs_more_123(&videos) {
                        break;
                    }
                }
                current_folders = next_folders;
            }
        }

        let (_, picked) = pick_best_video_for_episode(&videos, episode)
            .ok_or_else(|| "123 云盘该分享暂未发现可播放视频文件（可能已失效、需提取码或为压缩包）".to_string())?;
        let file_id = picked.get("FileId").and_then(|v| v.as_u64()).unwrap_or(0);
        let s3_key = picked
            .get("S3KeyFlag")
            .or_else(|| picked.get("S3keyFlag"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let etag = picked.get("Etag").and_then(|v| v.as_str()).unwrap_or("");
        let size = picked.get("Size").and_then(|v| v.as_u64()).unwrap_or(0);
        let file_name = picked.get("FileName").and_then(|v| v.as_str()).unwrap_or(title).to_string();

        let dl_origins = {
            let mut list = vec![working_origin.clone()];
            for o in &origins {
                if !list.contains(o) {
                    list.push(o.clone());
                }
            }
            list
        };
        let dl_body = json!({
            "ShareKey": share_key,
            "FileID": file_id,
            "S3keyFlag": s3_key,
            "Size": size,
            "Etag": etag
        });
        let (dl_origin, dl_resp) = self
            .fetch_123pan_json(&dl_origins, "/b/api/share/download/info", Some(&dl_body), drive)
            .await
            .map_err(|e| format!("获取 123 云盘直链失败: {e}"))?;
        let raw_dl_url = dl_resp
            .pointer("/data/DownloadURL")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "123 云盘未返回直链（大文件可能需要登录 Token 或限流）".to_string())?;
        let direct_url = decode_123pan_download_url(raw_dl_url);
        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, browser_compat) =
            analyze_media_compat(&file_name);
        let needs_remux = !browser_compat;
        let needs_native_audio = !browser_compat && is_ddp_or_mkv;

        Ok(json!({
            "ok": true,
            "provider": "123",
            "file_name": file_name,
            "stream_url": direct_url,
            "raw_download_url": direct_url,
            "is_hls": false,
            "is_mkv": is_mkv,
            "is_dolby_vision": is_dolby_vision,
            "browser_compat": browser_compat,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "headers": {
                "Referer": format!("{dl_origin}/"),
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
        for page in 1..=2 {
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
                .timeout(Duration::from_secs(4))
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

        // Step 2: When user selected a specific file from the Cloud Directory Browser, fetch its parent folder ONCE
        // with the fresh `stoken` so `share_fid_token` always passes Quark/UC's cryptographic token validation!
        let (parent_dir_fid, share_fid, share_fid_token, file_name, episodes_found) =
            if let Some(ov_fid) = ov.file_id.as_deref().filter(|s| !s.trim().is_empty()) {
                let pdir = ov
                    .parent_dir_fid
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("0")
                    .to_string();
                let dir_items = self
                    .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &pdir)
                    .await
                    .unwrap_or_default();
                let fresh_item = dir_items
                    .iter()
                    .find(|f| f.get("fid").and_then(|v| v.as_str()) == Some(ov_fid.trim()));
                let fresh_token = fresh_item
                    .and_then(|f| f.get("share_fid_token").and_then(|v| v.as_str()))
                    .map(ToString::to_string)
                    .unwrap_or_else(|| ov.file_token.clone().unwrap_or_default());
                let resolved_name = fresh_item
                    .and_then(|f| f.get("file_name").and_then(|v| v.as_str()))
                    .map(ToString::to_string)
                    .or_else(|| ov.file_name.as_deref().filter(|s| !s.trim().is_empty()).map(ToString::to_string))
                    .unwrap_or_else(|| title.to_string());
                (pdir, ov_fid.trim().to_string(), fresh_token, resolved_name, dir_items.len().max(1))
            } else {
                // Recursively inspect root + up to 3 subfolder levels with a hard 5.5s scan budget so giant mega-shares never stall playback!
                let scan_started = Instant::now();
                let scan_budget = Duration::from_millis(5500);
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
                    if !vids.is_empty() && scan_started.elapsed() >= scan_budget {
                        return true;
                    }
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
                    for (dir_fid, _) in dirs_l1.into_iter().take(6) {
                        if scan_started.elapsed() >= scan_budget && !videos.is_empty() {
                            break;
                        }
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
                        for (dir_fid, _) in dirs_l2.into_iter().take(5) {
                            if scan_started.elapsed() >= scan_budget && !videos.is_empty() {
                                break;
                            }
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
                            for (dir_fid, _) in dirs_l3.into_iter().take(4) {
                                if scan_started.elapsed() >= scan_budget && !videos.is_empty() {
                                    break;
                                }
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

        // Step 3.5: Pre-prune old temp files in `Biro临时直链` when >= 3 exist (keeping the 1 most recent)
        // so free 10GB accounts don't silently fail with quota full!
        if let Ok(list_r) = self
            .http
            .get(format!(
                "{api_base}/file/sort?pr=ucpro&fr=pc&pdir_fid={temp_dir_fid}&_page=1&_size=100&_sort=file_type:asc,updated_at:desc"
            ))
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .timeout(Duration::from_secs(4))
            .send()
            .await
        {
            if let Ok(lv) = list_r.json::<Value>().await {
                if let Some(items) = lv.pointer("/data/list").and_then(|v| v.as_array()) {
                    if items.len() >= 3 {
                        let mut dated: Vec<(u64, String)> = items
                            .iter()
                            .filter_map(|it| {
                                let fid = it.get("fid").and_then(|v| v.as_str())?.trim();
                                if fid.is_empty() {
                                    return None;
                                }
                                let ts = it
                                    .get("updated_at")
                                    .or_else(|| it.get("l_updated_at"))
                                    .or_else(|| it.get("created_at"))
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                Some((ts, fid.to_string()))
                            })
                            .collect();
                        if dated.len() >= 3 {
                            dated.sort_by_key(|(ts, _)| *ts);
                            let remove_count = dated.len().saturating_sub(1);
                            let oldest_fids: Vec<String> = dated
                                .into_iter()
                                .take(remove_count)
                                .map(|(_, fid)| fid)
                                .collect();
                            if !oldest_fids.is_empty() {
                                let http_cl = self.http.clone();
                                let del_url = format!("{api_base}/file/delete?pr=ucpro&fr=pc");
                                let cred = drive.credential.clone();
                                let orig = origin.to_string();
                                let refr = referer.clone();
                                let handle = tokio::spawn(async move {
                                    let _ = http_cl
                                        .post(&del_url)
                                        .header("Cookie", &cred)
                                        .header("Origin", &orig)
                                        .header("Referer", &refr)
                                        .json(&json!({
                                            "action_type": 2,
                                            "filelist": oldest_fids,
                                            "exclude_fids": []
                                        }))
                                        .timeout(Duration::from_secs(5))
                                        .send()
                                        .await;
                                });
                                let _ = tokio::time::timeout(Duration::from_millis(1800), handle).await;
                            }
                        }
                    }
                }
            }
        }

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

        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, direct_browser_compat) =
            analyze_media_compat(&file_name);
        let is_browser_risky = !direct_browser_compat;
        let is_desktop = ov.client_mode.as_deref() == Some("desktop");
        // Quark v2/play defaults to fmp4 whenever fmp4 is included in supports; request pure m3u8
        // first for web/mobile or browser-risky files, then fall back to fmp4,m3u8 if empty.
        let request_m3u8_first = !is_desktop || is_browser_risky;
        let prefer_m3u8_entry = !is_desktop && is_browser_risky;
        let v2_supports = if request_m3u8_first { "m3u8" } else { "fmp4,m3u8" };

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
                "supports": v2_supports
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
        let mut hls_is_m3u8 = false;
        let mut hls_is_browser_compat = false;
        if let Ok(r) = hls_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(list) = v.pointer("/data/video_list").and_then(|x| x.as_array()) {
                    if let Some((rlbl, u, is_m3u8, is_compat)) =
                        select_best_quark_v2_play_stream_detailed(
                            list,
                            prefer_m3u8_entry || request_m3u8_first,
                        )
                    {
                        hls_res_label = rlbl;
                        hls_url = Some(u);
                        hls_is_m3u8 = is_m3u8;
                        hls_is_browser_compat = is_compat;
                    }
                }
            }
        }
        if hls_url.is_none() && request_m3u8_first {
            if let Ok(r) = self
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
                .send()
                .await
            {
                if let Ok(v) = r.json::<Value>().await {
                    if let Some(list) = v.pointer("/data/video_list").and_then(|x| x.as_array()) {
                        if let Some((rlbl, u, is_m3u8, is_compat)) =
                            select_best_quark_v2_play_stream_detailed(list, true)
                        {
                            hls_res_label = rlbl;
                            hls_url = Some(u);
                            hls_is_m3u8 = is_m3u8;
                            hls_is_browser_compat = is_compat;
                        }
                    }
                }
            }
        }

        let prefer_safe_hls =
            !is_desktop && (is_browser_risky || ov.client_mode.as_deref() == Some("mobile"));
        let v2_browser_compat = hls_is_m3u8 || hls_is_browser_compat;

        let (chosen_url, is_hls, browser_compat) = if prefer_safe_hls && hls_url.is_some() {
            (hls_url.clone().unwrap(), hls_is_m3u8, v2_browser_compat)
        } else if let Some(du) = direct_url.clone() {
            (du, false, direct_browser_compat)
        } else if let Some(hu) = hls_url.clone() {
            (hu, hls_is_m3u8, v2_browser_compat)
        } else {
            return Err(if dl_err_msg.is_empty() {
                "获取网盘播放直链失败（Cookie 可能已过期，请重新复制网盘 Cookie）".to_string()
            } else {
                format!("获取网盘播放直链失败: {dl_err_msg}")
            });
        };
        let needs_native_audio = !browser_compat && !is_hls && is_ddp_or_mkv;
        let needs_remux = !browser_compat && !is_hls;

        Ok(json!({
            "ok": true,
            "provider": drive.provider,
            "file_name": file_name,
            "temp_file_id": saved_fid,
            "stream_url": chosen_url,
            "raw_download_url": direct_url,
            "hls_url": hls_url,
            "hls_is_m3u8": hls_is_m3u8,
            "hls_resolution": hls_res_label,
            "is_hls": is_hls,
            "is_mkv": is_mkv,
            "browser_compat": browser_compat,
            "is_dolby_vision": is_dolby_vision,
            "needs_remux": needs_remux,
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
        let (cfg,generation)=self.snapshot_with_generation();
        let stremio_cfg=cfg.stremio_magnet;
        let addons: Vec<SavedStremioAddon> = stremio_cfg
            .addons
            .into_iter()
            .filter(|a| a.enabled)
            .collect();
        let mf_proxy_url = stremio_cfg.mediaflow_proxy_url;
        let mf_api_password = stremio_cfg.mediaflow_api_password;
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
            let proxy_url = mf_proxy_url.clone();
            let proxy_pw = mf_api_password.clone();
            futs.push(async move {
                let mut out = Vec::new();
                let Ok(client) = StremioAddonClient::from_manifest_url(&addon.manifest_url) else {
                    return out;
                };
                let Ok(cands) = client.fetch_streams(&addon.id, &mt, &iid).await else {
                    return out;
                };
                for c in cands.into_iter().take(8) {
                    let is_http = c.url.starts_with("http://") || c.url.starts_with("https://");
                    let is_magnet = c.url.starts_with("magnet:");
                    if !is_http && !is_magnet {
                        continue;
                    }
                    // Filter out dead 0-seeder Torrentio/Stremio magnets so unplayable torrents never pollute player lines
                    let seeders = parse_stremio_seeders(&c.label);
                    if is_magnet && seeders == Some(0) {
                        continue;
                    }
                    let (q_tag, q_score) = classify_quality_tag(&c.label);
                    let seeder_bonus: i32 = seeders
                        .map(|n| (n.min(200) as i32) / 2)
                        .unwrap_or(0);
                    let tracker_bonus: i32 = if is_magnet && c.url.contains("&tr=") { 30 } else { 0 };
                    let final_url = if is_http {
                        wrap_mediaflow_stream_url(&c.url, &proxy_url, &proxy_pw)
                    } else {
                        format!("biro-hub://magnet?magnet={}", urlencoding_simple(&c.url))
                    };
                    out.push(PremiumStreamItem {
                        channel: if is_http { "stremio".into() } else { "magnet".into() },
                        label: format!("{} · {}", addon.name, c.label.chars().take(36).collect::<String>()),
                        quality: format!("{q_tag} · 无水印"),
                        url: final_url,
                        playable_immediately: is_http,
                        share_url: None,
                        passcode: None,
                        provider: Some(addon.id.clone()),
                        magnet: if is_magnet { Some(c.url) } else { None },
                        score: (if is_http { 920 } else { 840 }) + q_score + seeder_bonus + tracker_bonus,
                    });
                }
                out
            });
        }

        let mut all = Vec::new();
        for batch in futures_util::future::join_all(futs).await {
            all.extend(batch);
        }
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return Vec::new();}
        self.admit_stremio_direct_results(generation,item_id,&all);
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

        let cache_dir = self.torrent_cache_dir();
        let _ = std::fs::create_dir_all(&cache_dir);

        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("--http-api-listen-addr")
            .arg(&listen_addr)
            .arg("--peer-connect-timeout")
            .arg("3s")
            .arg("--peer-read-write-timeout")
            .arg("5s")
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
    pub async fn start_rqbit_magnet_stream(
        &self,
        magnet_url: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let trimmed_magnet = magnet_url.trim();
        let info_hash = extract_magnet_btih(trimmed_magnet)
            .ok_or_else(|| "无效的磁力链接（需以 magnet:?xt=urn:btih: 开头）".to_string())?;

        let cfg = self.snapshot().stremio_magnet;
        if !cfg.rqbit_enabled {
            return Err("尚未启用本地 rqbit 磁力边下边播引擎，请前往「我的 → 扩展源与磁力」开启".to_string());
        }
        let base = cfg.rqbit_url.trim_end_matches('/');
        self.ensure_rqbit_running(base).await?;

        // Enrich bare magnet links with fast HTTP + UDP public trackers (HTTP trackers bypass ISP UDP throttling!)
        let mut enriched_magnet = trimmed_magnet.to_string();
        for tr in [
            "http://tracker.opentrackr.org:1337/announce",
            "http://open.acgnxtracker.com:80/announce",
            "http://t.nyaatracker.com/announce",
            "http://tracker.gbitt.info:80/announce",
            "http://tracker.bt4g.com:2095/announce",
            "udp://tracker.opentrackr.org:1337/announce",
            "udp://open.stealth.si:80/announce",
            "udp://tracker.torrent.eu.org:451/announce",
            "udp://exodus.desync.com:6969/announce",
            "udp://tracker.dler.org:6969/announce",
            "udp://open.demonii.com:1337/announce",
            "udp://tracker.moeking.me:6969/announce",
        ] {
            let enc = urlencoding_simple(tr);
            if !enriched_magnet.contains(&enc) {
                enriched_magnet.push_str("&tr=");
                enriched_magnet.push_str(&enc);
            }
        }

        // Fast Step 1: Resolve torrent file list with `list_only=true` (ZERO disk allocation for 200GB+ season packs!)
        // Allow 6.0s for P2P DHT/tracker metadata handshake on cold magnets.
        let mut preselected_only_files: Option<(usize, String, u64)> = None;
        if let Ok(lo_resp) = self
            .http
            .post(format!("{base}/torrents?list_only=true"))
            .timeout(Duration::from_millis(6000))
            .body(enriched_magnet.clone())
            .send()
            .await
        {
            if lo_resp.status().is_success() {
                if let Ok(lo_val) = lo_resp.json::<Value>().await {
                    let lo_files = lo_val
                        .pointer("/details/files")
                        .or_else(|| lo_val.get("files"))
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if !lo_files.is_empty() {
                        let mut lo_videos: Vec<(String, Value)> = Vec::new();
                        for (i, f) in lo_files.iter().enumerate() {
                            let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            let size = f.get("length").and_then(|v| v.as_u64()).unwrap_or(0);
                            let item = json!({ "idx": i, "file_name": name, "size": size });
                            if is_playable_video_item(&item) || name.to_ascii_lowercase().ends_with(".avi") {
                                lo_videos.push((i.to_string(), item));
                            }
                        }
                        if let Some((_, picked)) = pick_best_video_for_episode(&lo_videos, episode) {
                            preselected_only_files = Some((
                                picked.get("idx").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                                picked.get("file_name").and_then(|v| v.as_str()).unwrap_or("video").to_string(),
                                picked.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                            ));
                        }
                    }
                }
            }
        }

        let add_url = match &preselected_only_files {
            Some((idx, _, _)) => format!("{base}/torrents?overwrite=true&only_files={idx}"),
            None => format!("{base}/torrents?overwrite=true"),
        };

        let add_http_resp = self
            .http
            .post(&add_url)
            .timeout(Duration::from_millis(14000))
            .body(enriched_magnet)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "该磁力做种节点不足或元数据超时，建议切换其他磁力或网盘线路".to_string()
                } else {
                    format!("提交磁力任务到 rqbit 失败: {e}")
                }
            })?;

        let add_status = add_http_resp.status();
        let add_text = add_http_resp.text().await.unwrap_or_default();
        let (torrent_id, mut files): (u64, Vec<Value>) = if add_status.is_success() {
            let add_resp: Value = serde_json::from_str(&add_text)
                .map_err(|e| format!("解析 rqbit 任务失败: {e}"))?;
            let tid = add_resp
                .get("id")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "rqbit 未返回任务 ID".to_string())?;
            let initial_files = add_resp
                .pointer("/details/files")
                .or_else(|| add_resp.get("files"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            (tid, initial_files)
        } else if add_status.as_u16() == 400 || add_status.as_u16() == 409 {
            // Torrent may already exist in rqbit — locate existing torrent ID by info_hash and reuse it!
            let mut reused_id: Option<u64> = None;
            if let Ok(list_r) = self
                .http
                .get(format!("{base}/torrents"))
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                if let Ok(lv) = list_r.json::<Value>().await {
                    let arr = lv
                        .get("torrents")
                        .and_then(|x| x.as_array())
                        .or_else(|| lv.as_array());
                    if let Some(torrents) = arr {
                        for t in torrents {
                            let thash = t
                                .get("info_hash")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            if !thash.is_empty() && thash.eq_ignore_ascii_case(&info_hash) {
                                reused_id = t.get("id").and_then(|v| v.as_u64());
                                break;
                            }
                        }
                    }
                }
            }
            match reused_id {
                Some(tid) => (tid, Vec::new()),
                None => {
                    let snippet: String = add_text.trim().chars().take(160).collect();
                    return Err(format!(
                        "rqbit 拒绝该磁力链接 (HTTP {}): {snippet}",
                        add_status.as_u16()
                    ));
                }
            }
        } else {
            let snippet: String = add_text.trim().chars().take(160).collect();
            return Err(format!(
                "rqbit 返回异常状态 (HTTP {}): {snippet}",
                add_status.as_u16()
            ));
        };

        // Poll GET /torrents/{torrent_id} up to 6 × 350ms (2.1s) until files metadata resolves.
        if files.is_empty() {
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_millis(350)).await;
                if let Ok(r) = self
                    .http
                    .get(format!("{base}/torrents/{torrent_id}"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    if let Ok(v) = r.json::<Value>().await {
                        let arr = v
                            .get("files")
                            .and_then(|x| x.as_array())
                            .or_else(|| v.pointer("/details/files").and_then(|x| x.as_array()));
                        if let Some(found) = arr {
                            if !found.is_empty() {
                                files = found.clone();
                                break;
                            }
                        }
                    }
                }
            }
        }

        if files.is_empty() {
            let _ = self
                .http
                .post(format!("{base}/torrents/{torrent_id}/delete"))
                .timeout(Duration::from_secs(3))
                .send()
                .await;
            return Err(
                "该磁力做种节点不足或元数据超时，建议切换其他磁力或网盘线路".to_string(),
            );
        }

        // Pick the exact requested episode inside season packs (falling back to largest playable file).
        let mut video_entries: Vec<(String, Value)> = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let size = f.get("length").and_then(|v| v.as_u64()).unwrap_or(0);
            let item = json!({
                "idx": i,
                "file_name": name,
                "size": size,
            });
            if is_playable_video_item(&item) || name.to_ascii_lowercase().ends_with(".avi") {
                video_entries.push((i.to_string(), item));
            }
        }
        let (file_idx, file_name, file_size) = if let Some(pre) = preselected_only_files.clone() {
            pre
        } else if let Some((_, picked)) = pick_best_video_for_episode(&video_entries, episode) {
            (
                picked.get("idx").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                picked
                    .get("file_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("video")
                    .to_string(),
                picked.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
            )
        } else {
            files
                .iter()
                .enumerate()
                .max_by_key(|(_, f)| f.get("length").and_then(|v| v.as_u64()).unwrap_or(0))
                .map(|(i, f)| {
                    (
                        i,
                        f.get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("video")
                            .to_string(),
                        f.get("length").and_then(|v| v.as_u64()).unwrap_or(0),
                    )
                })
                .ok_or_else(|| "磁力种子中未包含可播放文件".to_string())?
        };

        // Dead-swarm fast-fail readiness gate (max 7s, 450ms cadence):
        // IMPORTANT: During `state == "initializing"`, rqbit reports disk hash-check bytes in `progress_bytes`
        // with `live: null`! Only evaluate real download readiness once `state == "live"` (or `live` is present)!
        let gate_start = Instant::now();
        let max_gate = Duration::from_millis(7000);
        let mut live_peers: u64 = 0;
        let mut torrent_state = String::from("initializing");
        let mut ready = false;
        let mut first_poll = true;
        let mut only_files_applied = preselected_only_files.is_some();

        while gate_start.elapsed() < max_gate {
            if !first_poll {
                tokio::time::sleep(Duration::from_millis(450)).await;
            }
            first_poll = false;
            if let Ok(sr) = self
                .http
                .get(format!("{base}/torrents/{torrent_id}/stats/v1"))
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                if let Ok(sv) = sr.json::<Value>().await {
                    if let Some(st) = sv.get("state").and_then(|v| v.as_str()) {
                        torrent_state = st.to_string();
                    }
                    let is_live = torrent_state == "live" && sv.get("live").is_some_and(|v| !v.is_null());
                    let finished = sv
                        .get("finished")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        && torrent_state != "initializing";
                    let progress_bytes = if is_live || finished {
                        sv.get("progress_bytes")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    if is_live && !only_files_applied {
                        only_files_applied = true;
                        let _ = self
                            .http
                            .post(format!("{base}/torrents/{torrent_id}/update_only_files"))
                            .timeout(Duration::from_secs(3))
                            .json(&json!({ "only_files": [file_idx] }))
                            .send()
                            .await;
                    }
                    live_peers = sv
                        .pointer("/live/snapshot/peer_stats/live")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let connecting = sv
                        .pointer("/live/snapshot/peer_stats/connecting")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let queued = sv
                        .pointer("/live/snapshot/peer_stats/queued")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let seen = sv
                        .pointer("/live/snapshot/peer_stats/seen")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let speed_mbps = sv
                        .pointer("/live/download_speed/mbps")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);

                    if finished
                        || (is_live
                            && (progress_bytes >= 128 * 1024
                                || (live_peers > 0 && speed_mbps > 0.01)))
                    {
                        ready = true;
                        break;
                    }
                    if is_live
                        && gate_start.elapsed() >= Duration::from_millis(2400)
                        && seen >= 8
                        && live_peers == 0
                        && connecting == 0
                        && queued == 0
                        && progress_bytes == 0
                    {
                        let _ = self
                            .http
                            .post(format!("{base}/torrents/{torrent_id}/delete"))
                            .timeout(Duration::from_secs(3))
                            .send()
                            .await;
                        return Err(format!(
                            "该磁力暂无可用活跃做种节点（已探测 {seen} 个节点均离线），已自动切换极速线路"
                        ));
                    }
                }
            }
        }

        if !ready {
            let _ = self
                .http
                .post(format!("{base}/torrents/{torrent_id}/delete"))
                .timeout(Duration::from_secs(3))
                .send()
                .await;
            return Err(
                "该磁力当前无有效下载速度（做种不足或节点拥堵），已自动切换极速线路".to_string(),
            );
        }

        if let Ok(mut list) = self.active_torrents.write() {
            if !list.iter().any(|(b, id)| b == base && *id == torrent_id) {
                list.push((base.to_string(), torrent_id));
            }
        }

        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, browser_compat) =
            analyze_media_compat(&file_name);
        let needs_remux = !browser_compat;
        let needs_native_audio = !browser_compat && is_ddp_or_mkv;

        let stream_url = format!("{base}/torrents/{torrent_id}/stream/{file_idx}");
        Ok(json!({
            "ok": true,
            "torrent_id": torrent_id,
            "file_idx": file_idx,
            "file_name": file_name,
            "file_size": file_size,
            "is_mkv": is_mkv,
            "is_dolby_vision": is_dolby_vision,
            "browser_compat": browser_compat,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "live_peers": live_peers,
            "torrent_state": torrent_state,
            "stream_url": stream_url,
            "raw_download_url": stream_url,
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

        let is_unexpected_sequel = |query: &str, title: &str| -> bool {
            let ql = query.to_ascii_lowercase();
            let tl = title.to_ascii_lowercase();
            let q_has_seq = ["第二季", "第三季", "第四季", "第2季", "第3季", "第2期", "第3期", "season 2", "season 3", "2nd season", "part 2", "特别版", "剧场版"]
                .iter()
                .any(|k| ql.contains(k));
            if q_has_seq {
                return false;
            }
            ["第二季", "第三季", "第四季", "第2季", "第3季", "第2期", "第3期", "season 2", "season 3", "2nd season", "特别版"]
                .iter()
                .any(|k| tl.contains(k))
        };
        let cinemeta_title_relevant = |query: &str, candidate: &str| -> bool {
            let norm = |s: &str| -> Vec<String> {
                s.to_ascii_lowercase()
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|w| w.len() >= 2 && !matches!(*w, "the" | "and" | "of" | "to" | "in" | "on" | "at" | "for" | "no" | "wa" | "ga"))
                    .map(ToString::to_string)
                    .collect()
            };
            let q_has_cjk = query.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            if q_has_cjk {
                return true;
            }
            let qw = norm(query);
            let cw = norm(candidate);
            if qw.is_empty() || cw.is_empty() {
                return false;
            }
            let matched: Vec<&String> = qw.iter().filter(|w| cw.contains(*w)).collect();
            let ratio = matched.len() as f32 / qw.len() as f32;
            if ratio >= 0.75 {
                return true;
            }
            // Allow Japanese romaji -> English localized titles when sharing a distinctive proper noun (e.g. "Sousou no Frieren" -> "Frieren: Beyond Journey's End")
            matched.iter().any(|w| {
                w.len() >= 7
                    && !matches!(
                        w.as_str(),
                        "family" | "holiday" | "wedding" | "birthday" | "summer" | "winter" | "morning" | "evening" | "special" | "episode" | "project" | "company" | "journey" | "stories" | "history" | "picture" | "footage" | "private" | "capture" | "america" | "english" | "chinese"
                    )
            })
        };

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
            let items = arr.as_array()?;
            let first = items
                .iter()
                .find(|it| {
                    let t = it.get("title").and_then(|v| v.as_str()).unwrap_or("");
                    !t.is_empty() && !is_unexpected_sequel(&clean, t)
                })
                .or_else(|| items.first())?
                .clone();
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
            let url = format!("https://api.bgm.tv/search/subject/{enc}?responseGroup=small&max_results=5");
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
            // Strictly accept video subjects only (type 2 = anime, type 6 = live-action); never books/music/games!
            let video_items: Vec<&Value> = list
                .iter()
                .filter(|it| matches!(it.get("type").and_then(|x| x.as_u64()), Some(2 | 6)))
                .collect();
            let picked = video_items
                .iter()
                .copied()
                .find(|it| {
                    let cn = it.get("name_cn").and_then(|x| x.as_str()).unwrap_or("");
                    let orig = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    !is_unexpected_sequel(&clean, cn) && !is_unexpected_sequel(&clean, orig)
                })
                .or_else(|| video_items.first().copied())?;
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
                let Some(first) = v.get("metas").and_then(|m| m.as_array()).and_then(|a| {
                    a.iter().take(3).find(|m| {
                        let name = m.get("name").and_then(|x| x.as_str()).unwrap_or("");
                        cinemeta_title_relevant(&clean, name)
                    })
                }) else {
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
            tokio::time::timeout(Duration::from_millis(2600), self.scrape_title_metadata(&q_clean))
                .await
                .ok()
                .flatten()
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
                let meta = tokio::time::timeout(
                    Duration::from_millis(2600),
                    self.scrape_title_metadata(&t),
                )
                .await
                .ok()
                .flatten();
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
                    let url_empty = obj
                        .get("url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if url_empty {
                        if let Some(mag) = obj
                            .get("magnet")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            obj.insert(
                                "url".to_string(),
                                json!(format!("biro-hub://magnet?magnet={}", urlencoding_simple(mag))),
                            );
                        }
                    }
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
        let cfg = self.snapshot();
        let pansou_configured = !cfg.pansou.api_url.trim().is_empty();
        let pansou_enabled = cfg.pansou.enabled;
        let bound_drives_count = cfg
            .pansou
            .drives
            .iter()
            .filter(|d| d.enabled && (!d.credential.trim().is_empty() || d.provider == "openlist"))
            .count();
        let has_bound_drives = bound_drives_count > 0;
        let kw = query.trim();
        if kw.is_empty() {
            return json!({
                "pansou_hits": [],
                "emby_items": [],
                "magnet_hits": [],
                "channels_active": [],
                "pansou_status": if pansou_enabled && pansou_configured { "empty" } else { "disabled" },
                "pansou_error": Value::Null,
                "pansou_configured": pansou_configured,
                "pansou_enabled": pansou_enabled,
                "bound_drives_count": bound_drives_count,
            });
        }
        let mut active_channels: Vec<&'static str> = Vec::new();
        let has_emby = cfg.emby_servers.iter().any(|s| s.enabled && !s.base_url.trim().is_empty());
        let has_pansou = pansou_enabled && pansou_configured;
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
                tokio::time::timeout(Duration::from_millis(3500), self.search_emby_streams(kw))
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        let pansou_fut = async {
            if !has_pansou {
                let err = if has_bound_drives && !pansou_configured {
                    Some("已绑定网盘，但尚未配置 PanSou 盘搜服务地址".to_string())
                } else if has_bound_drives && !pansou_enabled {
                    Some("已绑定网盘，但 PanSou 盘搜开关未开启".to_string())
                } else {
                    None
                };
                return (Vec::new(), "disabled", err);
            }
            match tokio::time::timeout(Duration::from_millis(8500), self.search_pansou(kw)).await {
                Ok(Ok(hits)) => {
                    let status = if hits.is_empty() { "empty" } else { "ok" };
                    (hits, status, None)
                }
                Ok(Err(e)) => (Vec::new(), "error", Some(e)),
                Err(_) => (
                    Vec::new(),
                    "timeout",
                    Some("PanSou 盘搜响应超时（>8.5s）".to_string()),
                ),
            }
        };
        let stremio_fut = async {
            if has_stremio {
                tokio::time::timeout(Duration::from_millis(4200), async {
                    let (m_id, s_id) = tokio::join!(
                        self.resolve_imdb_id_for_title(kw, "movie"),
                        self.resolve_imdb_id_for_title(kw, "series"),
                    );
                    if let Some(imdb) = s_id {
                        self.query_stremio_streams("series", &format!("{imdb}:1:1")).await
                    } else if let Some(imdb) = m_id {
                        self.query_stremio_streams("movie", &imdb).await
                    } else {
                        Vec::new()
                    }
                })
                .await
                .unwrap_or_default()
            } else {
                Vec::new()
            }
        };

        let (emby_items, (pansou_hits, pansou_status, pansou_error), stremio_items) =
            tokio::join!(emby_fut, pansou_fut, stremio_fut);
        json!({
            "pansou_hits": pansou_hits.into_iter().take(12).collect::<Vec<_>>(),
            "emby_items": emby_items.into_iter().take(8).collect::<Vec<_>>(),
            "magnet_hits": stremio_items.into_iter().take(8).collect::<Vec<_>>(),
            "channels_active": active_channels,
            "pansou_status": pansou_status,
            "pansou_error": pansou_error,
            "pansou_configured": pansou_configured,
            "pansou_enabled": pansou_enabled,
            "bound_drives_count": bound_drives_count,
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
        let (cfg,generation)=self.snapshot_with_generation();
        let has_emby = cfg.emby_servers.iter().any(|s| s.enabled && !s.base_url.trim().is_empty());
        let has_stremio = cfg.stremio_magnet.addons.iter().any(|a| a.enabled);
        let has_pansou = cfg.pansou.enabled && !cfg.pansou.api_url.trim().is_empty();
        if !has_emby && !has_stremio && !has_pansou {
            return (Vec::new(), Vec::new(), Vec::new());
        }

        let cache_key=format!("{}|{}|{}|{}|{}",generation,kind,imdb_id.unwrap_or(""),cfg.priority_policy,title.trim().to_ascii_lowercase());
        if let Ok(cache) = self.detail_premium_cache.read() {
            if let Some((ts, playable, pansou_top, magnets_top)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(300) {
                    return (playable.clone(), pansou_top.clone(), magnets_top.clone());
                }
            }
        }

        let emby_fut = async {
            if !has_emby {
                return Vec::new();
            }
            tokio::time::timeout(Duration::from_millis(1600), self.search_emby_streams(title))
                .await
                .unwrap_or_default()
        };
        let stremio_fut = async {
            if !has_stremio {
                return Vec::new();
            }
            tokio::time::timeout(Duration::from_millis(1800), async {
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
            })
            .await
            .unwrap_or_default()
        };
        let pansou_in_cooldown = self
            .pansou_cooldown_until
            .read()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|until| Instant::now() < until);
        let pansou_fut = async {
            if !has_pansou || pansou_in_cooldown {
                return Vec::new();
            }
            match tokio::time::timeout(Duration::from_millis(2200), self.search_pansou(title)).await {
                Ok(Ok(hits)) => {
                    self.pansou_consecutive_fails
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                    if let Ok(mut cd) = self.pansou_cooldown_until.write() {
                        *cd = None;
                    }
                    hits
                }
                _ => {
                    let fails = self
                        .pansou_consecutive_fails
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                        + 1;
                    if fails >= 2 {
                        if let Ok(mut cd) = self.pansou_cooldown_until.write() {
                            *cd = Some(Instant::now() + Duration::from_secs(120));
                        }
                    }
                    Vec::new()
                }
            }
        };

        let (emby_items, stremio_items, pansou_hits) = tokio::join!(emby_fut, stremio_fut, pansou_fut);
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return (Vec::new(),Vec::new(),Vec::new());}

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
                    id: format!("hub:{}:{}:{}", source_kind,it.provider.as_deref().unwrap_or("unknown"),idx),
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

        // Only inject `biro-hub://magnet` entries into the player line dropdown when rqbit is actually
        // enabled AND reachable/available (prevents unplayable magnet lines from failing on click!).
        // Still return `magnets_top` in `magnet_hits` for the detail-page drawer.
        let magnets_top: Vec<PremiumStreamItem> = magnets.into_iter().take(8).collect();
        let rqbit_base = cfg.stremio_magnet.rqbit_url.trim().trim_end_matches('/');
        let rqbit_ready_for_player = cfg.stremio_magnet.rqbit_enabled
            && (!rqbit_base.is_empty()
                && (!(rqbit_base.contains("127.0.0.1") || rqbit_base.contains("localhost"))
                    || has_local_rqbit_binary()
                    || self
                        .http
                        .get(format!("{rqbit_base}/torrents"))
                        .timeout(Duration::from_millis(450))
                        .send()
                        .await
                        .map(|r| r.status().is_success())
                        .unwrap_or(false)));
        if rqbit_ready_for_player {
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
        }

        let Ok(_current_config)=self.config.read()else{return (Vec::new(),Vec::new(),Vec::new());};
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return (Vec::new(),Vec::new(),Vec::new());}
        if let Ok(mut cache) = self.detail_premium_cache.write() {
            if cache.len() > 160 {
                cache.clear();
            }
            cache.insert(
                cache_key,
                (Instant::now(), playable.clone(), pansou_top.clone(), magnets_top.clone()),
            );
        }

        (playable, pansou_top, magnets_top)
    }
}

fn parse_stremio_seeders(label: &str) -> Option<u32> {
    // Torrentio / MediaFusion / Comet embed seeder count as `👤 142` or `👤0`
    let idx = label.find('👤')?;
    let rest = &label[idx + '👤'.len_utf8()..];
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn has_local_rqbit_binary() -> bool {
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
    candidates.into_iter().any(|p| p.is_file())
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

fn is_dolby_vision_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    if low.contains("dovi")
        || low.contains("dolby.vision")
        || low.contains("dolby vision")
        || low.contains("dolbyvision")
        || low.contains("杜比视界")
    {
        return true;
    }
    low.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == "dv")
}

fn is_hevc_or_10bit_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("hevc")
        || low.contains("h265")
        || low.contains("h.265")
        || low.contains("x265")
        || low.contains("10bit")
        || low.contains("10-bit")
        || low.contains("10 bit")
        || low.contains("main10")
        || low.contains("hi10p")
}

fn analyze_media_compat(file_name: &str) -> (bool, bool, bool, bool, bool) {
    let lower_name = file_name.to_ascii_lowercase();
    let is_mkv = lower_name.ends_with(".mkv");
    let is_browser_native_mp4 =
        lower_name.ends_with(".mp4") || lower_name.ends_with(".m4v") || lower_name.ends_with(".webm");
    let is_dolby_vision = is_dolby_vision_filename(file_name);
    let is_hevc_10bit = is_hevc_or_10bit_filename(file_name);
    let is_ddp_or_mkv = is_audio_risk_filename(file_name);
    let direct_browser_compat =
        is_browser_native_mp4 && !is_dolby_vision && !is_hevc_10bit && !is_ddp_or_mkv;
    (
        is_mkv,
        is_dolby_vision,
        is_hevc_10bit,
        is_ddp_or_mkv,
        direct_browser_compat,
    )
}

fn pan123_business_error(code: i64, msg: &str) -> String {
    match code {
        5112 => "123 云盘该分享方免登录流量已耗尽，请切换夸克/其他线路或配置 123 云盘 Token".to_string(),
        5103 => format!("123 云盘分享已失效或不存在 (code=5103): {msg}"),
        5104 => format!("123 云盘提取码错误 (code=5104): {msg}"),
        _ => format!("123 云盘返回错误 (code={code}): {msg}"),
    }
}

fn is_quark_v2_item_hevc(item: &Value) -> bool {
    for ptr in [
        "/video_info/video_codec",
        "/video_info/codec",
        "/video_info/vcodec",
    ] {
        if let Some(s) = item.pointer(ptr).and_then(|v| v.as_str()) {
            let low = s.to_ascii_lowercase();
            if low.contains("h265")
                || low.contains("hevc")
                || low.contains("hvc1")
                || low.contains("hev1")
                || low.contains("265")
            {
                return true;
            }
        }
    }
    false
}

fn select_best_quark_v2_play_stream(
    list: &[Value],
    prefer_m3u8: bool,
) -> Option<(String, String, bool)> {
    select_best_quark_v2_play_stream_detailed(list, prefer_m3u8)
        .map(|(rlbl, u, is_m3u8, _)| (rlbl, u, is_m3u8))
}

fn select_best_quark_v2_play_stream_detailed(
    list: &[Value],
    prefer_m3u8: bool,
) -> Option<(String, String, bool, bool)> {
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
    let mut best: Option<(i32, String, String, bool, bool)> = None;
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
        let fmt = item
            .pointer("/video_info/format")
            .and_then(|s| s.as_str())
            .unwrap_or("");
        let is_m3u8 = url.to_ascii_lowercase().contains(".m3u8")
            || fmt.eq_ignore_ascii_case("hls")
            || fmt.eq_ignore_ascii_case("m3u8");
        let is_hevc = is_quark_v2_item_hevc(item);
        let is_browser_compat = is_m3u8 || !is_hevc;
        let sc = rank(rname)
            + if prefer_m3u8 && is_m3u8 { 1000 } else { 0 }
            + if prefer_m3u8 && !is_hevc { 200 } else { 0 };
        if best.as_ref().map(|(b, _, _, _, _)| sc > *b).unwrap_or(true) {
            best = Some((sc, rname.to_string(), url.to_string(), is_m3u8, is_browser_compat));
        }
    }
    best.map(|(_, rlbl, u, is_m3u8, is_compat)| (rlbl, u, is_m3u8, is_compat))
}

fn extract_share_passcode_from_url(share_url: &str) -> Option<String> {
    let parsed = url::Url::parse(share_url.trim()).ok()?;
    for (k, v) in parsed.query_pairs() {
        let kl = k.to_ascii_lowercase();
        if matches!(kl.as_str(), "pwd" | "passcode" | "sharepwd" | "code") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(frag) = parsed.fragment() {
        let f = frag.trim();
        for part in f.split('&') {
            if let Some((k, v)) = part.split_once('=') {
                let kl = k.trim().to_ascii_lowercase();
                if matches!(kl.as_str(), "pwd" | "passcode" | "sharepwd" | "code") {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
        if (4..=8).contains(&f.len()) && f.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Some(f.to_string());
        }
    }
    None
}

fn extract_123pan_candidate_origins(share_url: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(parsed) = url::Url::parse(share_url.trim()) {
        if matches!(parsed.scheme(), "http" | "https") {
            if let Some(host) = parsed.host_str() {
                let host_low = host.to_ascii_lowercase();
                // Bare 123pan domains fail TLS certificate validation (RemoteCertificateNameMismatch).
                let (scheme, normalized_host) = match host_low.as_str() {
                    "123684.com" | "123865.com" | "123912.com" | "123pan.cn" | "123pan.com" => {
                        ("https", format!("www.{host_low}"))
                    }
                    _ => (parsed.scheme(), host_low),
                };
                let origin = match parsed.port() {
                    Some(p) => format!("{scheme}://{normalized_host}:{p}"),
                    None => format!("{scheme}://{normalized_host}"),
                };
                out.push(origin);
            }
        }
    }
    for fallback in [
        "https://www.123684.com",
        "https://www.123865.com",
        "https://www.123912.com",
        "https://www.123pan.cn",
        "https://www.123pan.com",
    ] {
        if !out.iter().any(|existing| existing.eq_ignore_ascii_case(fallback)) {
            out.push(fallback.to_string());
        }
    }
    out
}

fn decode_123pan_download_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        for (k, v) in parsed.query_pairs() {
            if k.eq_ignore_ascii_case("params") {
                let candidate = v.trim();
                for engine_res in [
                    base64::engine::general_purpose::STANDARD.decode(candidate),
                    base64::engine::general_purpose::STANDARD_NO_PAD.decode(candidate),
                    base64::engine::general_purpose::URL_SAFE.decode(candidate),
                    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(candidate),
                ] {
                    if let Ok(bytes) = engine_res {
                        if let Ok(decoded) = String::from_utf8(bytes) {
                            let d = decoded.trim();
                            if d.starts_with("http://") || d.starts_with("https://") {
                                return d.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    trimmed.to_string()
}

fn extract_cookie_value(set_cookie: &str, name: &str) -> Option<String> {
    let first_pair = set_cookie.split(';').next()?.trim();
    let (k, v) = first_pair.split_once('=')?;
    if k.trim().eq_ignore_ascii_case(name) {
        let val = v.trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    None
}

fn normalize_baidu_bdclnd(randsk: &str) -> String {
    let s = randsk.trim();
    if s.contains('%') {
        s.to_string()
    } else if s.contains('+') || s.contains('/') || s.contains('=') {
        urlencoding_simple(s)
    } else {
        s.to_string()
    }
}

fn upsert_cookie_pair(cookie: &str, name: &str, value: &str) -> String {
    let mut parts: Vec<String> = cookie
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .filter(|p| {
            p.split_once('=')
                .map(|(k, _)| !k.trim().eq_ignore_ascii_case(name))
                .unwrap_or(true)
        })
        .map(ToString::to_string)
        .collect();
    parts.push(format!("{name}={value}"));
    parts.join("; ")
}

fn baidu_errno_message(errno: i64, ctx: &str) -> String {
    match errno {
        -21 | -9 | -7 | 105 | 140 => "百度网盘分享已失效或已被取消".to_string(),
        -6 => "百度网盘 Cookie 未登录或已过期，请重新获取完整 Cookie（含 BDUSS 与 STOKEN）".to_string(),
        -12 => "百度网盘分享提取码错误或缺少提取码".to_string(),
        12 | -30 | -32 => "百度网盘目标目录已存在同名文件或网盘空间不足".to_string(),
        2 | 111 => "百度网盘参数或安全令牌校验失败，请重试".to_string(),
        _ => format!("百度网盘{ctx}失败（errno={errno}）"),
    }
}

fn extract_magnet_btih(magnet_url: &str) -> Option<String> {
    let trimmed = magnet_url.trim();
    let low = trimmed.to_ascii_lowercase();
    let prefix = "magnet:?xt=urn:btih:";
    if !low.starts_with(prefix) {
        return None;
    }
    let rest = &trimmed[prefix.len()..];
    let hash: String = rest
        .chars()
        .take_while(|c| *c != '&' && !c.is_whitespace())
        .collect();
    if hash.len() >= 16 && hash.chars().all(|c| c.is_ascii_alphanumeric()) {
        Some(hash.to_ascii_lowercase())
    } else {
        None
    }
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
    } else if p == "uc" || idl.contains("pansou:uc") || idl.contains("drive.uc.cn") || ul.contains("drive.uc.cn") {
        "UC".into()
    } else if p == "115" || idl.contains("115.com") || idl.contains("115cdn") || ul.contains("115.com") || ul.contains("115cdn") {
        "115".into()
    } else if p == "aliyun" || p == "alipan" || idl.contains("alipan") || idl.contains("aliyundrive") || ul.contains("alipan") || ul.contains("aliyundrive") {
        "阿里云盘".into()
    } else if p == "baidu" || idl.contains("pan.baidu.com") || ul.contains("pan.baidu.com") {
        "百度".into()
    } else if p == "123" || idl.contains("123pan") || idl.contains("123684") || ul.contains("123pan") || ul.contains("123684") {
        "123云盘".into()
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

/// Curated one-click GitHub open-source 4K Stremio addon presets.
pub fn curated_stremio_presets() -> Vec<Value> {
    vec![
        json!({
            "id": "preset.torrentio.4k",
            "name": "Torrentio 4K",
            "manifest_url": "https://torrentio.strem.fun/manifest.json",
            "tag": "推荐 · 本地 rqbit 免配置",
            "description": "经典高码率 4K Remux / 杜比视界资源聚合（配合本地 rqbit 或 Debrid 即可直接边下边播）",
        }),
        json!({
            "id": "preset.mediafusion.4k",
            "name": "MediaFusion 4K",
            "manifest_url": "https://mediafusion.elfhosted.com/manifest.json",
            "tag": "4K HDR · 需自配 Debrid",
            "description": "开源 Stremio 4K 聚合插件（ElfHosted 公网需粘贴个人 Debrid 配置后的 manifest 链接）",
        }),
        json!({
            "id": "preset.comet.4k",
            "name": "Comet 4K",
            "manifest_url": "https://comet.elfhosted.com/manifest.json",
            "tag": "4K 索引 · 需自配 Debrid",
            "description": "高速 Stremio 4K 资源索引器（ElfHosted 公网需粘贴个人 Debrid 配置后的 manifest 链接）",
        }),
    ]
}

/// Wraps an external HTTP/HTTPS Stremio stream URL via a configured MediaFlow Proxy instance.
pub fn wrap_mediaflow_stream_url(raw_url: &str, proxy_base: &str, api_password: &str) -> String {
    let base = proxy_base.trim().trim_end_matches('/');
    if base.is_empty()
        || (!base.starts_with("http://") && !base.starts_with("https://"))
        || (!raw_url.starts_with("http://") && !raw_url.starts_with("https://"))
    {
        return raw_url.to_string();
    }
    if raw_url.starts_with(base) && raw_url.contains("/proxy/stream") {
        return raw_url.to_string();
    }
    let mut out = format!("{base}/proxy/stream?d={}", urlencoding_simple(raw_url));
    let pw = api_password.trim();
    if !pw.is_empty() {
        out.push_str("&api_password=");
        out.push_str(&urlencoding_simple(pw));
    }
    out
}

fn is_quark_uc_dead_code(code: i64) -> bool {
    matches!(code, 41004 | 41006 | 41008 | 41010 | 41011)
}

fn is_quark_uc_transient_or_auth(code: i64, msg: &str) -> bool {
    let msg_lower = msg.to_ascii_lowercase();
    matches!(code, 401 | 403 | 429 | 31001)
        || msg.contains("登录")
        || msg.contains("频繁")
        || msg.contains("限流")
        || msg.contains("验证")
        || msg.contains("繁忙")
        || msg.contains("超时")
        || msg_lower.contains("login")
        || msg_lower.contains("rate")
        || msg_lower.contains("busy")
}

fn classify_quark_uc_token_response(http_status: u16, body: &Value) -> Result<String, ShareProbeStatus> {
    if http_status == 429 || http_status >= 500 {
        return Err(ShareProbeStatus::Unknown);
    }
    let code = body.get("code").and_then(|c| c.as_i64());
    let msg = body
        .get("message")
        .or_else(|| body.get("msg"))
        .and_then(|s| s.as_str())
        .unwrap_or("");
    let stoken = body
        .pointer("/data/stoken")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty());

    match code {
        Some(0) => match stoken {
            Some(tok) => Ok(tok.to_string()),
            None if http_status == 200 => Err(ShareProbeStatus::ConfirmedDead),
            None => Err(ShareProbeStatus::Unknown),
        },
        Some(c) => {
            if is_quark_uc_transient_or_auth(c, msg) {
                return Err(ShareProbeStatus::Unknown);
            }
            if is_quark_uc_dead_code(c)
                || msg.contains("失效")
                || msg.contains("不存在")
                || msg.contains("已删除")
                || msg.contains("已取消")
                || msg.contains("违规")
            {
                return Err(ShareProbeStatus::ConfirmedDead);
            }
            if http_status == 200 && stoken.is_none() {
                Err(ShareProbeStatus::ConfirmedDead)
            } else {
                Err(ShareProbeStatus::Unknown)
            }
        }
        None => Err(ShareProbeStatus::Unknown),
    }
}

fn apply_probe_outcomes(
    probed: Vec<(PanSouHit, ShareProbeStatus)>,
    others: Vec<PanSouHit>,
) -> (Vec<PanSouHit>, usize) {
    let mut kept = Vec::new();
    let mut filtered_dead_count = 0usize;
    for (mut hit, status) in probed {
        match status {
            ShareProbeStatus::Alive => {
                hit.verified_alive = true;
                kept.push(hit);
            }
            ShareProbeStatus::Unknown => {
                hit.verified_alive = false;
                kept.push(hit);
            }
            ShareProbeStatus::ConfirmedDead => {
                filtered_dead_count += 1;
            }
        }
    }
    kept.extend(others.into_iter().take(12));
    kept.sort_by(|a, b| {
        b.verified_alive
            .cmp(&a.verified_alive)
            .then_with(|| b.can_direct_play.cmp(&a.can_direct_play))
            .then_with(|| b.quality_score.cmp(&a.quality_score))
    });
    (kept, filtered_dead_count)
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

    #[test]
    fn stremio_presets_and_mediaflow_proxy_wrapping_work() {
        let presets = curated_stremio_presets();
        assert_eq!(presets.len(), 3);
        assert_eq!(presets[0]["name"], "Torrentio 4K");
        assert_eq!(
            presets[0]["manifest_url"],
            "https://torrentio.strem.fun/manifest.json"
        );
        assert_eq!(presets[1]["name"], "MediaFusion 4K");
        assert_eq!(
            presets[1]["manifest_url"],
            "https://mediafusion.elfhosted.com/manifest.json"
        );
        assert_eq!(presets[2]["name"], "Comet 4K");
        assert_eq!(
            presets[2]["manifest_url"],
            "https://comet.elfhosted.com/manifest.json"
        );

        let raw = "https://cdn.example.com/4k/movie.mkv?token=a&b=1";
        assert_eq!(wrap_mediaflow_stream_url(raw, "", ""), raw);
        let wrapped = wrap_mediaflow_stream_url(raw, "https://mf.myhost.dev/", "s3cr3t!");
        assert!(wrapped.starts_with("https://mf.myhost.dev/proxy/stream?d=https%3A%2F%2Fcdn.example.com"));
        assert!(wrapped.ends_with("&api_password=s3cr3t%21"));
        // Avoid double-wrapping
        assert_eq!(
            wrap_mediaflow_stream_url(&wrapped, "https://mf.myhost.dev", "s3cr3t!"),
            wrapped
        );
        // Magnet URLs stay untouched
        let mag = "magnet:?xt=urn:btih:0123456789abcdef";
        assert_eq!(wrap_mediaflow_stream_url(mag, "https://mf.myhost.dev", "pw"), mag);

        // Legacy config JSON without mediaflow_* fields deserializes cleanly.
        let legacy: StremioMagnetConfig =
            serde_json::from_str(r#"{"rqbit_enabled":true,"rqbit_url":"http://127.0.0.1:3030"}"#)
                .unwrap();
        assert!(legacy.mediaflow_proxy_url.is_empty());
        assert!(legacy.mediaflow_api_password.is_empty());

        let tmp_dir = std::env::temp_dir().join(format!(
            "biro_mf_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_rqbit_settings(
            false,
            "http://127.0.0.1:3030".into(),
            false,
            true,
            Some("https://mf.myhost.dev/".into()),
            Some("my_secret_pw_999".into()),
        )
        .unwrap();
        let summary = mgr.ui_summary_json();
        assert_eq!(
            summary["stremio_magnet"]["mediaflow_proxy_url"],
            "https://mf.myhost.dev"
        );
        assert_eq!(summary["stremio_magnet"]["has_mediaflow_password"], true);
        assert!(!summary["stremio_magnet"]["mediaflow_api_password_masked"]
            .as_str()
            .unwrap()
            .contains("secret_pw"));
        assert_eq!(summary["stremio_magnet"]["presets"].as_array().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn torrent_cache_dir_is_configurable_and_defaults_to_data_torrents() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "biro_tcache_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        assert_eq!(mgr.torrent_cache_dir(), tmp_dir.join("torrents"));

        let custom = tmp_dir.join("custom_p2p");
        mgr.set_torrent_cache_dir(custom.clone());
        assert_eq!(mgr.torrent_cache_dir(), custom);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn pan123_baidu_quark_and_magnet_helpers_handle_edge_cases() {
        // 123pan bare-domain TLS normalization, business error mapping, pwd extraction, and base64 params decoding
        let bare_origins = extract_123pan_candidate_origins("https://123684.com/s/abcd-1234");
        assert_eq!(bare_origins[0], "https://www.123684.com");
        assert_eq!(
            bare_origins.iter().filter(|o| o.as_str() == "https://www.123684.com").count(),
            1
        );
        assert_eq!(
            extract_123pan_candidate_origins("http://123pan.cn/s/xyz")[0],
            "https://www.123pan.cn"
        );
        assert!(pan123_business_error(5112, "分享方提取流量包不足").contains("免登录流量已耗尽"));
        assert!(pan123_business_error(5103, "not found").contains("分享已失效"));
        assert!(pan123_business_error(5104, "bad pwd").contains("提取码错误"));

        let origins = extract_123pan_candidate_origins("https://www.123865.com/s/abcd-1234?pwd=Xy99");
        assert_eq!(origins[0], "https://www.123865.com");
        assert!(origins.iter().any(|o| o == "https://www.123684.com"));
        assert!(origins.iter().any(|o| o == "https://www.123pan.cn"));
        assert_eq!(
            extract_share_passcode_from_url("https://www.123865.com/s/abcd-1234?pwd=Xy99").as_deref(),
            Some("Xy99")
        );
        assert_eq!(
            extract_share_passcode_from_url("https://www.123pan.com/s/abcd-1234#aB12").as_deref(),
            Some("aB12")
        );
        let target_dl = "https://download-cdn.123pan.cn/file/movie.mp4?auth=ok";
        let encoded_params = base64::engine::general_purpose::STANDARD.encode(target_dl);
        let redirect_url = format!(
            "https://www.123684.com/redirect?params={}",
            urlencoding_simple(&encoded_params)
        );
        assert_eq!(decode_123pan_download_url(&redirect_url), target_dl);
        assert_eq!(decode_123pan_download_url(target_dl), target_dl);

        // Media compat helper consistency across Quark / 123Pan / Baidu
        let (is_mkv, is_dv, is_hevc10, is_ddp, compat) =
            analyze_media_compat("Ne.Zha.2.2025.60FPS.2160p.WEB-DL.H265.10bit.DV.DDP5.1.Atmos.mp4");
        assert!(!is_mkv);
        assert!(is_dv);
        assert!(is_hevc10);
        assert!(is_ddp);
        assert!(!compat);
        let (mkv_flag, _, _, _, mkv_compat) = analyze_media_compat("Movie.1080p.mkv");
        assert!(mkv_flag);
        assert!(!mkv_compat);
        let (_, _, _, _, safe_compat) = analyze_media_compat("Movie.1080p.H264.AAC.mp4");
        assert!(safe_compat);

        // Quark v2/play H.264 fmp4 vs HEVC fmp4 preference when m3u8 absent
        let fmp4_list = vec![
            json!({"resolution": "4k", "video_info": {"url": "https://cdn/4k.fmp4", "format": "fmp4", "video_codec": "hevc"}}),
            json!({"resolution": "2k", "video_info": {"url": "https://cdn/2k.fmp4", "format": "fmp4", "video_codec": "h264"}}),
        ];
        let (_, chosen_fmp4, fmp4_is_m3u8, fmp4_compat) =
            select_best_quark_v2_play_stream_detailed(&fmp4_list, true).unwrap();
        assert_eq!(chosen_fmp4, "https://cdn/2k.fmp4");
        assert!(!fmp4_is_m3u8);
        assert!(fmp4_compat);

        // Baidu BDCLND cookie extraction & errno messages
        assert_eq!(
            extract_cookie_value("BDCLND=abc%2B123; path=/; domain=.baidu.com", "BDCLND").as_deref(),
            Some("abc%2B123")
        );
        assert_eq!(normalize_baidu_bdclnd("abc+123/=="), "abc%2B123%2F%3D%3D");
        assert_eq!(
            upsert_cookie_pair("BDUSS=111; BDCLND=old; STOKEN=222", "BDCLND", "newval"),
            "BDUSS=111; STOKEN=222; BDCLND=newval"
        );
        assert!(baidu_errno_message(-21, "读取").contains("失效"));
        assert!(baidu_errno_message(-9, "读取").contains("失效"));
        assert!(baidu_errno_message(-6, "读取").contains("Cookie"));
        assert!(baidu_errno_message(12, "转存").contains("空间不足"));

        // Quark DV/HEVC-10bit detection & m3u8 preference for web/mobile
        assert!(is_dolby_vision_filename("Dune.Part.Two.2160p.DV.HDR.MP4"));
        assert!(is_dolby_vision_filename("Movie.DoVi.2160p.mkv"));
        assert!(!is_dolby_vision_filename("Adventure.Time.1080p.mp4"));
        assert!(is_hevc_or_10bit_filename("Movie.2160p.HEVC.10bit.mp4"));
        let v2_list = vec![
            json!({"resolution": "4k", "video_info": {"url": "https://cdn/raw.fmp4", "format": "fmp4"}}),
            json!({"resolution": "2k", "video_info": {"url": "https://cdn/safe.m3u8", "format": "m3u8"}}),
        ];
        let (_, chosen_web, web_is_m3u8) = select_best_quark_v2_play_stream(&v2_list, true).unwrap();
        assert_eq!(chosen_web, "https://cdn/safe.m3u8");
        assert!(web_is_m3u8);
        let (_, chosen_desk, desk_is_m3u8) = select_best_quark_v2_play_stream(&v2_list, false).unwrap();
        assert_eq!(chosen_desk, "https://cdn/raw.fmp4");
        assert!(!desk_is_m3u8);

        // Magnet validation, btih extraction & season-pack single-episode picking
        assert_eq!(
            extract_magnet_btih("  magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=test  ").as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert!(extract_magnet_btih("http://example.com/a.torrent").is_none());
        assert!(extract_magnet_btih("magnet:?dn=nohash").is_none());
        let pack_entries = vec![
            (
                "0".to_string(),
                json!({"idx": 0, "file_name": "Renegade.Immortal.S01E01.2160p.WEB-DL.HEVC.mkv", "size": 1_200_000_000u64}),
            ),
            (
                "1".to_string(),
                json!({"idx": 1, "file_name": "Renegade.Immortal.S01E99.2160p.WEB-DL.HEVC.mkv", "size": 2_500_000_000u64}),
            ),
        ];
        let (_, ep1) = pick_best_video_for_episode(&pack_entries, Some(1)).unwrap();
        assert_eq!(ep1.get("idx").and_then(|v| v.as_u64()), Some(0));

        // Torrentio / Stremio seeder count parsing (filters out 0-seeder dead magnets)
        assert_eq!(parse_stremio_seeders("Torrentio 4k DV | 👤 142 💾 18.4 GB"), Some(142));
        assert_eq!(parse_stremio_seeders("MediaFusion 👤0 💾 12 GB"), Some(0));
        assert_eq!(parse_stremio_seeders("Direct HTTPS Stream"), None);
    }

    #[test]
    fn share_probe_3state_retains_unknown_and_only_drops_confirmed_dead() {
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 0, "data": {"stoken": "ok_tok"}})),
            Ok("ok_tok".to_string())
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41004, "message": "分享链接已失效"})),
            Err(ShareProbeStatus::ConfirmedDead)
        );
        assert_eq!(
            classify_quark_uc_token_response(429, &json!({"code": 429, "message": "请求过于频繁"})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(503, &json!({"code": 503})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41028, "message": "操作频繁，请稍后重试"})),
            Err(ShareProbeStatus::Unknown)
        );
        // Login-gated (31001 or login/rate/busy message) must classify as Unknown, never ConfirmedDead.
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 31001, "message": "require login"})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41004, "message": "请先登录后查看"})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41008, "message": "rate limit busy"})),
            Err(ShareProbeStatus::Unknown)
        );

        let mk_hit = |id: &str, score: i32| PanSouHit {
            provider: "quark".into(),
            title: format!("Title {id}"),
            share_url: format!("https://pan.quark.cn/s/{id}"),
            passcode: String::new(),
            quality_tag: "4K".into(),
            quality_score: score,
            source_note: "tg".into(),
            can_direct_play: true,
            verified_alive: false,
        };
        let (kept, dead_count) = apply_probe_outcomes(
            vec![
                (mk_hit("unk_high", 100), ShareProbeStatus::Unknown),
                (mk_hit("dead_one", 95), ShareProbeStatus::ConfirmedDead),
                (mk_hit("alive_mid", 80), ShareProbeStatus::Alive),
            ],
            Vec::new(),
        );
        assert_eq!(dead_count, 1);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].share_url, "https://pan.quark.cn/s/alive_mid");
        assert!(kept[0].verified_alive);
        assert_eq!(kept[1].share_url, "https://pan.quark.cn/s/unk_high");
        assert!(!kept[1].verified_alive);
    }

    #[test]
    fn upsert_cloud_drive_auto_enables_pansou_and_atomic_persist_recovers_corrupt() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_atomic_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);

        // Save PanSou with api_url set but enabled = false, then bind a drive -> auto-enables.
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings(false, "https://so.example.test/".into(), true, None)
            .unwrap();
        assert!(!mgr.snapshot().pansou.enabled);
        let updated = mgr
            .upsert_cloud_drive(CloudDriveAccount {
                id: "drive:quark:auto".into(),
                provider: "quark".into(),
                label: "我的夸克".into(),
                enabled: true,
                credential: "cookie_abc_123456".into(),
                endpoint_url: String::new(),
                status: "已授权".into(),
                last_checked_ms: None,
            })
            .unwrap();
        assert!(updated.pansou.enabled);

        // Verify atomic temp file was cleaned up and a fresh manager reloads cleanly.
        let cfg_path = tmp_dir.join("biro_hub_config.json");
        assert!(cfg_path.exists());
        assert!(!cfg_path.with_extension("json.tmp").exists());
        let reloaded = PremiumHubManager::new(&tmp_dir);
        assert!(reloaded.snapshot().pansou.enabled);
        assert_eq!(reloaded.snapshot().pansou.drives.len(), 1);
        assert_eq!(reloaded.snapshot().pansou.drives[0].id, "drive:quark:auto");

        // Corrupt file should be backed up to `.corrupt` rather than silently discarded.
        let valid_json = std::fs::read_to_string(&cfg_path).unwrap();
        std::fs::write(&cfg_path, "{broken json").unwrap();
        let after_corrupt = PremiumHubManager::new(&tmp_dir);
        assert!(after_corrupt.snapshot().pansou.drives.is_empty());
        let corrupt_backup = tmp_dir.join("biro_hub_config.json.corrupt");
        assert!(corrupt_backup.exists());
        assert_eq!(std::fs::read_to_string(&corrupt_backup).unwrap(), "{broken json");

        // Recovery from `.bak` when main config is missing.
        let _ = std::fs::remove_file(&cfg_path);
        let bak_path = cfg_path.with_extension("json.bak");
        std::fs::write(&bak_path, &valid_json).unwrap();
        let recovered_missing = PremiumHubManager::new(&tmp_dir);
        assert!(recovered_missing.snapshot().pansou.enabled);
        assert_eq!(recovered_missing.snapshot().pansou.drives.len(), 1);
        assert!(cfg_path.exists());

        // Recovery from `.bak` when main config is corrupt (still backs up `.corrupt` AND restores).
        std::fs::write(&cfg_path, "{corrupt again").unwrap();
        std::fs::write(&bak_path, &valid_json).unwrap();
        let recovered_corrupt = PremiumHubManager::new(&tmp_dir);
        assert!(recovered_corrupt.snapshot().pansou.enabled);
        assert_eq!(recovered_corrupt.snapshot().pansou.drives[0].id, "drive:quark:auto");
        assert_eq!(std::fs::read_to_string(&corrupt_backup).unwrap(), "{corrupt again");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn search_pansou_with_stats_respects_enabled_false_toggle() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_disabled_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings(false, "https://so.example.test".into(), true, None)
            .unwrap();
        let err = mgr.search_pansou_with_stats("沙丘", true).await.unwrap_err();
        assert!(err.contains("开关未开启"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
