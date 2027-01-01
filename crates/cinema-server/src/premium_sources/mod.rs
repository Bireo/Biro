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
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
/// Quark / UC PC desktop client UA — required by `drive-pc.quark.cn/file/download` to avoid HTTP 400 code=23018 (100MB web size limit)!
const QUARK_PC_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch";


mod cloud_drives;
mod emby;
mod fusion;
mod models;
mod pansou;
mod parsers;
mod stremio_rqbit;
#[cfg(test)]
mod tests;

pub use models::*;
pub use parsers::*;
use models::{mask_secret, now_ms};
use parsers::{
    analyze_media_compat, apply_probe_outcomes, baidu_errno_message,
    classify_quark_uc_token_response, decode_123pan_download_url,
    extract_123pan_candidate_origins, extract_cookie_value, extract_magnet_btih,
    extract_share_passcode_from_url, has_exact_episode_match, has_local_rqbit_binary,
    is_audio_risk_filename, is_dir_item,
    is_playable_video_item, is_quark_uc_dead_code, is_quark_uc_transient_or_auth,
    normalize_baidu_bdclnd, pan123_business_error, parse_tg_channel_html_to_pansou_hits,
    parse_stremio_seeders, pick_best_video_for_episode,
    select_best_quark_v2_play_stream_detailed, upsert_cookie_pair, urlencoding_simple,
};

/// Unified capability metadata for every supported cloud-drive adapter.
#[derive(Debug, Clone, Copy)]
pub struct CloudDriveDriverMeta {
    pub id: &'static str,
    pub display_name: &'static str,
    pub native_direct_supported: bool,
    pub prefers_openlist_bridge: bool,
}

pub const CLOUD_DRIVE_DRIVERS: &[CloudDriveDriverMeta] = &[
    CloudDriveDriverMeta { id: "quark", display_name: "夸克网盘", native_direct_supported: true, prefers_openlist_bridge: false },
    CloudDriveDriverMeta { id: "uc", display_name: "UC 网盘", native_direct_supported: true, prefers_openlist_bridge: false },
    CloudDriveDriverMeta { id: "baidu", display_name: "百度网盘", native_direct_supported: true, prefers_openlist_bridge: false },
    CloudDriveDriverMeta { id: "aliyun", display_name: "阿里云盘", native_direct_supported: true, prefers_openlist_bridge: false },
    CloudDriveDriverMeta { id: "123", display_name: "123 云盘", native_direct_supported: true, prefers_openlist_bridge: false },
    CloudDriveDriverMeta { id: "openlist", display_name: "OpenList / AList", native_direct_supported: true, prefers_openlist_bridge: false },
    CloudDriveDriverMeta { id: "115", display_name: "115 网盘", native_direct_supported: false, prefers_openlist_bridge: true },
    CloudDriveDriverMeta { id: "tianyi", display_name: "天翼云盘", native_direct_supported: false, prefers_openlist_bridge: true },
    CloudDriveDriverMeta { id: "xunlei", display_name: "迅雷云盘", native_direct_supported: false, prefers_openlist_bridge: true },
    CloudDriveDriverMeta { id: "mobile", display_name: "移动云盘", native_direct_supported: false, prefers_openlist_bridge: true },
    CloudDriveDriverMeta { id: "pikpak", display_name: "PikPak", native_direct_supported: false, prefers_openlist_bridge: true },
];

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
    detail_premium_cache: RwLock<HashMap<String, (Instant, bool, Vec<WebPlayableStream>, Vec<PanSouHit>, Vec<PremiumStreamItem>)>>,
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
                ||!cfg.stremio_magnet.addons.iter().any(|a|a.enabled&&a.id==*issuer){continue;}
            let same_configured_origin = cfg
                .stremio_magnet
                .addons
                .iter()
                .any(|a| a.enabled && a.id == *issuer && crate::media_security::same_http_origin(&item.url, &a.manifest_url))
                || (!cfg.stremio_magnet.mediaflow_proxy_url.trim().is_empty()
                    && crate::media_security::same_http_origin(&item.url, &cfg.stremio_magnet.mediaflow_proxy_url));
            if !crate::media_security::safe_http_url(&item.url, same_configured_origin) {
                continue;
            }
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
                "has_api_token": !cfg.pansou.api_token.trim().is_empty(),
                "api_token_masked": mask_secret(&cfg.pansou.api_token),
                "auto_clean_temp": cfg.pansou.auto_clean_temp,
                "temp_folder_name": cfg.pansou.temp_folder_name,
                "drives": drives,
                "pending_temp_count": temp_count,
                "active_temp_count": temp_count,
            },
            "stremio_magnet": {
                "addons": cfg.stremio_magnet.addons,
                "rqbit_enabled": cfg.stremio_magnet.rqbit_enabled,
                "rqbit_url": cfg.stremio_magnet.rqbit_url,
                "rqbit_binary_installed": has_local_rqbit_binary(),
                "allow_mobile_p2p": cfg.stremio_magnet.allow_mobile_p2p,
                "auto_delete_on_stop": cfg.stremio_magnet.auto_delete_on_stop,
                "mediaflow_proxy_url": cfg.stremio_magnet.mediaflow_proxy_url,
                "has_mediaflow_password": !cfg.stremio_magnet.mediaflow_api_password.trim().is_empty(),
                "mediaflow_api_password_masked": mask_secret(&cfg.stremio_magnet.mediaflow_api_password),
                "debrid_provider": cfg.stremio_magnet.debrid_provider,
                "has_debrid_key": !cfg.stremio_magnet.debrid_api_key.trim().is_empty(),
                "debrid_api_key_masked": mask_secret(&cfg.stremio_magnet.debrid_api_key),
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
        self.save_pansou_settings_with_token(enabled, api_url, auto_clean_temp, temp_folder_name, None, false)
    }

    pub fn save_pansou_settings_with_token(
        &self,
        enabled: bool,
        api_url: String,
        auto_clean_temp: bool,
        temp_folder_name: Option<String>,
        api_token: Option<String>,
        clear_api_token: bool,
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
        if clear_api_token {
            guard.pansou.api_token.clear();
        } else if let Some(tok) = api_token {
            let clean_tok = tok.trim();
            if !clean_tok.is_empty() {
                guard.pansou.api_token = clean_tok.to_string();
            }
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

    pub fn save_debrid_settings(
        &self,
        provider: String,
        api_key: Option<String>,
    ) -> Result<Value, String> {
        let norm_prov = provider.trim().to_ascii_lowercase();
        if !norm_prov.is_empty()
            && !matches!(norm_prov.as_str(), "realdebrid" | "alldebrid" | "torbox")
        {
            return Err("不支持的 Debrid 服务商，可选 realdebrid / alldebrid / torbox".into());
        }
        {
            let mut guard = self.config.write().map_err(|_| "config lock poisoned")?;
            guard.stremio_magnet.debrid_provider = norm_prov.clone();
            if let Some(key) = api_key {
                let trimmed = key.trim().to_string();
                if !trimmed.contains("••••") {
                    guard.stremio_magnet.debrid_api_key = trimmed;
                }
            }
            if norm_prov.is_empty() {
                guard.stremio_magnet.debrid_api_key.clear();
            }
            self.persist_locked(&guard)?;
        }
        Ok(self.ui_summary_json())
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

}
