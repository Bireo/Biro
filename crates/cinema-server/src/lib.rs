//! Personal Cinema Full-Stack Rust Web Server (`cinema-server`):
//! Serves the Netflix × Apple TV Web UI + live auto-updating free catalogs (Cinemeta / Bangumi / TVMaze)
//! + WebP 500MB LRU image proxy + CORS-clean HTTP 206 Range & HLS streaming proxy
//! + real Rust core-hw DXGI 1.6 probe, SQLite watch progress, Local/SMB/WebDAV/Alist/Jellyfin/Stremio, and DLNA/Handoff.

mod ai_engine;
mod ai_short_core;
mod ai_short_catalog;
mod official_ai_catalog;
mod episode_identity;
mod alpha_deblend;
mod catalog;
mod danmaku;
mod favorites;
mod media_prefetch;
mod media_security;
mod mount_registry;
mod mounted_library;
mod migration_http;
mod native_mpv;
mod ocr_purify;
mod owned_card_video_proof;
mod packs;
mod pack_runtime_trust;
mod premium_sources;
mod search_suggest;
pub mod storage_config;
mod subtitles;
mod track_probe_jobs;
pub mod updater;
mod routes_hub;
mod routes_updater;
mod routes_vod;
mod vod;
use routes_hub::*;
use routes_updater::*;
use routes_vod::*;
mod whisper_sub;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use catalog::{LiveCatalogCache, WebMediaCard};
use chrono::Utc;
use core_bridge::CinemaCore;
use core_domain::{
    EnhancementConfig, MediaKind, MediaSpecs, PlaybackTelemetry, VideoPurifyConfig, WatchProgress,
};
use core_player::hls_cleaner::{clean_m3u8_playlist_with_probe, HlsCleanStats};
use core_player::mpv_profile::MpvBackendStage;
use core_storage::cache::{LruCacheManager, DEFAULT_CACHE_QUOTA_BYTES};
use core_storage::db::LocalDatabase;
use futures_util::stream;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use url::Url;

#[derive(Clone)]
struct CachedManifest {
    rewritten: String,
    stats: HlsCleanStats,
    inserted_at: Instant,
    ttl: Duration,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
struct CachePolicyConfig {
    #[serde(default = "default_cache_quota_mb")]
    quota_mb: u64,
    #[serde(default)]
    auto_clear_enabled: bool,
    #[serde(default = "default_auto_clear_days")]
    auto_clear_interval_days: u32,
    #[serde(default)]
    last_auto_clear_ms: i64,
}

fn default_cache_quota_mb() -> u64 {
    DEFAULT_CACHE_QUOTA_BYTES / (1024 * 1024)
}

fn default_auto_clear_days() -> u32 {
    7
}

impl Default for CachePolicyConfig {
    fn default() -> Self {
        Self {
            quota_mb: default_cache_quota_mb(),
            auto_clear_enabled: false,
            auto_clear_interval_days: default_auto_clear_days(),
            last_auto_clear_ms: 0,
        }
    }
}

fn insert_hls_manifest_cache(
    cache: &mut HashMap<(String, bool), CachedManifest>,
    key: (String, bool),
    entry: CachedManifest,
) {
    const MAX_ENTRIES: usize = 64;
    if !cache.contains_key(&key) && cache.len() >= MAX_ENTRIES {
        cache.retain(|_, v| v.inserted_at.elapsed() < v.ttl);
        if cache.len() >= MAX_ENTRIES {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, v)| v.inserted_at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest_key);
            }
        }
    }
    cache.insert(key, entry);
}

#[cfg(test)]
mod hls_manifest_cache_tests {
    use super::{insert_hls_manifest_cache, CachedManifest};
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn evicts_only_oldest_entry_instead_of_clearing_entire_cache() {
        let mut cache = HashMap::new();
        let base = Instant::now() - Duration::from_secs(120);
        for i in 0..64u64 {
            insert_hls_manifest_cache(
                &mut cache,
                (format!("https://example.invalid/{i}.m3u8"), true),
                CachedManifest {
                    rewritten: format!("#EXTM3U\n{i}"),
                    stats: Default::default(),
                    inserted_at: base + Duration::from_millis(i * 10),
                    ttl: Duration::from_secs(600),
                },
            );
        }
        assert_eq!(cache.len(), 64);
        insert_hls_manifest_cache(
            &mut cache,
            ("https://example.invalid/64.m3u8".into(), true),
            CachedManifest {
                rewritten: "#EXTM3U\n64".into(),
                stats: Default::default(),
                inserted_at: Instant::now(),
                ttl: Duration::from_secs(600),
            },
        );
        assert_eq!(cache.len(), 64);
        assert!(!cache.contains_key(&("https://example.invalid/0.m3u8".into(), true)));
        assert!(cache.contains_key(&("https://example.invalid/1.m3u8".into(), true)));
        assert!(cache.contains_key(&("https://example.invalid/64.m3u8".into(), true)));
    }
}

#[derive(Clone)]
struct AppState {
    core: Arc<CinemaCore>,
    library_write: Arc<tokio::sync::Mutex<()>>,
    webdav_sync: Arc<tokio::sync::Mutex<()>>,
    ai_short_grant_write: Arc<tokio::sync::Mutex<()>>,
    img_cache: Arc<Mutex<LruCacheManager>>,
    cache_policy: Arc<RwLock<CachePolicyConfig>>,
    catalog: Arc<LiveCatalogCache>,
    http: Client,
    img_http: Client,
    catalog_img_http: Client,
    catalog_image_dns: media_security::CatalogImageDns,
    catalog_media_urls: Arc<RwLock<HashMap<String, Vec<CatalogMediaAdmission>>>>,
    stream_http: Client,
    /// Long-lived streaming client (idle read_timeout only, NO hard wall-clock timeout!)
    /// so 4K MP4 / PanSou / Emby / rqbit / peak-hour HLS segments never get aborted at 12-16s.
    media_http: Client,
    mount_media_http: Client,
    public_media_http: Client,
    public_auth_media_http: Client,
    web_root: PathBuf,
    /// Registered remote Stremio addon manifests persisted in memory/SQLite.
    addons: Arc<RwLock<Vec<Value>>>,
    /// Mounted user sources list for UI visibility.
    mounted_sources: Arc<RwLock<Vec<Value>>>,
    mount_runtime: Arc<RwLock<HashMap<String,mount_registry::ActiveMount>>>,
    mount_credential_tags: Arc<RwLock<HashMap<String,String>>>,
    /// Map of token -> local/remote stream target for same-origin CORS-safe media proxy.
    media_tokens: Arc<RwLock<HashMap<String, ProxiedTarget>>>,
    admitted_handoff_urls: Arc<RwLock<HashMap<String, Instant>>>,
    track_probes: track_probe_jobs::TrackProbeRegistry,
    /// Ultra-fast RAM poster cache (key -> (content_type, Bytes, inserted_at)) — O(1) zero-copy hit, byte-bounded LRU!
    img_ram_cache: Arc<RwLock<HashMap<String, (String, axum::body::Bytes, Instant)>>>,
    /// In-flight deduplication table so identical image URLs share a single upstream fetch.
    img_inflight: Arc<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>>,
    /// Optional modular resource pack manager (shaders / RIFE / LaMa / multi-mirror developer config).
    packs: packs::PackManager,
    /// Short negative cache for dead image URLs (TTL 180s) so broken covers never block sockets repeatedly.
    img_neg_cache: Arc<RwLock<HashMap<String, Instant>>>,
    /// Per-host failure counter & cooldown (host -> (fail_count, last_fail)) to prevent dead CDNs clogging sockets.
    img_host_failures: Arc<RwLock<HashMap<String, (u32, Instant)>>>,
    /// Pre-raced M3U8 playlist RAM cache keyed by (raw_url, clean_enabled) so ?raw=1 never hits a scrubbed cache!
    hls_manifest_cache: Arc<RwLock<HashMap<(String, bool), CachedManifest>>>,
    /// Pre-fetched opening `.ts` segment RAM cache (key -> (content_type, Bytes, inserted_at)), byte-bounded LRU!
    hls_seg_cache: Arc<RwLock<HashMap<String, (String, axum::body::Bytes, Instant)>>>,
    /// Short-TTL cache for verified indexed local media canonical paths so rapid 206 Range reads avoid sync disk I/O.
    local_authority_cache: Arc<RwLock<HashMap<(String, String), Instant>>>,
    /// Shared LAN HTTP client (no_proxy, no redirect) for UPnP/DLNA device XML discovery.
    lan_http: Client,
    /// Shared DLNA AVTransport SOAP controller reusing persistent HTTP connections across polls.
    dlna_ctrl: Option<Arc<core_casting::dlna::DlnaController>>,
    /// Unified 4K zero-watermark multi-channel hub (PanSou + Cloud Temp Transfer, Stremio + rqbit, Emby/Jellyfin).
    hub: Arc<premium_sources::PremiumHubManager>,
    /// Real DirectML GPU ONNX neural inpainting / blind decomposition engine (SLBR / LaMa / MI-GAN).
    ai_gpu: ai_engine::AiGpuEngine,
    /// PC-only offline cinema-grade clean export job manager (P1 stroke mask + FFmpeg / ProPainter).
    purify_export: alpha_deblend::PurifyExportManager,
    owned_card_grants: Arc<Mutex<HashMap<String,OwnedCardLease>>>,
    /// Offline local Whisper AI subtitle transcription & bilingual translation job manager.
    whisper: whisper_sub::WhisperSubManager,
    /// Real Native mpv GPU-Next (libplacebo / Vulkan / RTX VSR / VapourSynth RIFE) launcher & IPC controller.
    native_mpv: native_mpv::NativeMpvController,
    /// Multi-thread 2 MiB aligned HTTP Range prefetch & bounded LRU ring-buffer engine.
    media_prefetch: Arc<media_prefetch::MediaPrefetchEngine>,
    /// Active server data root (DB & core settings live here during this process lifetime).
    active_data_root: PathBuf,
    /// Persistent user storage location config (unified data root + optional cache/packs/torrent overrides).
    storage_cfg: Arc<RwLock<storage_config::StoragePathsConfig>>,
    /// Full-platform auto-updater manager (China-accessible manifest racing + mirror failover + SHA-256).
    updater: updater::UpdateManager,
    /// Bound HTTP port of this embedded server (for passing local proxied streams to native mpv).
    server_port: u16,
    android_migration_nonce: Option<Arc<str>>,
}

#[derive(Clone)]
struct CatalogMediaAdmission{source_id:String,stream_id:String,observed:Instant}
#[derive(Clone)]
struct ProxiedTarget {
    url_or_path: String,
    headers: HashMap<String, String>,
    trusted_origin: bool,
    public_scope:Option<Arc<media_security::RegisteredMediaHttp>>,
    hls_hint:bool,
    clean_authorized_markers:bool,
    clean_vod_ads:bool,
    catalog_sources:Vec<String>,
    configured_origin_required:bool,
    hub_grant:Option<premium_sources::HubMediaGrant>,
    mount_grant:Option<mount_registry::MountGrant>,
    allow_public_mount_redirect:bool,
    /// Trusted root-domain suffixes for server-minted cloud-drive tokens (e.g. quark.cn, baidupcs.com)
    /// so cross-subdomain CDN 302 hops retain required UA/Referer/Cookie headers without leaking to third parties.
    redirect_header_domains:Vec<String>,
    // For scanned local files, retain the actual indexed identity, not only a path.
    local_media_id:Option<String>,
    mount_hls_children:Arc<RwLock<HashMap<String,String>>>,
    hls_children: Arc<RwLock<std::collections::HashSet<String>>>,
    created_at: Instant,
    last_accessed_ms: Arc<std::sync::atomic::AtomicU64>,
}

fn proxy_clock_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

impl ProxiedTarget {
    fn touch(&self) {
        self.last_accessed_ms.store(proxy_clock_ms(), std::sync::atomic::Ordering::Relaxed);
    }
}

fn register_media_token(
    state: &AppState,
    url_or_path: String,
    headers: HashMap<String, String>,
) -> String {
    let trusted_origin=!is_safe_public_http_url(&url_or_path,false);
    let hls_hint=url_or_path.to_ascii_lowercase().contains(".m3u8");
    // These tokens are generated only from the server's actual configured Hub
    // resolver results, not an arbitrary caller URL.
    register_media_token_scoped(state,url_or_path,headers,trusted_origin,true,hls_hint)
}
fn register_cloud_media_token(
    state: &AppState,
    url_or_path: String,
    headers: HashMap<String, String>,
    redirect_header_domains: Vec<String>,
) -> String {
    let token = register_media_token(state, url_or_path, headers);
    if !redirect_header_domains.is_empty() {
        if let Ok(mut map) = state.media_tokens.write() {
            if let Some(t) = map.get_mut(&token) {
                t.redirect_header_domains = redirect_header_domains;
            }
        }
    }
    token
}
fn register_media_token_scoped(
    state:&AppState,url_or_path:String,headers:HashMap<String,String>,trusted_origin:bool,
    verified_source:bool,hls_hint:bool,
)->String{
    let public_scope=if verified_source{
        media_security::RegisteredMediaHttp::new(&state.catalog_image_dns,&url_or_path).map(Arc::new)
    }else{None};
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    if let Ok(mut map) = state.media_tokens.write() {
        // Evict only the least-recently-used 25% when full, never evicting active native playback tokens.
        if map.len() >= 256 {
            let active_native_url = state.native_mpv.status()["session"]["stream_url"]
                .as_str()
                .map(|s| s.to_string());
            let mut entries: Vec<(String, u64)> = map
                .iter()
                .filter(|(k, _)| {
                    active_native_url
                        .as_deref()
                        .is_none_or(|u| !u.ends_with(k.as_str()))
                })
                .map(|(k, v)| (k.clone(), v.last_accessed_ms.load(std::sync::atomic::Ordering::Relaxed)))
                .collect();
            entries.sort_by_key(|(_, ts)| *ts);
            for (old_k, _) in entries.into_iter().take(64) {
                map.remove(&old_k);
            }
        }
        let now_ms = proxy_clock_ms();
        map.insert(
            token.clone(),
            ProxiedTarget {
                url_or_path,
                headers:media_security::sanitize_headers(headers),
                trusted_origin,
                public_scope,
                hls_hint,
                clean_authorized_markers:false,
                clean_vod_ads:false,
                catalog_sources:Vec::new(),
                configured_origin_required:false,
                hub_grant:None,
                mount_grant:None,
                allow_public_mount_redirect:false,
                redirect_header_domains:Vec::new(),
                local_media_id:None,
                mount_hls_children:Arc::default(),
                hls_children:Arc::default(),
                created_at: Instant::now(),
                last_accessed_ms: Arc::new(std::sync::atomic::AtomicU64::new(now_ms)),
            },
        );
    }
    token
}

/// Cleanly stops any active native mpv process launched by the embedded server.
pub fn stop_native_mpv() -> bool {
    native_mpv::stop_global_native_mpv()
}
/// Desktop-owned HWND lifecycle. No HTTP endpoint can register or activate a host.
pub fn register_native_video_host(wid:i64)->bool { native_mpv::register_video_host(wid) }
pub fn activate_native_video_host(wid:i64)->bool { native_mpv::activate_video_host(wid) }
pub fn deactivate_native_video_host(wid:i64) { native_mpv::deactivate_video_host(wid) }
pub fn unregister_native_video_host(wid:i64) { native_mpv::unregister_video_host(wid) }

/// Starts the embedded Personal Cinema Axum server on `127.0.0.1:<port>` (pass `0` for ephemeral port)
/// and returns the bound address + background server task handle. Used by both standalone CLI and Windows Desktop App.
pub async fn start_embedded_server(
    data_dir: PathBuf,
    web_root: PathBuf,
    port: u16,
    device_id: &str,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), String> {
    start_embedded_server_inner(data_dir,web_root,port,device_id,None).await
}

/// The parallel Android app owns strict loopback 18790 and supplies a new random
/// per-start nonce from its native bootstrap. Legacy apps and ordinary hosts never
/// receive a migration session; no implicit alternate endpoint is allowed.
pub async fn start_embedded_server_with_migration_nonce(
    data_dir:PathBuf,web_root:PathBuf,port:u16,device_id:&str,nonce:String,
)->Result<(SocketAddr,tokio::task::JoinHandle<()>),String>{
    if port!=18790 || !(43..=128).contains(&nonce.len()) ||
        !nonce.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){
        return Err("invalid parallel migration server identity".into());
    }
    start_embedded_server_inner(data_dir,web_root,port,device_id,Some(Arc::<str>::from(nonce))).await
}

async fn start_embedded_server_inner(
    data_dir:PathBuf,web_root:PathBuf,port:u16,device_id:&str,
    android_migration_nonce:Option<Arc<str>>,
)->Result<(SocketAddr,tokio::task::JoinHandle<()>),String>{
    let _ = std::fs::create_dir_all(&data_dir);
    // Pre-warm the OnceLock D3D11VA hardware decode matrix off the Tokio async worker pool.
    let _ = tokio::task::spawn_blocking(core_hw::probe_hardware_decode_matrix);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr} failed: {e}"))?;
    let bound_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?;

    let boot_db = LocalDatabase::open(data_dir.join("cinema.db"))
        .map_err(|e| format!("failed to open cinema.db: {e}"))?;
    let effective_device_id = std::env::var("CINEMA_DEVICE_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            boot_db
                .get_setting("biro_sync_device_id_v1")
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(|s| s.to_string()))
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| {
            let generated = format!(
                "{}-{}",
                device_id.trim(),
                &uuid::Uuid::new_v4().simple().to_string()[..12]
            );
            let _ = boot_db.set_setting("biro_sync_device_id_v1", &json!(generated));
            generated
        });

    let core = Arc::new(
        CinemaCore::init(&data_dir, &effective_device_id)
            .map_err(|e| format!("failed to init CinemaCore: {e}"))?,
    );
    let saved_cache_policy: CachePolicyConfig = core
        .get_setting("cache_policy")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let initial_quota_bytes = saved_cache_policy.quota_mb.clamp(64, 8192) * 1024 * 1024;
    let storage_cfg_initial = storage_config::load_storage_config();
    let eff_storage = storage_config::resolve_effective_paths(&data_dir, &storage_cfg_initial);
    let _ = std::fs::create_dir_all(&eff_storage.cache_dir);
    let _ = std::fs::create_dir_all(&eff_storage.packs_dir);
    let _ = std::fs::create_dir_all(&eff_storage.torrent_dir);

    let db = LocalDatabase::open(data_dir.join("cinema.db"))
        .map_err(|e| format!("failed to open cinema.db: {e}"))?;
    let cache_mgr = match LruCacheManager::new(&eff_storage.cache_dir, db.clone(), initial_quota_bytes) {
        Ok(mgr) => mgr,
        Err(first_err) => {
            let fallback_cache = data_dir.join("cache");
            tracing::warn!(
                "cache dir {:?} unavailable ({first_err}); falling back to {:?}",
                eff_storage.cache_dir,
                fallback_cache
            );
            LruCacheManager::new(&fallback_cache, db, initial_quota_bytes)
                .map_err(|e| format!("failed to open lru cache: {e}"))?
        }
    };
    let img_cache = Arc::new(Mutex::new(cache_mgr));
    {
        let bg_cache = img_cache.clone();
        tokio::task::spawn_blocking(move || {
            if let Ok(mgr) = bg_cache.lock() {
                let _ = mgr.reconcile_disk_entries();
                let _ = mgr.enforce_quota();
            }
        });
    }
    let cache_policy = Arc::new(RwLock::new(saved_cache_policy));

    let http = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_millis(2500))
        .timeout(Duration::from_secs(12))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(32)
        .build()
        .expect("http client");

    let image_builder=||Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(48);
    let img_http=media_security::public_client(image_builder(),false).build().expect("public image http client");
    let catalog_image_dns=media_security::CatalogImageDns::shared();
    let catalog_img_http=catalog_image_dns.client_builder(image_builder().connect_timeout(Duration::from_secs(12))).build().expect("catalog image http client");

    let stream_http = media_security::public_client(Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_millis(2200))
        .timeout(Duration::from_secs(16))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(64),false)
        .build()
        .expect("stream http client");

    let media_builder = || Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(Duration::from_secs(30))
        .tcp_nodelay(true)
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .pool_max_idle_per_host(64);
    let media_http=media_security::authorized_origin_client(media_builder())
        .build().expect("authorized-origin media streaming client");
    let mount_media_http=media_security::authorized_origin_client(media_builder()).redirect(reqwest::redirect::Policy::none()).build().expect("mounted-origin media client");
    let public_media_http=media_security::public_client(media_builder(),false).build().expect("public media streaming client");
    let public_auth_media_http=media_security::public_client(media_builder(),true).build().expect("authenticated public media streaming client");

    let saved_vod: Option<Vec<vod::VodSourceConfig>> = core
        .get_setting("vod_sources_v2")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<Vec<vod::VodSourceConfig>>(v).ok())
        .map(|mut list| {
            // Auto-migrate persisted VOD list:
            // 1. Prune confirmed-dead legacy built-in CDNs (keeping all user custom sources intact)
            // 2. Upgrade built-in endpoints to verified live mirrors & merge newly verified defaults
            let before_len = list.len();
            list.retain(|s| !vod::is_deprecated_dead_vod_source(&s.id, &s.api_url));
            let mut changed = list.len() != before_len;

            let defaults = vod::default_vod_sources();
            let def_by_id: HashMap<String, vod::VodSourceConfig> = defaults
                .iter()
                .cloned()
                .map(|d| (d.id.clone(), d))
                .collect();
            let hollywood_migrated = core
                .get_setting("ai_short_hollywood_default_v1")
                .ok()
                .flatten()
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let rich_pool_restored = core
                .get_setting("vod_sources_restore_rich_pool_v3")
                .ok()
                .flatten()
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            for existing_src in list.iter_mut() {
                if let Some(def) = def_by_id.get(&existing_src.id) {
                    if existing_src.api_url != def.api_url || existing_src.priority != def.priority {
                        existing_src.api_url = def.api_url.clone();
                        existing_src.priority = def.priority;
                        existing_src.status = def.status.clone();
                        changed = true;
                    }
                    if !rich_pool_restored && !existing_src.id.starts_with("vod:custom:") {
                        if existing_src.enabled != def.enabled {
                            existing_src.enabled = def.enabled;
                            existing_src.status = def.status.clone();
                            changed = true;
                        }
                    }
                    if !hollywood_migrated
                        && existing_src.id == crate::official_ai_catalog::HOLLYWOOD_SOURCE_ID
                        && !existing_src.enabled
                    {
                        existing_src.enabled = true;
                        changed = true;
                    }
                }
            }
            if !hollywood_migrated {
                let _ = core.set_setting("ai_short_hollywood_default_v1", &json!(true));
            }
            if !rich_pool_restored {
                let _ = core.set_setting("vod_sources_restore_rich_pool_v3", &json!(true));
            }

            let existing_urls: std::collections::HashSet<String> = list
                .iter()
                .map(|s| s.api_url.trim().trim_end_matches('/').to_ascii_lowercase())
                .collect();
            let existing_ids: std::collections::HashSet<String> =
                list.iter().map(|s| s.id.clone()).collect();
            for def in defaults {
                let norm = def.api_url.trim().trim_end_matches('/').to_ascii_lowercase();
                if !existing_ids.contains(&def.id) && !existing_urls.contains(&norm) {
                    list.push(def);
                    changed = true;
                }
            }
            if changed {
                let _ = core.set_setting("vod_sources_v2", &json!(list));
            }
            list
        });

    let saved_packs_cfg: Option<packs::PackDownloadConfig> = core
        .get_setting("packs_config_v1")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok());
    let packs_mgr = packs::PackManager::new(eff_storage.packs_dir.clone(), saved_packs_cfg);

    // Restore persisted Stage 1 / Stage 2 player backend selection (or auto-enable Stage 2 if mpv is installed)
    let enhancer_has_assets = packs_mgr.has_vapoursynth_runtime()
        || packs_mgr.find_rife_script().is_some()
        || packs_mgr.find_l4_span_model().is_some()
        || packs_mgr.find_l4_animejanai_model().is_some();
    if let Some(saved_stage) = core.get_setting("player_stage_v1").ok().flatten() {
        let stage2 = saved_stage
            .get("stage2")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let stage = if stage2 {
            MpvBackendStage::Stage2CustomLibplacebo
        } else {
            MpvBackendStage::Stage1MediaKit
        };
        let pack_dir = saved_stage
            .get("pack_dir")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                if stage2 && enhancer_has_assets {
                    Some(packs_mgr.enhancer_dir())
                } else {
                    None
                }
            });
        let _ = core.configure_player_stage(stage, pack_dir);
    } else if packs_mgr.find_mpv_exe().is_some() {
        let pack_dir = if enhancer_has_assets {
            Some(packs_mgr.enhancer_dir())
        } else {
            None
        };
        let _ = core.configure_player_stage(MpvBackendStage::Stage2CustomLibplacebo, pack_dir);
    }

    let hub_mgr = premium_sources::PremiumHubManager::new(&data_dir);
    hub_mgr.set_torrent_cache_dir(eff_storage.torrent_dir.clone());

    let state = AppState {
        core,
        library_write: Arc::default(),
        webdav_sync: Arc::default(),
        ai_short_grant_write: Arc::default(),
        img_cache,
        cache_policy,
        catalog: Arc::new(LiveCatalogCache::new(saved_vod)),
        http,
        img_http,
        catalog_img_http,
        catalog_image_dns,
        catalog_media_urls:Arc::default(),
        stream_http,
        media_http,
        mount_media_http,
        public_media_http,
        public_auth_media_http,
        web_root,
        addons: Arc::new(RwLock::new(vec![json!({
            "id": "com.linvo.cinemeta",
            "name": "Cinemeta V3 (全球元数据与 ClearLogo)",
            "version": "3.0.13",
            "url": "https://v3-cinemeta.strem.io/manifest.json",
            "protocol": "Stremio + xCinema v1.0 兼容"
        })])),
        mounted_sources: Arc::new(RwLock::new(vec![
            json!({"id": "vod:pool", "kind": "maccms", "label": "极速 / 金鹰 / 光速 / 红牛 / 非凡 / 魔都（多源聚合 · 智能去重）", "status": "在线"}),
            json!({"id": "discover:bangumi", "kind": "bangumi", "label": "Bangumi 番组计划（每日新番放送表）", "status": "在线"}),
        ])),
        mount_runtime: Arc::default(),
        mount_credential_tags: Arc::default(),
        media_tokens: Arc::new(RwLock::new(HashMap::new())),
        admitted_handoff_urls: Arc::new(RwLock::new(HashMap::new())),
        track_probes: track_probe_jobs::TrackProbeRegistry::default(),
        img_ram_cache: Arc::new(RwLock::new(HashMap::new())),
        img_inflight: Arc::new(Mutex::new(HashMap::new())),
        packs: packs_mgr,
        img_neg_cache: Arc::new(RwLock::new(HashMap::new())),
        img_host_failures: Arc::new(RwLock::new(HashMap::new())),
        hls_manifest_cache: Arc::new(RwLock::new(HashMap::new())),
        hls_seg_cache: Arc::new(RwLock::new(HashMap::new())),
        local_authority_cache: Arc::new(RwLock::new(HashMap::new())),
        lan_http: Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(2200))
            .build()
            .unwrap_or_else(|_| Client::new()),
        dlna_ctrl: core_casting::dlna::DlnaController::new().ok().map(Arc::new),
        hub: hub_mgr,
        ai_gpu: ai_engine::AiGpuEngine::new(),
        purify_export: alpha_deblend::PurifyExportManager::new(),
        owned_card_grants:Arc::new(Mutex::new(HashMap::new())),
        whisper: whisper_sub::WhisperSubManager::new(),
        native_mpv: native_mpv::NativeMpvController::new(),
        media_prefetch: Arc::new(media_prefetch::MediaPrefetchEngine::new()),
        updater: updater::UpdateManager::new(data_dir.join("updates")),
        active_data_root: data_dir,
        storage_cfg: Arc::new(RwLock::new(storage_cfg_initial)),
        server_port: bound_addr.port(),
        android_migration_nonce,
    };
    if let Some(saved) = state.core.get_setting("ai_short_sources_v1").ok().flatten() {
        let sources = state.catalog.list_vod_sources().await;
        let known: std::collections::HashSet<_> = sources.iter().map(|s| s.id.as_str()).collect();
        let restored = match serde_json::from_value::<Vec<ai_short_catalog::AiShortGrant>>(saved) {
            Ok(mut grants) => {
                // A removed source must not invalidate unrelated, still-existing
                // opt-outs. Do not rewrite the user's stored state during startup.
                grants.retain(|g| known.contains(g.source_id.as_str()));
                state.catalog.set_ai_short_grants(grants).await.is_ok()
            }
            Err(_) => false,
        };
        if !restored {
            // Preserve the fail-closed intent in the presence of corrupt grants:
            // do not accidentally re-enable automatic custom-source discovery.
            let disabled = sources.iter().filter(|s| s.id.starts_with("vod:custom:"))
                .take(128).map(|s| ai_short_catalog::AiShortGrant { source_id: s.id.clone(),
                    enabled: false, category_id: None, category_name: None }).collect();
            let _ = state.catalog.set_ai_short_grants(disabled).await;
            tracing::warn!("AI short-drama source grants were invalid; custom discovery disabled until explicitly configured");
        }
    }
    native_mpv::register_global_controller(state.native_mpv.clone());

    // Start LAN Handoff HTTP receiver + UDP beacon with a friendly platform display name.
    let handoff_display_name = {
        let low = effective_device_id.to_ascii_lowercase();
        if low.contains("ios") || low.contains("iphone") {
            "Biro iPhone"
        } else if low.contains("ipad") {
            "Biro iPad"
        } else if low.contains("android") {
            "Biro Android"
        } else if cfg!(target_os = "windows") {
            "Biro Windows"
        } else if cfg!(target_os = "macos") {
            "Biro Mac"
        } else {
            "Biro 影院"
        }
    };
    let _ = state
        .core
        .start_lan_handoff_receiver(SocketAddr::from(([0, 0, 0, 0], 0)), handoff_display_name)
        .await;

    // Background cache janitor: enforces oldest-to-newest quota AND optional scheduled full-cache clearing.
    let janitor_state = state.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1800));
        loop {
            ticker.tick().await;
            run_cache_janitor_tick(&janitor_state);
        }
    });

    // Warm up live catalog AND top hero/poster keys matching exact browser imgProxy parameters for instant RAM-HIT!
    let warm_state = state.clone();
    tokio::spawn(async move {
        let discover = warm_state.catalog.get_discover(false, true).await;
        admit_discover_artwork(&warm_state,&discover);
        let mut jobs: Vec<(String, u32, bool)> = Vec::new();
        for c in discover.hero.iter().take(6) {
            if let Some(u) = &c.backdrop_url {
                jobs.push((u.clone(), 1920, true));
            }
            if let Some(u) = &c.poster_url {
                jobs.push((u.clone(), 1920, true));
            }
        }
        for c in discover.hot_all.iter().take(18) {
            if let Some(u) = &c.poster_url {
                jobs.push((u.clone(), 440, false));
            }
        }
        let mut seen = std::collections::HashSet::new();
        let sem = Arc::new(tokio::sync::Semaphore::new(6));
        for (u, max_w, raw) in jobs.into_iter().filter(|k| seen.insert(k.clone())).take(28) {
            let st = warm_state.clone();
            let s = sem.clone();
            tokio::spawn(async move {
                let Ok(_permit) = s.acquire().await else { return; };
                let _ = fetch_and_cache_image(&st, &u, max_w, raw).await;
            });
        }
    });

    let app = Router::new()
        // Static Web App & Liveness
        .route("/", get(serve_index))
        .route("/assets/{*path}", get(serve_static))
        .route("/api/health", get(api_health))
        .route("/api/bootstrap", get(api_bootstrap))
        // Live Catalog, Faceted Full-Library Browse, Personalized Reco, Search, Calendar & Detail
        .route("/api/discover", get(api_discover))
        .route("/api/catalog", get(api_catalog))
        .route("/api/recommend", post(api_recommend))
        .route("/api/search", get(api_search))
        .route("/api/search/suggest", get(api_search_suggest))
        .route("/api/ai-short-dramas", get(api_ai_short_dramas))
        .route("/api/ai-short-dramas/sources", get(api_ai_short_sources).post(api_ai_short_sources_save))
        .route("/api/detail/{kind}/{id}", get(api_detail))
        .route("/api/detail/hub", get(api_detail_hub))
        .route("/api/detail/enrich", post(api_detail_enrich))
        .route("/api/play/health", post(api_play_health))
        // Multi-source MacCMS VOD Manager & ziyuanzhan Sync
        .route("/api/vod/sources", get(api_list_vod_sources).post(api_toggle_vod_source))
        .route("/api/vod/sources/toggle", post(api_toggle_vod_source))
        .route("/api/vod/sources/batch", post(api_batch_vod_sources))
        .route("/api/vod/sources/add", post(api_add_vod_source))
        .route("/api/vod/sources/sync-ziyuanzhan", post(api_sync_ziyuanzhan))
        // Unified 4K Zero-Watermark Multi-Channel Hub (Route A PanSou, Route B Stremio+rqbit, Route C Emby, Route 4 JSON Subs)
        .route("/api/hub/state", get(api_hub_state))
        .route("/api/hub/policy", post(api_hub_policy))
        .route("/api/hub/pansou/config", post(api_hub_pansou_config))
        .route("/api/hub/pansou/drive", post(api_hub_pansou_drive))
        .route("/api/hub/pansou/drive/remove", post(api_hub_pansou_drive_remove))
        .route("/api/hub/pansou/search", get(api_hub_pansou_search))
        .route("/api/hub/pansou/files", post(api_hub_pansou_files))
        .route("/api/hub/pansou/resolve", post(api_hub_pansou_resolve))
        .route("/api/hub/pansou/cleanup", post(api_hub_pansou_cleanup))
        .route("/api/hub/emby/save", post(api_hub_emby_save))
        .route("/api/hub/emby/remove", post(api_hub_emby_remove))
        .route("/api/hub/emby/probe", post(api_hub_emby_probe))
        .route("/api/hub/stremio/install", post(api_hub_stremio_install))
        .route("/api/hub/stremio/remove", post(api_hub_stremio_remove))
        .route("/api/hub/stremio/config", post(api_hub_rqbit_config))
        .route("/api/hub/rqbit/config", post(api_hub_rqbit_config))
        .route("/api/hub/rqbit/debrid", post(api_hub_debrid_config))
        .route("/api/hub/rqbit/install", post(api_hub_rqbit_install))
        .route("/api/hub/rqbit/probe", get(api_hub_rqbit_probe))
        .route("/api/hub/rqbit/stream", post(api_hub_rqbit_stream))
        .route("/api/hub/rqbit/cleanup", post(api_hub_rqbit_cleanup))
        .route("/api/hub/vod/import-sub", post(api_hub_vod_import_sub))
        .route("/api/hub/vod/demote", post(api_hub_vod_demote))
        // Universal Media Metadata Parser & Cross-Language Auto-Scraper (Any Source/Filename/URL)
        .route("/api/media/resolve-meta", post(api_media_resolve_meta))
        // Ultra-fast RAM + WebP 500MB LRU Image Proxy with auto multi-source fallback!
        .route("/api/img", get(api_image_proxy))
        // Same-origin CORS-safe Video/HLS 206 Range Proxy + Multi-line Fastest Racer + Segment Prefetch
        .route("/api/play/register", post(api_register_stream))
        .route("/api/play/fastest", post(api_fastest_stream))
        .route("/api/media/{token}", get(api_media_proxy).head(api_media_proxy))
        .route("/api/media/{token}/stats", get(api_media_stats))
        .route("/api/media/{token}/remux", get(api_media_remux))
        .route("/api/media/{token}/transcode", get(api_media_transcode))
        .route("/api/media/{token}/tracks", get(api_media_tracks))
        .route("/api/media/{token}/tracks/cancel", post(api_media_tracks_cancel))
        .route(
            "/api/media/{token}/subtitle/{idx}",
            get(api_media_extract_subtitle),
        )
        .route("/api/hls-proxy", get(api_hls_proxy))
        // Real Danmaku & Multi-format Subtitle Conversion
        .route("/api/danmaku", get(api_danmaku_fetch))
        .route(
            "/api/danmaku/parse-xml",
            post(api_danmaku_parse_xml)
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/subtitles/convert",
            post(api_subtitles_convert)
                .layer(axum::extract::DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route("/api/subtitles/whisper/start", post(api_whisper_sub_start))
        .route("/api/subtitles/whisper/cancel", post(api_whisper_sub_cancel))
        .route(
            "/api/subtitles/whisper/status/{job_id}",
            get(api_whisper_sub_status),
        )
        .route(
            "/api/subtitles/whisper/vtt/{job_id}",
            get(api_whisper_sub_vtt),
        )
        // Hardware DXGI, Player Plan, Hints, Watchdog & Watch Progress
        .route("/api/hardware", get(api_hardware))
        .route("/api/player/plan", post(api_player_plan))
        .route("/api/player/hint", post(api_player_hint))
        .route("/api/player/hint/dismiss", post(api_dismiss_hint))
        .route("/api/player/watchdog", post(api_watchdog))
        .route("/api/player/stage", post(api_configure_stage))
        .route("/api/progress", get(api_list_progress).post(api_save_progress))
        .route("/api/episode-progress", get(api_get_episode_progress).post(api_post_episode_progress))
        // Per-Series Lossless Purification Memory & Native WinRT OCR Watermark Probe
        .route(
            "/api/purify/profile/{media_id}",
            get(api_get_purify_profile).post(api_save_purify_profile),
        )
        .route(
            "/api/purify/ocr-probe",
            post(api_purify_ocr_probe)
                .layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)),
        )
        .route("/api/purify/owned-card/authorize",post(api_owned_card_authorize))
        .route("/api/purify/owned-card/video-only",post(api_owned_card_video_only))
        .route("/api/purify/owned-card/revoke",post(api_owned_card_revoke))
        .route("/api/purify/owned-card/ocr",post(api_owned_card_ocr)
            .layer(axum::extract::DefaultBodyLimit::max(1_600_000)))
        .route(
            "/api/purify/classify-lines",
            post(api_purify_classify_lines),
        )
        // P1 Multi-Frame Alpha Matte Inverse Deblending Solver & Cache
        .route(
            "/api/purify/alpha-solve",
            post(api_purify_alpha_solve)
                .layer(axum::extract::DefaultBodyLimit::max(28 * 1024 * 1024)),
        )
        .route(
            "/api/purify/alpha-cache/{key}",
            get(api_purify_alpha_cache_get).delete(api_purify_alpha_cache_delete),
        )
        // P2 PC-Only Offline Clean Export Pipeline
        .route("/api/purify/export-clean", post(api_purify_export_clean))
        .route("/api/purify/export-status", get(api_purify_export_status))
        .route("/api/purify/export-cancel", post(api_purify_export_cancel))
        // Optional Modular Resource Packs & Multi-Mirror Developer Config
        .route("/api/packs", get(api_packs_list))
        .route("/api/packs/config", post(api_packs_save_config))
        .route("/api/packs/probe-mirrors", post(api_packs_probe_mirrors))
        .route("/api/packs/install", post(api_packs_install))
        .route("/api/packs/cancel", post(api_packs_cancel))
        .route("/api/packs/uninstall", post(api_packs_uninstall))
        .route("/api/packs/verify", post(api_packs_verify))
        // Real DirectML GPU AI Inpainting (LaMa ONNX) & Native mpv GPU-Next (ArtCNN / Anime4K L / RTX VSR / RIFE)
        .route("/api/hw/decode-caps", get(api_hw_decode_caps))
        .route("/api/ai/status", get(api_ai_status))
        .route(
            "/api/ai/lama-inpaint",
            post(api_ai_lama_inpaint)
                .layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024)),
        )
        .route("/api/native-player/status", get(api_native_player_status))
        .route("/api/native-player/live", get(api_native_player_live))
        .route("/api/native-player/events", get(api_native_player_events))
        .route("/api/purify/local-compat/verify", post(api_purify_local_compat_verify))
        .route(
            "/api/native-player/osd-dimensions",
            get(api_native_player_osd_dimensions),
        )
        .route("/api/native-player/launch", post(api_native_player_launch))
        .route("/api/native-player/hot-update", post(api_native_player_hot_update))
        .route("/api/native-player/command", post(api_native_player_command))
        .route("/api/native-player/stop", post(api_native_player_stop))
        // Persisted User Settings & Local-First Library State (survives updates & WebView2 resets)
        .route("/api/settings", get(api_get_settings).post(api_save_settings))
        .route(
            "/api/user-state",
            get(api_get_user_state).post(api_save_user_state),
        )
        .route("/api/user-state/export", get(api_export_user_state))
        .route("/api/user-state/import", post(api_import_user_state))
        .route("/api/migration/preview", post(migration_http::preview).layer(axum::extract::DefaultBodyLimit::max(6*1024*1024)))
        .route("/api/migration/apply", post(migration_http::apply).layer(axum::extract::DefaultBodyLimit::max(6*1024*1024)))
        .route("/api/migration/rollback", post(migration_http::rollback).layer(axum::extract::DefaultBodyLimit::max(16*1024)))
        .route("/api/migration/receipts", post(migration_http::receipts).layer(axum::extract::DefaultBodyLimit::max(16*1024)))
        .route(
            "/api/sync/config",
            get(api_get_sync_config).post(api_save_sync_config),
        )
        // Library, Sources, Stremio Addons, Sync, Casting & Cache
        .route("/api/library", get(api_library))
        .route("/api/sources/scan-local", post(api_scan_local))
        .route("/api/sources/scan-remote", post(api_scan_remote))
        .route("/api/sources/mounts", get(mounted_library::list))
        .route("/api/sources/mounts/revoke", post(mounted_library::revoke))
        .route("/api/sources/stremio", post(api_install_stremio))
        .route("/api/sync/run", post(api_run_sync))
        .route("/api/cast/dlna", get(api_discover_dlna))
        .route("/api/cast/push", post(api_cast_push))
        .route("/api/cast/control", post(api_cast_control))
        .route("/api/cast/handoff/pending", get(api_cast_handoff_pending))
        .route("/api/cast/handoff/ack", post(api_cast_handoff_ack))
        .route("/api/cache", get(api_cache_usage))
        .route("/api/cache/quota", post(api_cache_quota))
        .route("/api/cache/policy", post(api_cache_policy))
        .route("/api/cache/clear", post(api_cache_clear))
        .route(
            "/api/storage/paths",
            get(api_storage_paths).post(api_storage_paths_save),
        )
        .route("/api/storage/pick-folder", post(api_storage_pick_folder))
        .route("/api/storage/open-folder", post(api_storage_open_folder))
        // Full-Platform Auto-Updater (Windows NSIS / Android APK / iOS / Web)
        .route("/api/updater/check", get(api_updater_check))
        .route("/api/updater/status", get(api_updater_status))
        .route("/api/updater/download", post(api_updater_download))
        .route("/api/updater/cancel", post(api_updater_cancel))
        .route("/api/updater/install", post(api_updater_install))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            enforce_local_request_boundary,
        ))
        .with_state(state);

    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((bound_addr, handle))
}

// ======================== Local Boundary Middleware & Static Files ========================

fn is_allowed_local_host(raw_host: &str, bound_port: u16) -> bool {
    let trimmed = raw_host.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('@') || trimmed.contains(' ') {
        return false;
    }
    let (host, port_opt) = if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return false;
        };
        let port = if after.is_empty() {
            None
        } else if let Some(p) = after.strip_prefix(':') {
            let Ok(parsed) = p.parse::<u16>() else { return false; };
            Some(parsed)
        } else {
            return false;
        };
        (ipv6, port)
    } else if let Some((h, p)) = trimmed.rsplit_once(':') {
        let Ok(parsed) = p.parse::<u16>() else { return false; };
        (h, Some(parsed))
    } else {
        (trimmed.as_str(), None)
    };
    if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
        return false;
    }
    if bound_port == 0 {
        return true;
    }
    match port_opt {
        Some(p) => p == bound_port,
        None => bound_port == 80,
    }
}

fn is_allowed_local_origin(raw_origin: &str, bound_port: u16) -> bool {
    let Ok(url) = Url::parse(raw_origin.trim()) else {
        return false;
    };
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let host_ok = match url.host() {
        Some(url::Host::Ipv4(v)) => v.is_loopback(),
        Some(url::Host::Ipv6(v)) => v.is_loopback(),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if !host_ok {
        return false;
    }
    bound_port == 0 || url.port_or_known_default() == Some(bound_port)
}

fn local_request_headers_allowed(headers: &HeaderMap, bound_port: u16) -> bool {
    // 1. Strict Host validation blocks DNS Rebinding against loopback ports.
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if !is_allowed_local_host(host, bound_port) {
        return false;
    }
    // 2. Reject any foreign Origin (cross-site XHR/fetch/form POST/sandboxed null).
    if let Some(origin_val) = headers.get(header::ORIGIN) {
        let Ok(origin_str) = origin_val.to_str() else {
            return false;
        };
        if !is_allowed_local_origin(origin_str, bound_port) {
            return false;
        }
    }
    // 3. Reject cross-site browser requests advertised via Fetch Metadata.
    if let Some(sfs_val) = headers.get("sec-fetch-site") {
        let Ok(sfs_str) = sfs_val.to_str() else {
            return false;
        };
        if sfs_str.trim().eq_ignore_ascii_case("cross-site") {
            return false;
        }
    }
    true
}

async fn enforce_local_request_boundary(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if !local_request_headers_allowed(req.headers(), state.server_port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut resp = next.run(req).await;
    // Strip wildcard CORS on loopback server responses so external browser tabs
    // cannot read local API or proxied media responses cross-origin.
    if resp
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .and_then(|v| v.to_str().ok())
        == Some("*")
    {
        resp.headers_mut().remove(header::ACCESS_CONTROL_ALLOW_ORIGIN);
    }
    resp
}

async fn serve_index(State(state): State<AppState>) -> Response {
    serve_file(state.web_root.join("index.html")).await
}

fn validate_static_rel_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.contains(':') {
        return None;
    }
    let mut clean = PathBuf::new();
    for comp in std::path::Path::new(raw).components() {
        match comp {
            std::path::Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s == "." || s == ".." {
                    return None;
                }
                clean.push(seg);
            }
            _ => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

async fn resolve_safe_static_path(web_root: &std::path::Path, raw_path: &str) -> Result<PathBuf, StatusCode> {
    let rel = validate_static_rel_path(raw_path).ok_or(StatusCode::FORBIDDEN)?;
    let canonical_root = tokio::fs::canonicalize(web_root)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let candidate = canonical_root.join(rel);
    let canonical_target = tokio::fs::canonicalize(&candidate)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(StatusCode::FORBIDDEN);
    }
    let meta = tokio::fs::metadata(&canonical_target)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    if !meta.is_file() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(canonical_target)
}

async fn serve_static(State(state): State<AppState>, Path(path): Path<String>) -> Response {
    match resolve_safe_static_path(&state.web_root, &path).await {
        Ok(safe_path) => serve_file(safe_path).await,
        Err(status) => status.into_response(),
    }
}

const APP_HTML_CSP: &str = "default-src 'self' blob: data:; script-src 'self' 'unsafe-inline' blob:; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https: http:; font-src 'self' data:; media-src 'self' blob: data:; connect-src 'self' http://127.0.0.1:* http://localhost:* ws://127.0.0.1:* ws://localhost:*; worker-src 'self' blob:; frame-ancestors 'none'; object-src 'none'; base-uri 'self'";

async fn serve_file(path: PathBuf) -> Response {
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let ct = match ext {
                "html" => "text/html; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "js" | "mjs" => "application/javascript; charset=utf-8",
                "json" => "application/json; charset=utf-8",
                "svg" => "image/svg+xml",
                "png" => "image/png",
                "webp" => "image/webp",
                "glsl" => "text/plain; charset=utf-8",
                _ => "application/octet-stream",
            };
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, ct)
                .header(header::CACHE_CONTROL, "no-cache")
                .header("X-Content-Type-Options", "nosniff")
                .header("X-Frame-Options", "DENY")
                .header("Referrer-Policy", "no-referrer");
            if ext == "html" {
                builder = builder.header("Content-Security-Policy", APP_HTML_CSP);
            }
            builder
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

// ======================== Live Catalog & Metadata ========================

#[derive(Deserialize)]
struct DiscoverQuery {
    refresh: Option<bool>,
    filter_low_quality: Option<bool>,
}

fn pref_bool(state: &AppState, key: &str, default_val: bool) -> bool {
    state
        .core
        .get_setting("user_preferences")
        .ok()
        .flatten()
        .and_then(|v| v.get(key).and_then(|b| b.as_bool()))
        .unwrap_or(default_val)
}

fn admit_card_artwork(state:&AppState,c:&WebMediaCard){
    for url in [&c.poster_url,&c.backdrop_url,&c.clear_logo_url].into_iter().flatten(){
        state.catalog_image_dns.admit_catalog_url(url);
    }
}
fn admit_discover_artwork(state:&AppState,discover:&catalog::DiscoverPayload){
    for card in discover.hero.iter().chain(&discover.hot_all).chain(&discover.movies)
        .chain(&discover.series).chain(&discover.cn_anime).chain(&discover.jp_anime)
        .chain(&discover.anime).chain(&discover.variety)
        .chain(discover.calendar.iter().flat_map(|day| day.items.iter()))
    {
        admit_card_artwork(state,card);
    }
}
fn admit_json_catalog_artwork(state:&AppState,items:&Value){
    if let Some(cards)=items.as_array(){
        for c in cards.iter().take(256){
            for key in ["poster_url","backdrop_url","clear_logo_url"]{
                if let Some(url)=c.get(key).and_then(Value::as_str){state.catalog_image_dns.admit_catalog_url(url);}
            }
        }
    }
}
async fn api_discover(
    State(state): State<AppState>,
    Query(q): Query<DiscoverQuery>,
) -> Json<Value> {
    let filter_lq = q
        .filter_low_quality
        .unwrap_or_else(|| pref_bool(&state, "filterLowQuality", true));
    let discover = state
        .catalog
        .get_discover(q.refresh.unwrap_or(false), filter_lq)
        .await;
    admit_discover_artwork(&state,&discover);
    let local_items = state.core.list_library(None, 100).unwrap_or_default();
    let local_cards: Vec<WebMediaCard> = local_items.into_iter().map(media_item_to_card).collect();

    Json(json!({
        "ok": true,
        "discover": discover,
        "local_library": local_cards,
    }))
}

async fn api_catalog(
    State(state): State<AppState>,
    Query(mut q): Query<catalog::CatalogQueryParams>,
) -> Json<Value> {
    if q.filter_low_quality.is_none() {
        q.filter_low_quality = Some(pref_bool(&state, "filterLowQuality", true));
    }
    let page = state.catalog.browse_catalog(&q).await;
    for c in &page.items{admit_card_artwork(&state,c);}
    Json(json!({ "ok": true, "catalog": page }))
}

async fn api_ai_short_dramas(
    State(state): State<AppState>,
    Query(mut q): Query<ai_short_catalog::AiShortQuery>,
) -> Response {
    if q.filter_low_quality.is_none() {
        q.filter_low_quality = Some(pref_bool(&state, "filterLowQuality", true));
    }
    let result = state.catalog.browse_ai_shorts(&q).await;
    admit_json_catalog_artwork(&state,&result["items"]);
    let status = if result.get("ok").and_then(Value::as_bool) == Some(false) {
        match result.get("error_code").and_then(Value::as_str) {
            Some("snapshot_expired" | "snapshot_changed") => StatusCode::CONFLICT,
            _ => StatusCode::BAD_REQUEST,
        }
    } else { StatusCode::OK };
    (status, [(header::CACHE_CONTROL, "no-store")], Json(result)).into_response()
}

async fn ai_short_sources_payload(state: &AppState) -> Value {
    let grants = state.catalog.get_ai_short_grants().await;
    let sources: Vec<Value> = state.catalog.list_vod_sources().await.into_iter().map(|s| json!({
        "id": s.id, "name": s.name, "enabled": s.enabled, "is_custom": s.id.starts_with("vod:custom:"),
    })).collect();
    json!({"ok": true, "grants": grants, "sources": sources})
}

async fn api_ai_short_sources(State(state): State<AppState>) -> Response {
    let _guard = state.ai_short_grant_write.lock().await;
    ([(header::CACHE_CONTROL, "no-store")], Json(ai_short_sources_payload(&state).await)).into_response()
}

#[derive(Deserialize)]
struct AiShortSourcesReq {
    grants: Vec<ai_short_catalog::AiShortGrant>,
    #[serde(default)]
    authorized: bool,
}

async fn api_ai_short_sources_save(
    State(state): State<AppState>,
    Json(req): Json<AiShortSourcesReq>,
) -> Response {
    let _guard = state.ai_short_grant_write.lock().await;
    if !req.authorized {
        return (StatusCode::BAD_REQUEST, Json(json!({
            "ok": false, "error": "请先明确确认所选来源允许用于 AI 短剧资源专区"
        }))).into_response();
    }
    let previous = state.catalog.get_ai_short_grants().await;
    if let Err(err) = state.catalog.set_ai_short_grants(req.grants.clone()).await {
        return (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error": err}))).into_response();
    }
    if state.core.set_setting("ai_short_sources_v1", &json!(req.grants)).is_err() {
        let _ = state.catalog.set_ai_short_grants(previous).await;
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({
            "ok": false, "error": "未能保存 AI 短剧来源授权配置"
        }))).into_response();
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(ai_short_sources_payload(&state).await)).into_response()
}

fn is_ai_short_catalog_id(id: &str) -> bool {
    id.get(.."ai-short:".len()).is_some_and(|p| p.eq_ignore_ascii_case("ai-short:"))
}

async fn ai_short_exact_detail_response(state: &AppState, kind: &str, id: &str, filter_low_quality:bool) -> Response {
    if kind == "series" {
        if let Some((detail, proof)) = state.catalog.ai_short_detail_with_filter(id,filter_low_quality).await {
            if detail.item.id == id {
                admit_card_artwork(state,&detail.item);
                admit_catalog_detail_media(state,&detail).await;
                if let Ok(mut data) = serde_json::to_value(detail) {
                    if let Some(item) = data.get_mut("item").and_then(Value::as_object_mut) {
                        item.insert("ai_short".to_string(), proof);
                        return ([(header::CACHE_CONTROL, "no-store")], Json(json!({
                            "ok": true, "detail": data, "hub_streams": [],
                            "pansou_hits": [], "magnet_hits": [],
                        }))).into_response();
                    }
                }
            }
        }
    }
    (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")], Json(json!({
        "ok": false, "error": "AI短剧来源不可用或条目已失效，请在专区刷新"
    }))).into_response()
}

async fn api_recommend(
    State(state): State<AppState>,
    Json(req): Json<catalog::TasteProfileReq>,
) -> Json<Value> {
    let rec = state.catalog.recommend_personalized(&req).await;
    for c in &rec.items{admit_card_artwork(&state,c);}
    Json(json!({ "ok": true, "recommend": rec }))
}

#[derive(Deserialize)]
struct SearchSuggestQuery {
    q: Option<String>,
    scope: Option<String>,
    limit: Option<String>,
    offset: Option<String>,
    filter_low_quality: Option<String>,
}

fn search_suggest_error(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"ok": false, "error": code}))).into_response()
}

fn parse_suggest_integer(raw: Option<&str>, default: usize) -> Option<usize> {
    match raw {
        None => Some(default),
        Some(s) if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) => s.parse().ok(),
        _ => None,
    }
}

fn search_suggestion_cover_proxy(raw:&str,admitted:bool)->Option<String>{
    let url=Url::parse(raw).ok()?;
    if !admitted||!is_safe_public_http_url(raw,false)||url.query().is_some()||url.fragment().is_some()||!url.username().is_empty()||url.password().is_some(){return None;}
    let path=url.path().to_ascii_lowercase();
    if ![".jpg",".jpeg",".png",".webp",".avif",".gif",".bmp"].iter().any(|ext|path.ends_with(ext)){return None;}
    let enc:String=url::form_urlencoded::byte_serialize(raw.as_bytes()).collect();Some(format!("/api/img?url={enc}&w=180"))
}
#[cfg(test)]
mod search_suggestion_cover_tests {
    use super::*;
    #[test]fn approved_public_raster_metadata_only_never_exposes_private_or_signed_sources(){
        let good="https://covers.example.com/owned.png";
        assert!(search_suggestion_cover_proxy(good,true).is_some_and(|v|v.starts_with("/api/img?url=")&&v.ends_with("&w=180")));
        assert!(search_suggestion_cover_proxy(good,false).is_none());
        for raw in ["http://127.0.0.1/owned.png","http://192.168.1.8/owned.png","https://covers.example.com/owned.png?token=synthetic","https://user:synthetic@covers.example.com/owned.png","https://covers.example.com/owned.svg","https://covers.example.com/owned.png#fragment"]{assert!(search_suggestion_cover_proxy(raw,true).is_none());}
    }
}

async fn api_search_suggest(
    State(state): State<AppState>,
    Query(q): Query<SearchSuggestQuery>,
) -> Response {
    let query = q.q.unwrap_or_default();
    let scope = match search_suggest::SearchScope::parse(q.scope.as_deref()) {
        Ok(scope) => scope,
        Err(err) => return search_suggest_error(err.code()),
    };
    let Some(limit) = parse_suggest_integer(q.limit.as_deref(), 8) else {
        return search_suggest_error("invalid_limit");
    };
    let Some(offset) = parse_suggest_integer(q.offset.as_deref(), 0) else {
        return search_suggest_error("invalid_offset");
    };
    let filter_lq = match q.filter_low_quality.as_deref() {
        Some("true") => true,
        Some("false") => false,
        None => pref_bool(&state, "filterLowQuality", true),
        Some(_) => return search_suggest_error("invalid_filter_low_quality"),
    };
    // Critical: consult admitted local/cache metadata only; no network, live
    // aggregated search or history writes on keystrokes.
    let result = match state.catalog.suggest_catalog(&query, scope, limit, offset, filter_lq).await {
        Ok(result) => result,
        Err(err) => return search_suggest_error(err.code()),
    };
    let items: Vec<Value> = result.items.into_iter().map(|item| {
        let cover_url=item.poster_url.as_deref().and_then(|raw|search_suggestion_cover_proxy(raw,state.catalog_image_dns.admitted_url(raw)));
        json!({"id":item.id,"kind":item.kind,"scope":item.scope.as_str(),"title":item.title,"year":item.year,"sub_category":item.sub_category,"source_label":item.source_label,"cover_url":cover_url,"match_reason":item.match_reason.as_str(),"matched_text":item.matched_text})
    }).collect();
    let coverage = match scope {
        search_suggest::SearchScope::All => "cached_catalog",
        search_suggest::SearchScope::AiShortDrama => "ai_provider_catalog",
    };
    (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")], Json(json!({
        "ok": true, "query": query, "scope": scope.as_str(), "items": items,
        "total": result.total, "has_more": result.has_more,
        "coverage": coverage, "truncated": result.truncated,
    }))).into_response()
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    filter_low_quality: Option<bool>,
}

async fn api_search(State(state): State<AppState>, Query(q): Query<SearchQuery>) -> Json<Value> {
    let query = q.q.unwrap_or_default();
    let filter_lq = q
        .filter_low_quality
        .unwrap_or_else(|| pref_bool(&state, "filterLowQuality", true));
    let (catalog_res, mut hub_res) = tokio::join!(
        state.catalog.search_all(&query, filter_lq),
        state.hub.search_all_channels(&query),
    );
    let (mut results, stats) = catalog_res;
    for c in &results{admit_card_artwork(&state,c);}
    let q_lower = query.to_ascii_lowercase();
    if !q_lower.is_empty() {
        let local_matches: Vec<WebMediaCard> = state
            .core
            .list_library(None, 10_000)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.title.to_ascii_lowercase().contains(&q_lower))
            .map(media_item_to_card)
            .collect();
        for m in local_matches {
            results.insert(0, m);
        }
        state
            .hub
            .enrich_hub_search_with_metadata(&query, &mut results, &mut hub_res)
            .await;
    }
    Json(json!({
        "ok": true,
        "query": query,
        "results": results,
        "stats": stats,
        "hub": hub_res,
    }))
}

#[derive(Deserialize)]
struct DetailHubQuery {
    title: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
}

async fn api_detail_hub(
    State(state): State<AppState>,
    Query(q): Query<DetailHubQuery>,
) -> Json<Value> {
    let title = q.title.trim();
    if title.is_empty() {
        return Json(json!({
            "ok": true,
            "hub_streams": [],
            "pansou_hits": [],
            "magnet_hits": [],
            "priority_policy": state.hub.snapshot().priority_policy,
        }));
    }
    let kind = q.kind.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("movie");
    let imdb_hint = q.id.as_deref().filter(|s| s.starts_with("tt"));
    let (premium_streams, pansou_hits, magnet_hits) = state
        .hub
        .resolve_premium_for_detail_episode(title, kind, imdb_hint, q.season, q.episode, 18000, 4500, 5000)
        .await;
    let policy = state.hub.snapshot().priority_policy;
    let stub_detail = catalog::WebDetailResponse {
        item: catalog::WebMediaCard {
            id: q.id.unwrap_or_default(),
            kind: kind.to_string(),
            sub_category: None,
            region: None,
            heat_score: 0.0,
            title: title.to_string(),
            original_title: None,
            year: None,
            rating: None,
            overview: String::new(),
            genres: Vec::new(),
            poster_url: None,
            backdrop_url: None,
            clear_logo_url: None,
            runtime: None,
            cast: Vec::new(),
            director: Vec::new(),
            awards: None,
            badges: Vec::new(),
            source_label: String::new(),
            local_path: None,
        },
        episodes: Vec::new(),
        streams: premium_streams.clone(),
        danmaku_samples: Vec::new(),
    };
    let verified_lines: Vec<_> = premium_streams
        .iter()
        .map(|line| verified_hub_line_json(&state, &stub_detail, line))
        .collect();
    Json(json!({
        "ok": true,
        "hub_streams": verified_lines,
        "pansou_hits": pansou_hits,
        "magnet_hits": magnet_hits,
        "priority_policy": policy,
    }))
}

#[derive(Deserialize)]
struct DetailEnrichReq {
    kind: String,
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    filter_low_quality:Option<bool>,
}

fn verified_hub_line_json(state:&AppState,detail:&catalog::WebDetailResponse,stream:&catalog::WebPlayableStream)->Value{
    let mut value=serde_json::to_value(stream).unwrap_or(Value::Null);
    // A Stremio actual provider request for an IMDb id is strong identity
    // evidence. A title-only Emby/PanSou search result is not.
    if stream.source_kind=="stremio"{
        if let Some(grant)=state.hub.direct_media_grant(&stream.url){
            let id=&detail.item.id;
            if id.starts_with("tt")&&id[2..].bytes().all(|v|v.is_ascii_digit()){
                if detail.episodes.is_empty()&&grant.resource_id==*id{
                    value["verified_item_id"]=json!(id);
                }else{
                    let matches:Vec<_>=detail.episodes.iter().filter(|ep|ep.season>0&&ep.episode>0
                        &&grant.resource_id==format!("{}:{}:{}",id,ep.season,ep.episode)).collect();
                    if matches.len()==1{value["verified_item_id"]=json!(id);value["verified_episode_id"]=json!(matches[0].id);}
                }
            }
        }
    }
    value
}
fn verified_detail_json(state:&AppState,detail:&catalog::WebDetailResponse)->Value{
    let mut data=serde_json::to_value(detail).unwrap_or(Value::Null);
    data["streams"]=Value::Array(detail.streams.iter().map(|line|verified_hub_line_json(state,detail,line)).collect());
    data
}

async fn api_detail_enrich(
    State(state): State<AppState>,
    Json(req): Json<DetailEnrichReq>,
) -> Response {
    if is_ai_short_catalog_id(&req.id) {
        return ai_short_exact_detail_response(&state, &req.kind, &req.id, req.filter_low_quality.unwrap_or(true)).await;
    }
    if mount_registry::remote_media_id(&req.id){
        return match state.core.get_media_item(&req.id){Ok(Some(item)) if mount_registry::remote_source_id(&item.source_id)=>mounted_library::detail(&state,item).await,_=>(StatusCode::NOT_FOUND,Json(json!({"ok":false,"error":"原挂载记录不存在或已失效"}))).into_response()};
    }
    match state
        .catalog
        .force_enrich_detail_with_title(&req.kind, &req.id, req.title.as_deref())
        .await
    {
        Some(mut detail) => {
            admit_card_artwork(&state,&detail.item);
            let imdb_hint = if req.id.starts_with("tt") {
                Some(req.id.as_str())
            } else {
                None
            };
            let (premium_streams, pansou_hits, magnet_hits) = state
                .hub
                .resolve_premium_for_detail(&detail.item.title, &detail.item.kind, imdb_hint)
                .await;
            let policy = state.hub.snapshot().priority_policy;
            if !premium_streams.is_empty() {
                if policy == "free_fast" {
                    detail.streams.extend(premium_streams.clone());
                } else {
                    let mut merged = premium_streams.clone();
                    merged.extend(detail.streams);
                    detail.streams = merged;
                }
            }
            admit_catalog_detail_media(&state,&detail).await;
            let verified_lines:Vec<_>=premium_streams.iter().map(|line|verified_hub_line_json(&state,&detail,line)).collect();
            let verified_detail=verified_detail_json(&state,&detail);
            Json(json!({
                "ok": true,
                "detail": verified_detail,
                "hub_streams": verified_lines,
                "pansou_hits": pansou_hits,
                "magnet_hits": magnet_hits,
            }))
            .into_response()
        }
        None => (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "未找到影片" }))).into_response(),
    }
}

#[derive(Deserialize)]
struct PlayHealthReq {
    source_id: String,
    ok: bool,
    #[serde(default)]
    latency_ms:Option<u32>,
    #[serde(default)]
    failure_kind:Option<String>,
}

async fn api_bootstrap(State(state): State<AppState>) -> Json<Value> {
    let settings = state
        .core
        .get_setting("web_ui_settings_v1")
        .ok()
        .flatten();
    let user_state = state
        .core
        .get_setting("web_user_state_v1")
        .ok()
        .flatten();
    let hw = state.core.hardware_profile().ok();
    let caps = state.core.hardware_capabilities().ok();
    let hub = state.hub.ui_summary_json();
    Json(json!({
        "ok": true,
        "has_persisted_settings": settings.is_some(),
        "settings": settings,
        "user_state": user_state,
        "hub": hub,
        "hardware": hw,
        "capabilities": caps,
    }))
}

async fn api_health(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "port": state.server_port,
        "status": "healthy"
    }))
}

async fn api_play_health(
    State(state): State<AppState>,
    Json(req): Json<PlayHealthReq>,
) -> Json<Value> {
    state
        .catalog
        .record_playback_health(&req.source_id,req.ok,req.latency_ms,req.failure_kind.as_deref())
        .await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize, Default)]
struct DetailQuery {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    filter_low_quality:Option<bool>,
}

async fn api_detail(
    State(state): State<AppState>,
    Path((kind, id)): Path<(String, String)>,
    Query(q): Query<DetailQuery>,
) -> Response {
    if is_ai_short_catalog_id(&id) {
        return ai_short_exact_detail_response(&state, &kind, &id, q.filter_low_quality.unwrap_or(true)).await;
    }
    // Exact scoped DB lookup; remote private media is never treated as a local path.
    if let Ok(Some(found)) = state.core.get_media_item(&id) {
        if mount_registry::remote_source_id(&found.source_id){return mounted_library::detail(&state,found).await;}
        {
            let source_path = found.source_path.clone();
            let card = media_item_to_card(found);
            let streams = vec![catalog::WebPlayableStream {
                id: format!("local:{}", card.id),
                label: "本地 / 私有片源直连".into(),
                quality: "原盘原画".into(),
                url: source_path,
                format: "mp4".into(),
                specs: vec!["本地原画".into(), "零压缩".into()],
                bitrate_label: "原盘直出".into(),
                source_kind: "local".into(),
                note: "本地磁盘或局域网 NAS 直连播放".into(),
            }];
            return Json(json!({
                "ok": true,
                "detail": {
                    "item": card,
                    "episodes": [],
                    "streams": streams,
                    "danmaku_samples": catalog::build_cinema_danmaku(&card.title)
                }
            }))
            .into_response();
        }
    }

    if mount_registry::remote_media_id(&id){return (StatusCode::NOT_FOUND,Json(json!({"ok":false,"error":"原挂载记录不存在或已失效"}))).into_response();}
    match state
        .catalog
        .get_detail_with_title(&kind, &id, q.title.as_deref())
        .await
    {
        Some(mut detail) => {
            admit_card_artwork(&state,&detail.item);
            let imdb_hint = if id.starts_with("tt") {
                Some(id.as_str())
            } else {
                None
            };
            let (premium_streams, pansou_hits, magnet_hits) = state
                .hub
                .resolve_premium_for_detail(&detail.item.title, &detail.item.kind, imdb_hint)
                .await;
            let policy = state.hub.snapshot().priority_policy;
            if !premium_streams.is_empty() {
                if policy == "free_fast" {
                    detail.streams.extend(premium_streams.clone());
                } else {
                    let mut merged = premium_streams.clone();
                    merged.extend(detail.streams);
                    detail.streams = merged;
                }
            }
            admit_catalog_detail_media(&state,&detail).await;
            let verified_lines:Vec<_>=premium_streams.iter().map(|line|verified_hub_line_json(&state,&detail,line)).collect();
            let verified_detail=verified_detail_json(&state,&detail);
            Json(json!({
                "ok": true,
                "detail": verified_detail,
                "hub_streams": verified_lines,
                "priority_policy": policy,
                "pansou_hits": pansou_hits,
                "magnet_hits": magnet_hits,
            }))
            .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Media not found" })),
        )
            .into_response(),
    }
}

// ======================== Image Proxy + WebP 500MB LRU Cache ========================

#[derive(Deserialize)]
struct ImgQuery {
    url: String,
    w: Option<u32>,
    /// Accepts "1", "true", "yes" seamlessly (fixes HTTP 400 from `&raw=1`!)
    raw: Option<String>,
}

fn parse_bool_flag(v: Option<&str>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1") | Some("true") | Some("yes")
    )
}

fn image_failure_scope(url_str:&str,admitted:bool)->Option<String>{
    let url=Url::parse(url_str).ok()?;
    Some(format!("{}:{}",if admitted{"catalog"}else{"ordinary"},url.host_str()?))
}
fn is_host_cooled_down(state:&AppState,url_str:&str,admitted:bool)->bool{
    let Some(key)=image_failure_scope(url_str,admitted)else{return false;};
    state.img_host_failures.read().ok().and_then(|map|map.get(&key).copied())
        .is_some_and(|(fails,last)|fails>=4&&last.elapsed()<Duration::from_secs(if admitted{10}else{15}))
}
// Return first failure within the scope to permit coarse, rate-limited diagnostics.
fn record_host_result(state:&AppState,url_str:&str,admitted:bool,ok:bool)->bool{
    let Some(key)=image_failure_scope(url_str,admitted)else{return false;};
    let Ok(mut map)=state.img_host_failures.write()else{return false;};
    if ok{map.remove(&key);return false;}
    let entry=map.entry(key).or_insert((0,Instant::now()));
    if entry.1.elapsed()>Duration::from_secs(if admitted{30}else{90}){*entry=(0,Instant::now());}
    entry.0=entry.0.saturating_add(1);entry.1=Instant::now();
    entry.0==1
}
fn note_image_negative(state:&AppState,key:String){
    if let Ok(mut neg)=state.img_neg_cache.write(){
        if neg.len()>1200{neg.clear();}
        neg.insert(key,Instant::now());
    }
}
async fn fetch_single_upstream_image(state:&AppState,url:&str)->Option<(String,Vec<u8>)>{
    let admitted=state.catalog_image_dns.admitted_url(url);
    if !image_origin_allowed(state,url).await||is_host_cooled_down(state,url,admitted){return None;}
    let neg_key=format!("{}:{url}",if admitted{"catalog"}else{"ordinary"});
    if let Ok(neg)=state.img_neg_cache.read(){
        if neg.get(&neg_key).is_some_and(|t|t.elapsed()<Duration::from_secs(if admitted{12}else{25})){return None;}
    }
    let client=if !is_safe_public_http_url(url,false)&&configured_media_origin(state,url).await{&state.media_http}
        else if admitted{&state.catalog_img_http}else{&state.img_http};
    let mut req=client.get(url).timeout(Duration::from_secs(if admitted{15}else{8})).header(header::ACCEPT,"image/webp,image/avif,image/png,image/jpeg,image/gif");
    if url.contains("bgm.tv"){req=req.header(header::REFERER,"https://bgm.tv/");}
    else if url.contains("douban"){req=req.header(header::REFERER,"https://movie.douban.com/");}
    let resp=match req.send().await{
        Ok(r) if r.status().is_success()=>r,
        Ok(r)=>{
            let status=r.status();
            if !matches!(status,StatusCode::NOT_FOUND|StatusCode::GONE) && record_host_result(state,url,admitted,false)&&admitted{
                tracing::info!(scope=?image_failure_scope(url,admitted),status=%status,"catalog image upstream HTTP failure");
            }
            note_image_negative(state,neg_key);return None;
        }
        Err(e)=>{
            if record_host_result(state,url,admitted,false)&&admitted{
                tracing::info!(scope=?image_failure_scope(url,admitted),timeout=e.is_timeout(),connect=e.is_connect(),"catalog image upstream transport failure");
            }
            note_image_negative(state,neg_key);return None;
        }
    };
    let declared=resp.headers().get(header::CONTENT_TYPE).and_then(|v|v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if declared.contains("svg")||declared.contains("html")||declared.contains("xml"){
        note_image_negative(state,neg_key);return None;
    }
    let Some(bytes)=media_security::bounded_bytes(resp,media_security::MAX_IMAGE_BYTES).await else{
        note_image_negative(state,neg_key);return None;
    };
    let Some(ct)=media_security::checked_image_mime(&bytes) else{note_image_negative(state,neg_key);return None;};
    record_host_result(state,url,admitted,true);
    Some((ct.to_string(),bytes))
}

async fn fetch_and_cache_image(
    state: &AppState,
    primary_url: &str,
    max_w: u32,
    preserve_raw: bool,
) -> Option<(String, axum::body::Bytes, &'static str)> {
    let cache_key = format!("img:{max_w}:{preserve_raw}:{primary_url}");

    // 1. Instant zero-copy RAM cache (<0.1ms, O(1) Bytes refcount clone, zero disk/SQLite lock!)
    if let Ok(ram) = state.img_ram_cache.read() {
        if let Some((ct, bytes, ts)) = ram.get(&cache_key) {
            if ts.elapsed() < Duration::from_secs(3600) && media_security::raster_mime(bytes).is_some_and(|mime|mime==ct) {
                return Some((ct.clone(), bytes.clone(), "RAM-HIT"));
            }
        }
    }

    // 2. Non-blocking SQLite/disk LRU cache check on blocking thread pool!
    let cache_arc = state.img_cache.clone();
    let key_disk = cache_key.clone();
    let disk_hit = tokio::task::spawn_blocking(move || {
        let path = cache_arc.lock().ok()?.get(&key_disk).ok()??.path;
        if std::fs::metadata(&path).ok()?.len()>media_security::MAX_IMAGE_BYTES as u64{return None;}
        let bytes=std::fs::read(&path).ok()?;
        let ct=media_security::checked_image_mime(&bytes)?.to_string();
        Some((ct, axum::body::Bytes::from(bytes)))
    })
    .await
    .ok()
    .flatten();

    if let Some((ct, bytes)) = disk_hit {
        insert_img_ram_cache(&state.img_ram_cache, cache_key, ct.clone(), bytes.clone());
        return Some((ct, bytes, "DISK-HIT"));
    }

    // 2.5 Singleflight in-flight deduplication: if another request is already fetching this exact key,
    // wait for it to finish and read directly from RAM cache (0 duplicate upstream sockets!).
    let inflight_waiter: Option<Arc<tokio::sync::Notify>> = {
        if let Ok(mut map) = state.img_inflight.lock() {
            if let Some(existing) = map.get(&cache_key) {
                Some(existing.clone())
            } else {
                map.insert(cache_key.clone(), Arc::new(tokio::sync::Notify::new()));
                None
            }
        } else {
            None
        }
    };
    if let Some(notify) = inflight_waiter {
        let wait_secs=if state.catalog_image_dns.admitted_url(primary_url){12}else{4};
        let _ = tokio::time::timeout(Duration::from_secs(wait_secs), notify.notified()).await;
        if let Ok(ram) = state.img_ram_cache.read() {
            if let Some((ct, bytes, _)) = ram.get(&cache_key) {
                if media_security::raster_mime(bytes).is_some_and(|mime|mime==ct){return Some((ct.clone(),bytes.clone(),"COALESCED-HIT"));}
            }
        }
    }

    struct InflightGuard<'a> {
        map: &'a Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
        key: String,
    }
    impl<'a> Drop for InflightGuard<'a> {
        fn drop(&mut self) {
            if let Ok(mut g) = self.map.lock() {
                if let Some(n) = g.remove(&self.key) {
                    n.notify_waiters();
                }
            }
        }
    }
    let _inflight_guard = InflightGuard {
        map: &state.img_inflight,
        key: cache_key.clone(),
    };

    // 3. Try primary URL, then automatically fall back to alternate station poster URLs if primary fails!
    let mut fetched = fetch_single_upstream_image(state, primary_url).await;
    if fetched.is_none() && primary_url.contains("lain.bgm.tv/pic/cover/l/") {
        let common_fb = primary_url.replace("/pic/cover/l/", "/pic/cover/c/");
        state.catalog_image_dns.admit_catalog_url(&common_fb);
        fetched = fetch_single_upstream_image(state, &common_fb).await;
    }
    if fetched.is_none() {
        let fallbacks = state.catalog.get_poster_fallbacks(primary_url).await;
        for fb in fallbacks {
            // This alternate came from the previously admitted server catalog,
            // never a caller-provided arbitrary fallback URL.
            state.catalog_image_dns.admit_catalog_url(&fb);
            if let Some(hit) = fetch_single_upstream_image(state, &fb).await {
                fetched = Some(hit);
                break;
            }
        }
    }
    let (upstream_ct, raw_bytes) = fetched?;

    // Store compact images directly without CPU WebP stall; transcode only huge >550KB assets on blocking pool.
    let (final_ct, final_bytes, tag) =
        if preserve_raw || matches!(upstream_ct.as_str(),"image/webp"|"image/gif"|"image/avif") || raw_bytes.len() <= 550 * 1024 {
            let ext = if upstream_ct.contains("png") {
                "png"
            } else if upstream_ct.contains("webp") {
                "webp"
            } else if upstream_ct=="image/gif" {"gif"} else if upstream_ct=="image/avif" {"avif"} else {
                "jpg"
            };
            let cache_store = state.img_cache.clone();
            let key_store = cache_key.clone();
            let raw_copy = raw_bytes.clone();
            tokio::task::spawn_blocking(move || {
                if let Ok(c) = cache_store.lock() {
                    let _ = c.store_blob(&key_store, "posters", ext, &raw_copy);
                }
            });
            (upstream_ct, raw_bytes, "MISS-FAST")
        } else {
            let cache_store = state.img_cache.clone();
            let key_store = cache_key.clone();
            let raw_copy = raw_bytes.clone();
            let stored = tokio::task::spawn_blocking(move || {
                let guard = cache_store.lock().ok()?;
                let asset = guard
                    .store_artwork_webp(&key_store, "posters", &raw_copy, max_w, max_w * 2)
                    .ok()?;
                std::fs::read(&asset.path).ok()
            })
            .await
            .ok()
            .flatten();
            if let Some(webp) = stored {
                ("image/webp".to_string(), webp, "MISS-WEBP")
            } else {
                (upstream_ct, raw_bytes, "MISS-RAW")
            }
        };

    let final_bytes = axum::body::Bytes::from(final_bytes);
    insert_img_ram_cache(
        &state.img_ram_cache,
        cache_key,
        final_ct.clone(),
        final_bytes.clone(),
    );
    Some((final_ct, final_bytes, tag))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
const IMG_RAM_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const IMG_RAM_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const IMG_RAM_CACHE_MAX_ENTRIES: usize = 520;
const HLS_SEG_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
const HLS_SEG_CACHE_MAX_ENTRIES: usize = 24;

/// Byte- and count-bounded oldest-first eviction keeps hot posters in RAM without unbounded heap growth.
fn insert_img_ram_cache(
    ram_lock: &RwLock<HashMap<String, (String, axum::body::Bytes, Instant)>>,
    key: String,
    ct: String,
    bytes: axum::body::Bytes,
) {
    let incoming = bytes.len();
    if incoming == 0 || incoming > IMG_RAM_CACHE_MAX_BYTES / 4 {
        return;
    }
    if let Ok(mut ram) = ram_lock.write() {
        let mut total_bytes: usize = ram.values().map(|(_, b, _)| b.len()).sum();
        if let Some((_, existing, _)) = ram.get(&key) {
            total_bytes = total_bytes.saturating_sub(existing.len());
        }
        if ram.len() >= IMG_RAM_CACHE_MAX_ENTRIES || total_bytes.saturating_add(incoming) > IMG_RAM_CACHE_MAX_BYTES {
            let now = Instant::now();
            ram.retain(|_, (_, _, ts)| now.saturating_duration_since(*ts) < Duration::from_secs(3600));
            total_bytes = ram.values().map(|(_, b, _)| b.len()).sum();
            if ram.len() >= IMG_RAM_CACHE_MAX_ENTRIES || total_bytes.saturating_add(incoming) > IMG_RAM_CACHE_MAX_BYTES {
                let mut entries: Vec<(String, Instant, usize)> = ram
                    .iter()
                    .map(|(k, (_, b, ts))| (k.clone(), *ts, b.len()))
                    .collect();
                entries.sort_by_key(|(_, ts, _)| *ts);
                for (old_k, _, old_sz) in entries {
                    if ram.len() < IMG_RAM_CACHE_MAX_ENTRIES
                        && total_bytes.saturating_add(incoming) <= IMG_RAM_CACHE_MAX_BYTES
                    {
                        break;
                    }
                    if ram.remove(&old_k).is_some() {
                        total_bytes = total_bytes.saturating_sub(old_sz);
                    }
                }
            }
        }
        ram.insert(key, (ct, bytes, Instant::now()));
    }
}

fn insert_hls_seg_cache(
    seg_lock: &RwLock<HashMap<String, (String, axum::body::Bytes, Instant)>>,
    key: String,
    ct: String,
    bytes: axum::body::Bytes,
) {
    let incoming = bytes.len();
    if incoming == 0 || incoming > HLS_SEG_CACHE_MAX_BYTES / 2 {
        return;
    }
    if let Ok(mut cache) = seg_lock.write() {
        let now = Instant::now();
        cache.retain(|_, (_, _, t)| now.saturating_duration_since(*t) < Duration::from_secs(45));
        let mut total_bytes: usize = cache.values().map(|(_, b, _)| b.len()).sum();
        if let Some((_, existing, _)) = cache.get(&key) {
            total_bytes = total_bytes.saturating_sub(existing.len());
        }
        if cache.len() >= HLS_SEG_CACHE_MAX_ENTRIES || total_bytes.saturating_add(incoming) > HLS_SEG_CACHE_MAX_BYTES {
            let mut entries: Vec<(String, Instant, usize)> = cache
                .iter()
                .map(|(k, (_, b, ts))| (k.clone(), *ts, b.len()))
                .collect();
            entries.sort_by_key(|(_, ts, _)| *ts);
            for (old_k, _, old_sz) in entries {
                if cache.len() < HLS_SEG_CACHE_MAX_ENTRIES
                    && total_bytes.saturating_add(incoming) <= HLS_SEG_CACHE_MAX_BYTES
                {
                    break;
                }
                if cache.remove(&old_k).is_some() {
                    total_bytes = total_bytes.saturating_sub(old_sz);
                }
            }
        }
        cache.insert(key, (ct, bytes, now));
    }
}

fn is_safe_public_http_url(url_str:&str,allow_lan:bool)->bool {
    media_security::safe_http_url(url_str,allow_lan)
}
async fn configured_media_origin(state:&AppState,raw:&str)->bool{
    if !is_safe_public_http_url(raw,true){return false;}
    let matches=|u:&str|media_security::same_http_origin(raw,u);
    if state.catalog.list_vod_sources().await.iter().any(|s|s.enabled && matches(&s.api_url)){return true;}
    let hub=state.hub.snapshot();
    if hub.emby_servers.iter().any(|s|s.enabled&&matches(&s.base_url))
        || (hub.pansou.enabled&&(matches(&hub.pansou.api_url)||hub.pansou.backup_api_urls.iter().any(|s|matches(s))))
        || (hub.stremio_magnet.rqbit_enabled&&matches(&hub.stremio_magnet.rqbit_url))
        || (!hub.stremio_magnet.mediaflow_proxy_url.trim().is_empty()&&matches(&hub.stremio_magnet.mediaflow_proxy_url)){return true;}
    false
}
fn indexed_local_media_authority(state:&AppState,raw:&str)->Option<(String,String)>{
    let media=state.core.find_media_by_source_path(raw).ok()?.into_iter()
        .find(|m|!mount_registry::remote_source_id(&m.source_id)&&m.source_path==raw)?;
    let path=std::fs::canonicalize(raw).ok()?;
    if !path.is_file(){return None;}
    Some((path.to_string_lossy().into_owned(),media.id))
}
fn allowed_indexed_local_path(state:&AppState,raw:&str)->Option<String>{
    indexed_local_media_authority(state,raw).map(|(path,_)|path)
}
async fn indexed_local_authority_current(state:&AppState,media_id:&str,canonical:&str)->bool{
    let cache_key = (media_id.to_string(), canonical.to_string());
    if let Ok(cache) = state.local_authority_cache.read() {
        if cache.get(&cache_key).is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return true;
        }
    }
    let core = state.core.clone();
    let mid = media_id.to_string();
    let canon = canonical.to_string();
    let verified = tokio::task::spawn_blocking(move || {
        core.get_media_item(&mid).ok().flatten().is_some_and(|media| {
            !mount_registry::remote_source_id(&media.source_id)
                && std::fs::canonicalize(&media.source_path)
                    .ok()
                    .is_some_and(|path| path.is_file() && path == std::path::Path::new(&canon))
        })
    })
    .await
    .unwrap_or(false);
    if verified {
        if let Ok(mut cache) = state.local_authority_cache.write() {
            if cache.len() >= 128 {
                cache.retain(|_, t| t.elapsed() < Duration::from_secs(2));
                if cache.len() >= 128 {
                    cache.clear();
                }
            }
            cache.insert(cache_key, Instant::now());
        }
    }
    verified
}
async fn image_origin_allowed(state:&AppState,url:&str)->bool{
    is_safe_public_http_url(url,false)||configured_media_origin(state,url).await
}
async fn api_image_proxy(State(state): State<AppState>, Query(q): Query<ImgQuery>) -> Response {
    if !image_origin_allowed(&state,&q.url).await {
        return StatusCode::FORBIDDEN.into_response();
    }
    let max_w = q.w.unwrap_or(640).clamp(160, 1920);
    let preserve_raw = parse_bool_flag(q.raw.as_deref()) || q.url.contains("/logo/");

    match fetch_and_cache_image(&state, &q.url, max_w, preserve_raw).await {
        Some((ct, bytes, cache_tag)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, ct)
            .header("X-Content-Type-Options","nosniff")
            .header("Content-Security-Policy","default-src 'none'; sandbox")
            .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
            .header("X-Cinema-Cache", cache_tag)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NOT_FOUND.into_response()),
    }
}

// Admit only exact media URLs actually emitted by an enabled catalog provider.
// A caller cannot manufacture a trusted host or stream id by sending a URL.
// These transient records contain no credentials other than the existing server
// detail field and are never persisted or logged.
async fn admit_catalog_detail_media(state:&AppState,detail:&catalog::WebDetailResponse){
    let enabled=state.catalog.list_vod_sources().await.into_iter()
        .filter(|s|s.enabled&&vod::provider_kind(s)=="maccms").map(|s|s.id).collect::<Vec<_>>();
    let Ok(mut map)=state.catalog_media_urls.write()else{return;};
    let now=Instant::now();
    map.retain(|_,values|{values.retain(|v|now.duration_since(v.observed)<Duration::from_secs(1800));!values.is_empty()});
    // Batch-evict oldest entries once upfront (O(N log N) instead of O(N^2) per episode on 1000+ ep anime!).
    const CATALOG_MEDIA_URL_CAP: usize = 32768;
    let incoming_estimate = detail.streams.len()
        + detail.episodes.iter().map(|e| e.streams.len()).sum::<usize>();
    if map.len().saturating_add(incoming_estimate) > CATALOG_MEDIA_URL_CAP {
        let mut by_age: Vec<(String, Instant)> = map
            .iter()
            .filter_map(|(k, v)| v.iter().map(|x| x.observed).max().map(|ts| (k.clone(), ts)))
            .collect();
        by_age.sort_by_key(|(_, ts)| *ts);
        let to_drop = (map.len() / 3).max(incoming_estimate.min(map.len()));
        for (old_k, _) in by_age.into_iter().take(to_drop) {
            map.remove(&old_k);
        }
    }
    for stream in detail.streams.iter().chain(detail.episodes.iter().flat_map(|e|e.streams.iter())){
        if stream.source_kind!="vod"||stream.url.len()>8192||!is_safe_public_http_url(&stream.url,false){continue;}
        let Some(source)=enabled.iter().filter(|id|stream.id==**id||stream.id.strip_prefix(id.as_str()).is_some_and(|r|r.starts_with(':'))).max_by_key(|id|id.len())else{continue;};
        if map.len()>=CATALOG_MEDIA_URL_CAP&&!map.contains_key(&stream.url){continue;}
        let entries=map.entry(stream.url.clone()).or_default();
        entries.retain(|v|v.source_id!=*source||v.stream_id!=stream.id);
        if entries.len()>=16{entries.remove(0);}
        entries.push(CatalogMediaAdmission{source_id:source.clone(),stream_id:stream.id.clone(),observed:now});
    }
}
async fn catalog_media_authorized_sources(state:&AppState,raw:&str,stream_id:Option<&str>)->Vec<String>{
    let candidates=state.catalog_media_urls.read().ok().and_then(|m|m.get(raw).cloned()).unwrap_or_default();
    if candidates.is_empty(){return Vec::new();}
    let enabled=state.catalog.list_vod_sources().await;
    let mut admitted:Vec<String>=candidates.iter().filter(|v|v.observed.elapsed()<Duration::from_secs(1800)
        &&stream_id.is_none_or(|id|id==v.stream_id)
        &&enabled.iter().any(|s|s.id==v.source_id&&s.enabled&&vod::provider_kind(s)=="maccms")).map(|v|v.source_id.clone()).collect();
    admitted.sort();admitted.dedup();admitted
}
fn attach_token_authority(state:&AppState,token:&str,sources:Vec<String>,configured:bool){
    if let Ok(mut map)=state.media_tokens.write(){if let Some(t)=map.get_mut(token){
        t.catalog_sources=sources;t.configured_origin_required=configured;
    }}
}
// Read-only current route/source verification. This never grants consent to
// alter any content or activate a card/alpha model.
#[derive(Deserialize)]
struct PurifyLocalCompatReq { stream_url:String, media_id:String, #[serde(default)] native_session_id:Option<String> }
async fn api_purify_local_compat_verify(State(state):State<AppState>,Json(req):Json<PurifyLocalCompatReq>)->Json<Value>{
    let denied=||Json(json!({"ok":false,"code":"compat_source_not_verified"}));
    let Some(token)=req.stream_url.strip_prefix("/api/media/").filter(|t|t.len()==64&&t.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))else{return denied();};
    if req.media_id.is_empty()||req.media_id.len()>128{return denied();}
    let Some(target)=state.media_tokens.read().ok().and_then(|m|m.get(token).cloned())else{return denied();};
    if target.local_media_id.as_deref()!=Some(req.media_id.as_str())||target.mount_grant.is_some()||target.hub_grant.is_some()||
       target.hls_hint||target.clean_authorized_markers||!target.headers.is_empty()||!target.catalog_sources.is_empty()||
       !owned_card_fixed_drive_path(&target.url_or_path)||!media_token_authority_current(&state,&target).await{return denied();}
    if let Some(sid)=req.native_session_id.as_deref(){
        let port=if state.server_port>0{state.server_port}else{8789};
        if !state.native_mpv.purify_compat_owns_source(sid,&format!("http://127.0.0.1:{port}/api/media/{token}")){return denied();}
    }
    Json(json!({"ok":true,"media_id":req.media_id}))
}

async fn media_token_authority_current(state:&AppState,target:&ProxiedTarget)->bool{
    if let Some(grant)=target.mount_grant.as_ref(){return mounted_library::current(state,grant);}
    if let Some(media_id)=target.local_media_id.as_deref(){return indexed_local_authority_current(state,media_id,&target.url_or_path).await;}
    // Internal Hub tokens and indexed local files have already been resolved
    // through their own server-authorized routes. Catalog tokens retain only
    // the actual enabled provider ids, not the transient discovery TTL.
    if target.catalog_sources.is_empty()&&!target.configured_origin_required&&target.hub_grant.is_none(){return true;}
    if target.hub_grant.as_ref().is_some_and(|g|state.hub.grant_still_current(g)){return true;}
    if target.configured_origin_required&&configured_media_origin(state,&target.url_or_path).await{return true;}
    state.catalog.any_enabled_maccms_source(&target.catalog_sources).await
}
fn media_client_for<'a>(state:&'a AppState,target:&'a ProxiedTarget,raw:&str,trusted:bool,has_headers:bool)->&'a Client{
    if target.mount_grant.is_some()&&!target.allow_public_mount_redirect{return &state.mount_media_http;}
    if trusted{return &state.media_http;}
    if target.public_scope.as_ref().is_some_and(|scope|scope.admitted(raw)){return &state.public_auth_media_http;}
    if has_headers{&state.public_auth_media_http}else{&state.public_media_http}
}

// ======================== CORS-Clean Media & HLS Range Proxy ========================

#[derive(Deserialize)]
struct RegisterStreamReq {
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    raw: bool,
    // Per exact, already-authorized source token; never infer consent from raw=false.
    #[serde(default)]
    clean_hls_ads: bool,
    #[serde(default)]
    clean_vod_ads: bool,
    #[serde(default)]
    authorized_media: bool,
    #[serde(default)]
    stream_id:Option<String>,
    #[serde(default)]
    format:Option<String>,
    #[serde(default)]
    reuse_token:Option<String>,
}

fn is_current_custom_hls_edit_issuer(id:&str,provider:&str,enabled:bool,same_origin:bool,exact_catalog_media:bool)->bool{
    enabled&&id.starts_with("vod:custom:")&&provider=="maccms"&&(exact_catalog_media||same_origin)
}
#[cfg(test)]
#[test]
fn only_current_custom_owner_edit_issuer_matches(){
    for id in ["vod:official:test","hub:test","emby:test",""]{
        assert!(!is_current_custom_hls_edit_issuer(id,"maccms",true,true,true));
    }
    assert!(!is_current_custom_hls_edit_issuer("vod:custom:fixture","maccms",false,true,true));
    assert!(!is_current_custom_hls_edit_issuer("vod:custom:fixture","other",true,true,true));
    assert!(!is_current_custom_hls_edit_issuer("vod:custom:fixture","maccms",true,false,false));
    assert!(is_current_custom_hls_edit_issuer("vod:custom:fixture","maccms",true,true,false));
    assert!(is_current_custom_hls_edit_issuer("vod:custom:fixture","maccms",true,false,true));
    let source="http://127.0.0.1:12345/owned/marked.m3u8";
    assert!(media_security::same_http_origin(source,"http://127.0.0.1:12345/owned/redirect.m3u8"));
    assert!(!media_security::same_http_origin(source,"http://127.0.0.1:12346/owned/marked.m3u8"));
    assert!(!media_security::same_http_origin(source,"https://127.0.0.1:12345/owned/marked.m3u8"));
}
async fn current_custom_hls_edit_issuer(state:&AppState,raw:&str,catalog_sources:&[String])->bool{
    // A normal catalog/hub playback grant is not a grant to modify that source.
    // Same-origin custom configured sources and exact, admitted CDN URLs from a
    // current custom MacCMS issuer may be edited only after an explicit consent.
    state.catalog.list_vod_sources().await.iter().any(|s|
        is_current_custom_hls_edit_issuer(&s.id,vod::provider_kind(s),s.enabled,
            media_security::same_http_origin(raw,&s.api_url),catalog_sources.contains(&s.id)))
}

fn admit_handoff_url(state: &AppState, raw: &str) {
    let url = raw.trim();
    if url.is_empty() || !is_safe_public_http_url(url, true) {
        return;
    }
    if let Ok(mut map) = state.admitted_handoff_urls.write() {
        map.retain(|_, ts| ts.elapsed() < Duration::from_secs(600));
        if map.len() >= 32 {
            if let Some(oldest) = map.iter().min_by_key(|(_, ts)| **ts).map(|(k, _)| k.clone()) {
                map.remove(&oldest);
            }
        }
        map.insert(url.to_string(), Instant::now());
    }
}

fn is_admitted_handoff_url(state: &AppState, raw: &str) -> bool {
    let url = raw.trim();
    if url.is_empty() {
        return false;
    }
    state
        .admitted_handoff_urls
        .read()
        .ok()
        .and_then(|map| map.get(url).copied())
        .is_some_and(|ts| ts.elapsed() < Duration::from_secs(600))
}

async fn api_register_stream(
    State(state): State<AppState>,
    Json(req): Json<RegisterStreamReq>,
) -> Json<Value> {
    let initial_hls=req.url.to_ascii_lowercase().contains(".m3u8");
    let hinted_hls=req.format.as_deref().is_some_and(|f|f.eq_ignore_ascii_case("hls"));
    let public=is_safe_public_http_url(&req.url,false);
    let remote=is_safe_public_http_url(&req.url,true);
    let configured=remote&&configured_media_origin(&state,&req.url).await;
    let handoff_allowed=remote&&is_admitted_handoff_url(&state,&req.url);
    let catalog_sources=if public{catalog_media_authorized_sources(&state,&req.url,req.stream_id.as_deref()).await}else{Vec::new()};
    let catalog_allowed=!catalog_sources.is_empty();
    let hub_grant=if public{state.hub.direct_media_grant(&req.url)}else{None};
    let hub_allowed=hub_grant.is_some();
    let trusted=(configured||handoff_allowed)&&(!public||media_security::resolves_configured_lan(&req.url).await);
    let mut local_media_id=None;
    let target=if remote&&(configured||catalog_allowed||hub_allowed||handoff_allowed){req.url.clone()} else if !remote && !req.url.starts_with("http://") && !req.url.starts_with("https://") {
        match indexed_local_media_authority(&state,&req.url){Some((path,id))=>{local_media_id=Some(id);path},None=>return Json(json!({"ok":false,"error":"本地媒体未扫描或授权","code":"source_not_authorized"}))}
    }else{return Json(json!({"ok":false,"error":"该媒体不属于当前已启用来源或已授权媒体","code":"source_not_authorized"}));};
    // A caller may present a previous opaque token, but only for the exact
    // same currently authorised URL, headers, media type and issuer. This
    // avoids repeating classification/DNS and losing Range cache on a decoder
    // switch without extending the lifetime/authority of another source.
    let clean_authorized_markers=remote && req.clean_hls_ads && req.authorized_media && !req.raw
        && current_custom_hls_edit_issuer(&state,&target,&catalog_sources).await;
    let clean_vod_ads = remote && req.clean_vod_ads && !req.raw && !catalog_sources.is_empty();
    let normalized_headers=media_security::sanitize_headers(req.headers);
    if let Some(previous)=req.reuse_token.as_deref().filter(|t|t.len()==64&&t.bytes().all(|v|v.is_ascii_hexdigit())){
        let prior=state.media_tokens.read().ok().and_then(|m|m.get(previous).cloned());
        if let Some(prior)=prior{
            let same_issuer=prior.mount_grant.is_none()&&prior.local_media_id==local_media_id&&prior.catalog_sources==catalog_sources&&prior.configured_origin_required==configured
                &&match (&prior.hub_grant,&hub_grant){
                    (None,None)=>true,(Some(a),Some(b))=>a.issuer_id==b.issuer_id&&a.generation==b.generation&&a.resource_id==b.resource_id,_=>false
                };
            if same_issuer&&prior.url_or_path==target&&prior.headers==normalized_headers&&prior.trusted_origin==trusted
                &&prior.clean_authorized_markers==clean_authorized_markers
                &&prior.clean_vod_ads==clean_vod_ads
                &&(!initial_hls||prior.hls_hint)&&(!hinted_hls||prior.hls_hint)&&media_token_authority_current(&state,&prior).await{
                return Json(json!({"ok":true,"token":previous,"proxy_url":format!("/api/media/{previous}"),"is_hls":prior.hls_hint,"raw":!(clean_authorized_markers||clean_vod_ads),"clean_hls_ads":clean_authorized_markers||clean_vod_ads,"reused":true}));
            }
        }
    }
    let token=register_media_token_scoped(&state,target,normalized_headers,trusted,configured||catalog_allowed||hub_allowed||handoff_allowed,initial_hls);
    attach_token_authority(&state,&token,catalog_sources,configured);
    if let Ok(mut map)=state.media_tokens.write(){if let Some(t)=map.get_mut(&token){t.hub_grant=hub_grant;t.clean_authorized_markers=clean_authorized_markers;t.clean_vod_ads=clean_vod_ads;t.local_media_id=local_media_id;}}
    // Signed playlists routinely omit their suffix. For unknown remote types,
    // use a bounded authorized HEAD/range probe, never an unscoped URL fetch.
    let lower=req.url.to_ascii_lowercase();
    let known_video=[".mp4",".mkv",".webm",".mov",".avi",".ts"].iter().any(|ext|lower.split('?').next().unwrap_or("").ends_with(ext));
    let mut is_hls=initial_hls;
    if remote&&!initial_hls&&(!known_video||hinted_hls){
        let target=state.media_tokens.read().ok().and_then(|m|m.get(&token).cloned());
        let verdict=match target{Some(t)=>probe_registered_hls(&state,&t).await,None=>None};
        let Some(verdict)=verdict else{
            if let Ok(mut map)=state.media_tokens.write(){map.remove(&token);}
            return Json(json!({"ok":false,"code":"source_probe_failed","error":"无法验证该线路的媒体类型，请重试或切换"}));
        };
        is_hls=verdict;
        if is_hls{if let Ok(mut map)=state.media_tokens.write(){if let Some(t)=map.get_mut(&token){t.hls_hint=true;}}}
    }
    Json(json!({
        "ok": true,
        "token": token,
        "proxy_url": format!("/api/media/{token}"),
        "is_hls": is_hls,
        "raw": !(clean_authorized_markers || clean_vod_ads),
        "clean_hls_ads": clean_authorized_markers || clean_vod_ads,
    }))
}

fn response_is_hls(resp:&reqwest::Response)->bool{
    resp.headers().get(header::CONTENT_TYPE).and_then(|v|v.to_str().ok())
        .is_some_and(|v|{let l=v.to_ascii_lowercase();l.contains("mpegurl")||l.contains("m3u8")})
}
async fn probe_registered_hls(state:&AppState,target:&ProxiedTarget)->Option<bool>{
    let raw=&target.url_or_path;
    let client=media_client_for(state,target,raw,target.trusted_origin,!target.headers.is_empty());
    let probe_deadline=Instant::now()+Duration::from_secs(6);
    tokio::time::timeout(Duration::from_secs(6),async{
        let attach=|mut r:reqwest::RequestBuilder|{for(k,v)in &target.headers{r=r.header(k,v);}r};
        let empty=HeaderMap::new();
        if let Ok(resp)=attach(client.head(raw)).timeout(Duration::from_secs(3)).send().await{
            let resp=follow_public_media_redirect(resp,&state.public_auth_media_http,&Method::HEAD,&empty,target.public_scope.as_deref(),Some(target),probe_deadline).await;
            if resp.status().is_success(){
                if response_is_hls(&resp){return Some(true);}
                if resp.headers().get(header::CONTENT_TYPE).and_then(|v|v.to_str().ok()).is_some_and(|m|m.starts_with("video/")||m.starts_with("audio/")){return Some(false);}
            }
        }
        let mut range=HeaderMap::new();range.insert(header::RANGE,HeaderValue::from_static("bytes=0-63"));
        let resp=attach(client.get(raw)).header(header::RANGE,"bytes=0-63").header(header::ACCEPT_ENCODING,"identity").send().await.ok()?;
        let mut resp=follow_public_media_redirect(resp,&state.public_auth_media_http,&Method::GET,&range,target.public_scope.as_deref(),Some(target),probe_deadline).await;
        if !resp.status().is_success(){return None;}
        if response_is_hls(&resp){return Some(true);}
        let mut prefix=Vec::with_capacity(64);
        while prefix.len()<64{
            let Some(chunk)=resp.chunk().await.ok()?else{break;};
            let take=(64-prefix.len()).min(chunk.len());prefix.extend_from_slice(&chunk[..take]);
            if std::str::from_utf8(&prefix).ok().is_some_and(|t|t.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U")){return Some(true);}
        }
        // Unknown octet-stream/HTML must not be guessed as MP4. A short
        // verified container signature is sufficient for a direct-media hint.
        let known_video=(prefix.len()>=8&&&prefix[4..8]==b"ftyp")
            ||prefix.starts_with(&[0x1a,0x45,0xdf,0xa3]) // Matroska/WebM
            ||prefix.starts_with(b"OggS")
            ||(prefix.len()>=12&&prefix.starts_with(b"RIFF")&&&prefix[8..12]==b"AVI ");
        known_video.then_some(false)
    }).await.ok().flatten()
}

#[derive(Deserialize)]
struct MediaProxyQuery {
    #[serde(default)]
    sub: Option<String>,
}

fn allow_hls_child(target:&ProxiedTarget,url:&Url)->bool{
    if target.mount_grant.is_some()&&!mount_registry::same_mount_hls_scope(&target.url_or_path,url){return false;}
    let same=media_security::same_http_origin(&target.url_or_path,url.as_str());
    if target.url_or_path.starts_with("https://")&&url.scheme()!="https"{return false;}
    if !is_safe_public_http_url(url.as_str(),same&&target.trusted_origin){return false;}
    let Ok(mut children)=target.hls_children.write() else{return false;};
    if children.len()>=8192&&!children.contains(url.as_str()){return false;}
    children.insert(url.to_string());
    if let Some(scope)=target.public_scope.as_ref(){scope.admit(url.as_str());}
    true
}

#[derive(Debug,PartialEq)]
struct StrictHlsAdPlan {
    kept_uris: Vec<String>,
    drop_flags: Vec<bool>,
    retained: Vec<core_player::hls_cleaner::RetainedTimeRange>,
    original_sec:f64,
    playback_sec:f64,
    removed:usize,
    skipped_sec:f64,
    fuse:bool,
}

fn strict_hls_attrs(text:&str)->Option<HashMap<String,String>> {
    // Attribute commas inside quoted values are not separators. Do not accept
    // ambiguous quoting, repeated keys or control characters as edit evidence.
    let mut out=HashMap::new();
    let mut in_quotes=false;
    let mut start=0usize;
    let mut parts=Vec::new();
    for (i,c) in text.char_indices() {
        match c {'"'=>in_quotes=!in_quotes, ',' if !in_quotes=>{parts.push(&text[start..i]);start=i+1;}, _=>{}}
    }
    if in_quotes{return None;}
    parts.push(&text[start..]);
    if parts.len()>64{return None;}
    for piece in parts {
        let (key,raw)=piece.split_once('=')?;
        let key=key.trim();let raw=raw.trim();
        if key.is_empty() || !key.bytes().all(|c|c.is_ascii_uppercase()||c.is_ascii_digit()||c==b'-') || raw.is_empty() || raw.len()>1024{return None;}
        let val=if raw.starts_with('"'){raw.strip_prefix('"')?.strip_suffix('"')?}else{raw};
        if val.contains('"') || val.is_empty() || val.chars().any(char::is_control){return None;}
        if out.insert(key.into(),val.into()).is_some(){return None;}
    }
    Some(out)
}
fn strict_marker_positive_duration(v:&str)->Option<f64>{
    if v.is_empty()||!v.bytes().all(|c|c.is_ascii_digit()||c==b'.')||v.bytes().filter(|c|*c==b'.').count()>1{return None;}
    let x=v.parse::<f64>().ok()?;
    (x.is_finite()&&x>0.0&&x<=3600.0).then_some(x)
}
// Segment durations and explicit cue boundaries must agree to a tight
// tolerance for declared timestamp rounding, never a guessed content interval.
fn strict_marker_duration_matches(a:f64,b:f64)->bool {
    a.is_finite()&&b.is_finite()&&(a-b).abs()<=0.05_f64.max(a*0.005).min(0.20)
}
fn valid_auxiliary_scte_payload(raw:&str)->bool{
    !raw.is_empty()&&raw.len()<=1024&&raw.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'+'|b'/'|b'='|b'_'|b'-'))
}
fn strict_cue_continuation(raw:&str,declared:f64,elapsed:f64)->bool{
    fn nonnegative(s:&str)->Option<f64>{
        if s.is_empty()||!s.bytes().all(|b|b.is_ascii_digit()||b==b'.')||s.bytes().filter(|b|*b==b'.').count()>1{return None;}
        let v=s.parse::<f64>().ok()?;(v.is_finite()&&v>=0.0&&v<=3600.0).then_some(v)
    }
    if let Some((e,d))=raw.split_once('/') {
        if !raw.contains('=')&&!raw.contains(','){
            return nonnegative(e).is_some_and(|v|strict_marker_duration_matches(v,elapsed))
                &&strict_marker_positive_duration(d).is_some_and(|v|strict_marker_duration_matches(v,declared));
        }
    }
    let(mut e,mut d,mut payload)=(None,None,false);
    for piece in raw.split(','){
        let Some((k,v))=piece.split_once('=')else{return false;};
        let k=k.trim();let v=v.trim();
        // Reserve a field at its first appearance. An invalid first value
        // must not be erased by a repeated valid value (including whitespace).
        match k{
            "ElapsedTime"|"ELAPSEDTIME" if e.is_none()=>{let Some(n)=nonnegative(v)else{return false;};e=Some(n);},
            "Duration"|"DURATION" if d.is_none()=>{let Some(n)=strict_marker_positive_duration(v)else{return false;};d=Some(n);},
            "SCTE35" if !payload&&valid_auxiliary_scte_payload(v)=>payload=true,
            _=>return false,
        }
    }
    e.is_some_and(|v|strict_marker_duration_matches(v,elapsed))&&d.is_some_and(|v|strict_marker_duration_matches(v,declared))
}
fn strict_hls_times_equal(a:f64,b:f64)->bool{
    a.is_finite()&&b.is_finite()&&(a-b).abs()<=0.000_01
}
fn strict_explicit_hls_ad_plan(playlist:&str)->Option<StrictHlsAdPlan>{
    // A separate independently checked finite marker plan. The pure cleaner
    // is allowed only to emit exactly this plan; no unscoped TS probes/races.
    if core_player::hls_cleaner::preserve_hls_manifest(playlist).stats.timeline.is_none(){return None;}
    let mut pending:Option<f64>=None;
    let mut opened:Option<(String,f64,f64,usize)>=None; // exact marker kind/ID, declared, observed, segment count
    let(mut original,mut playback,mut skipped)=(0.0,0.0,0.0);
    let mut removed=0usize;let mut fuse=false;
    let mut kept_uris=Vec::new();let mut drop_flags=Vec::new();
    let mut completed_ids=std::collections::HashSet::new();
    let mut auxiliary_scte=false;
    let mut range_start:Option<chrono::DateTime<chrono::FixedOffset>>=None;
    let mut retained:Vec<core_player::hls_cleaner::RetainedTimeRange>=Vec::new();
    let mut segment_count=0usize;
    for line in playlist.lines(){
        let t=line.trim();
        if t.is_empty(){continue;}
        if let Some(raw)=t.strip_prefix("#EXT-OATCLS-SCTE35:"){
            // Auxiliary opaque payload is not by itself an edit marker.
            if auxiliary_scte||opened.is_some()||pending.is_some()||!valid_auxiliary_scte_payload(raw){return None;}
            auxiliary_scte=true;continue;
        }
        if auxiliary_scte&&!t.starts_with("#EXT-X-CUE-OUT:"){return None;}
        if let Some(raw)=t.strip_prefix("#EXT-X-CUE-OUT:"){
            auxiliary_scte=false;
            if opened.is_some()||pending.is_some(){return None;}
            let declared=strict_marker_positive_duration(raw.trim()).or_else(||{
                let attrs=strict_hls_attrs(raw)?;
                if attrs.len()!=1{return None;}
                strict_marker_positive_duration(attrs.get("DURATION")?)
            })?;
            opened=Some(("cue".into(),declared,0.0,0));
            continue;
        }
        if t=="#EXT-X-CUE-OUT"{return None;}
        if t.starts_with("#EXT-X-CUE-IN:"){return None;}
        if t=="#EXT-X-CUE-IN"{
            if pending.is_some(){return None;}
            let (kind,declared,observed,count)=opened.take()?;
            if kind!="cue"||count==0||!strict_marker_duration_matches(declared,observed){return None;}
            if count>20||observed>45.0{fuse=true;}
            continue;
        }
        if let Some(raw)=t.strip_prefix("#EXT-X-CUE-OUT-CONT:"){
            if pending.is_some()||!opened.as_ref().is_some_and(|o|o.0=="cue"&&strict_cue_continuation(raw,o.1,o.2)){return None;}continue;
        }
        if let Some(raw)=t.strip_prefix("#EXT-X-DATERANGE:"){
            // DATERANGE with malformed quoted attributes is not trustworthy editing evidence.
            let attrs=strict_hls_attrs(raw)?;
            let is_out=attrs.contains_key("SCTE35-OUT");
            let is_in=attrs.contains_key("SCTE35-IN");
            if is_in||is_out{
                if is_in&&is_out||pending.is_some()||attrs.keys().any(|k|!matches!(k.as_str(),
                    "ID"|"SCTE35-IN"|"SCTE35-OUT"|"PLANNED-DURATION"|"DURATION"|"START-DATE"|"END-DATE"|"CLASS")){return None;}
                let start=match attrs.get("START-DATE"){Some(v)=>Some(chrono::DateTime::parse_from_rfc3339(v).ok()?),None=>None};
                let end=match attrs.get("END-DATE"){Some(v)=>Some(chrono::DateTime::parse_from_rfc3339(v).ok()?),None=>None};
                let id=attrs.get("ID")?;
                if id.len()>128||!id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'|b'.'|b':')){return None;}
                let kind=format!("range:{id}");
                if is_out{
                    if opened.is_some()||completed_ids.contains(id)||!attrs.get("SCTE35-OUT").is_some_and(|v|valid_auxiliary_scte_payload(v)){return None;}
                    let declared=strict_marker_positive_duration(attrs.get("PLANNED-DURATION").or_else(||attrs.get("DURATION"))?)?;
                    if let Some(actual)=attrs.get("DURATION"){if !strict_marker_duration_matches(declared,strict_marker_positive_duration(actual)?){return None;}}
                    if let Some(end)=end.as_ref(){if !start.as_ref().is_some_and(|st|strict_marker_duration_matches(declared,(end.timestamp_millis()-st.timestamp_millis()) as f64/1000.0)){return None;}}
                    range_start=start;
                    opened=Some((kind,declared,0.0,0));
                }else{
                    let (old,declared,observed,count)=opened.take()?;
                    if old!=kind||count==0||!strict_marker_duration_matches(declared,observed)||!attrs.get("SCTE35-IN").is_some_and(|v|valid_auxiliary_scte_payload(v))||!completed_ids.insert(id.clone()){return None;}
                    for field in ["DURATION","PLANNED-DURATION"]{
                        if let Some(d)=attrs.get(field){if !strict_marker_duration_matches(strict_marker_positive_duration(d)?,observed){return None;}}
                    }
                    let saved_start=range_start.take();
                    if start.as_ref().is_some_and(|v|saved_start.as_ref()!=Some(v)){return None;}
                    if let Some(end)=end.as_ref(){if !saved_start.as_ref().is_some_and(|st|strict_marker_duration_matches(observed,(end.timestamp_millis()-st.timestamp_millis()) as f64/1000.0)){return None;}}
                    if count>20||observed>45.0{fuse=true;}
                }
                continue;
            }
            // Chapter/events or vendor-specific timeline semantics are not ad markers.
            return None;
        }
        if let Some(rep)=t.strip_prefix("#EXTINF:"){
            if pending.is_some(){return None;}
            pending=Some(strict_marker_positive_duration(rep.split(',').next()?.trim())?);
            continue;
        }
        // Unknown stateful HLS directives are not editing-safe by inference.
        // Simple VOD may be playable unchanged even if a future extension appears.
        if t.starts_with("#EXT-X-") && !["#EXT-X-VERSION:","#EXT-X-TARGETDURATION:","#EXT-X-MEDIA-SEQUENCE:",
            "#EXT-X-PLAYLIST-TYPE:","#EXT-X-DISCONTINUITY","#EXT-X-PROGRAM-DATE-TIME:","#EXT-X-INDEPENDENT-SEGMENTS",
            "#EXT-X-ENDLIST","#EXT-X-KEY:METHOD=NONE"].iter().any(|p|if p.ends_with(':'){t.starts_with(p)}else{t==*p}){return None;}
        if t.starts_with('#'){continue;}
        let duration=pending.take()?;
        segment_count+=1;
        if segment_count>8192{return None;}
        drop_flags.push(opened.is_some());
        if let Some(marker)=opened.as_mut(){
            marker.2+=duration;marker.3+=1;removed+=1;skipped+=duration;
        }else{
            kept_uris.push(t.to_string());
            if let Some(last)=retained.last_mut().filter(|x|strict_hls_times_equal(x.original_end_sec,original)){
                last.original_end_sec+=duration;last.playback_end_sec+=duration;
            }else{
                retained.push(core_player::hls_cleaner::RetainedTimeRange{original_start_sec:original,original_end_sec:original+duration,playback_start_sec:playback,playback_end_sec:playback+duration});
            }
            playback+=duration;
        }
        original+=duration;
    }
    if auxiliary_scte||opened.is_some()||pending.is_some()||removed==0||kept_uris.is_empty()||original<60.0||!original.is_finite(){return None;}
    if skipped>original*0.12||skipped>180.0{fuse=true;}
    Some(StrictHlsAdPlan{kept_uris,drop_flags,retained,original_sec:original,playback_sec:playback,removed,skipped_sec:skipped,fuse})
}

/// Explicit deletion removes a section of the source's encoded timestamp clock.
/// A continuous MPEG-TS source can then have a PTS gap even though the declared
/// retained HLS times are contiguous. Signal only the proved internal splice
/// boundaries so a conforming player starts a new continuity sequence there.
fn signal_strict_hls_splices(playlist:&str, retained:&[core_player::hls_cleaner::RetainedTimeRange])->Option<String>{
    let targets:Vec<f64>=retained.iter().skip(1).map(|span|span.playback_start_sec).collect();
    if targets.is_empty(){return Some(playlist.to_string());}
    let mut out=String::with_capacity(playlist.len()+targets.len()*24);
    let(mut elapsed,mut target_idx)=(0.0_f64,0usize);
    let mut pending:Option<f64>=None;
    let mut have_discontinuity=false;
    for line in playlist.lines(){
        let t=line.trim();
        if t=="#EXT-X-DISCONTINUITY"{have_discontinuity=true;}
        if let Some(inf)=t.strip_prefix("#EXTINF:"){
            if pending.is_some(){return None;}
            let duration=strict_marker_positive_duration(inf.split(',').next()?.trim())?;
            if let Some(&target)=targets.get(target_idx){
                if strict_hls_times_equal(elapsed,target){
                    if !have_discontinuity {out.push_str("#EXT-X-DISCONTINUITY\n");}
                    target_idx+=1;
                }else if elapsed>target{return None;}
            }
            pending=Some(duration);
        }else if !t.is_empty()&&!t.starts_with('#'){
            elapsed+=pending.take()?;
            have_discontinuity=false;
        }
        out.push_str(line);out.push('\n');
    }
    if pending.is_some()||target_idx!=targets.len()||!retained.last().is_some_and(|last|strict_hls_times_equal(last.playback_end_sec,elapsed)){return None;}
    Some(out)
}

// Direct deterministic renderer for a verified marker plan. Unknown content or
// suspicious names/duration/PTS alone cannot remove anything. Preserve all
// retained segment declarations, URI text, dates and continuity tags. Refuse
// ambiguous global tags, and do not expose a removed URI via a retained alias.
fn render_strict_hls_markers(base:&Url,playlist:&str,plan:&StrictHlsAdPlan)->Option<String>{
    let mut out=String::with_capacity(playlist.len());
    let mut segment=Vec::new();let mut idx=0usize;let mut ended=false;
    let(mut kept_urls,mut removed_urls)=(std::collections::HashSet::new(),std::collections::HashSet::new());
    let mut seen_header=std::collections::HashSet::new();
    for line in playlist.lines(){
        let t=line.trim();
        if t.is_empty(){continue;}
        if t=="#EXT-X-ENDLIST"{
            if idx!=plan.drop_flags.len()||!segment.is_empty()||ended{return None;}
            out.push_str(line);out.push('\n');ended=true;continue;
        }
        if ended{return None;}
        if t=="#EXT-X-CUE-IN"||t.starts_with("#EXT-X-CUE-OUT:")||t.starts_with("#EXT-X-CUE-OUT-CONT:")||
            t.starts_with("#EXT-OATCLS-SCTE35:")||t.starts_with("#EXT-X-DATERANGE:"){continue;}
        if t=="#EXTM3U"||["#EXT-X-VERSION:","#EXT-X-TARGETDURATION:","#EXT-X-MEDIA-SEQUENCE:",
            "#EXT-X-PLAYLIST-TYPE:","#EXT-X-INDEPENDENT-SEGMENTS"].iter().any(|x|if x.ends_with(':'){t.starts_with(x)}else{t==*x}){
            if idx!=0||!segment.is_empty()||!seen_header.insert(t.split(':').next()?){return None;}
            if t.starts_with("#EXT-X-PLAYLIST-TYPE:")&&t!="#EXT-X-PLAYLIST-TYPE:VOD"{return None;}
            if t.starts_with("#EXT-X-MEDIA-SEQUENCE:")&&t.strip_prefix("#EXT-X-MEDIA-SEQUENCE:")?.parse::<u64>().is_err(){return None;}
            if t.starts_with("#EXT-X-VERSION:")&&t.strip_prefix("#EXT-X-VERSION:")?.parse::<u32>().ok().is_none_or(|n|n==0||n>12){return None;}
            if t.starts_with("#EXT-X-TARGETDURATION:")&&t.strip_prefix("#EXT-X-TARGETDURATION:")?.parse::<u32>().ok().is_none_or(|n|n==0||n>3600){return None;}
            out.push_str(line);out.push('\n');continue;
        }
        if t.starts_with('#'){
            if t.starts_with("#EXTINF:")||t=="#EXT-X-DISCONTINUITY"||t.starts_with("#EXT-X-PROGRAM-DATE-TIME:")||t=="#EXT-X-KEY:METHOD=NONE"{
                segment.push(line);
            }else if !t.starts_with("#EXT"){
                // Non-stateful comments on retained segments are retained verbatim.
                segment.push(line);
            }else{return None;}
            continue;
        }
        let drop=*plan.drop_flags.get(idx)?;idx+=1;
        let url=base.join(t).ok()?;
        if !matches!(url.scheme(),"http"|"https")||url.origin()!=base.origin()||
            !url.username().is_empty()||url.password().is_some()||url.fragment().is_some(){return None;}
        if drop{removed_urls.insert(url.to_string());}else{
            kept_urls.insert(url.to_string());
            for prefix in &segment{out.push_str(prefix);out.push('\n');}
            out.push_str(line);out.push('\n');
        }
        segment.clear();
    }
    if !ended||idx!=plan.drop_flags.len()||removed_urls.iter().any(|u|kept_urls.contains(u)){return None;}
    // Independently compare segment URI sequence before synthesizing exact PTS gap tags.
    let kept:Vec<&str>=out.lines().map(str::trim).filter(|x|!x.is_empty()&&!x.starts_with('#')).collect();
    kept.iter().copied().eq(plan.kept_uris.iter().map(String::as_str)).then_some(out)
}
fn clean_authorized_hls_markers(base:&Url,playlist:&str,allowed:bool)->core_player::hls_cleaner::HlsCleanReport{
    use core_player::hls_cleaner::{preserve_hls_manifest,HlsTimelineMap};
    let mut original=preserve_hls_manifest(playlist);
    if !allowed||original.stats.timeline.is_none(){return original;}
    let Some(plan)=strict_explicit_hls_ad_plan(playlist) else{
        original.stats.reasons.push("缺少完整、明确且一致的片段标记；保留原始清单".into());return original;
    };
    if plan.retained.len()>16{
        original.stats.reasons.push("显式区间数量超出完整时轴传输上限；保留原始清单".into());return original;
    }
    if plan.fuse{
        original.stats.circuit_broken=true;original.stats.safety_state="circuit_broken".into();
        original.stats.reasons.push("显式区间超出正片完整性保护范围；保留原始清单".into());return original;
    }
    let map=HlsTimelineMap{original_duration_sec:plan.original_sec,playback_duration_sec:plan.playback_sec,retained:plan.retained.clone()};
    let exact_map_fits_header=serde_json::to_string(&map).ok()
        .is_some_and(|encoded|encoded.len()<=4096&&header::HeaderValue::from_str(&encoded).is_ok());
    let candidate=render_strict_hls_markers(base,playlist,&plan)
        .and_then(|p|signal_strict_hls_splices(&p,&plan.retained));
    if exact_map_fits_header{
        if let Some(signaled)=candidate{
            original.cleaned_playlist=signaled;
            original.stats.removed_segments=plan.removed;
            original.stats.skipped_duration_sec=plan.skipped_sec;
            original.stats.timeline=Some(map);
            original.stats.safety_state="edited".into();
            original.stats.reasons.push("用户授权的完整配对显式片段标记；精确保留其余视频".into());
            return original;
        }
    }
    original.stats.reasons.push("原始片段、元数据或剪切时间轴存在不明确边界；保留原始清单".into());
    original
}

#[cfg(test)]
mod hls_authorized_timeline_bounds_tests {
    use super::*;
    #[test]
    fn strict_splice_adds_only_internal_proved_continuity_tags(){
        use core_player::hls_cleaner::RetainedTimeRange as Span;
        let spans=vec![
            Span{original_start_sec:0.0,original_end_sec:4.0,playback_start_sec:0.0,playback_end_sec:4.0},
            Span{original_start_sec:8.0,original_end_sec:12.0,playback_start_sec:4.0,playback_end_sec:8.0},
            Span{original_start_sec:16.0,original_end_sec:20.0,playback_start_sec:8.0,playback_end_sec:12.0},
        ];
        let p="#EXTM3U\n#EXTINF:4.000,\na.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4.000,\nb.ts\n#EXTINF:4.000,\nc.ts\n#EXT-X-ENDLIST\n";
        let q=signal_strict_hls_splices(p,&spans).expect("two exact internal boundaries");
        assert_eq!(q.lines().filter(|x|*x=="#EXT-X-DISCONTINUITY").count(),2);
        assert!(q.contains("a.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4.000,\nb.ts"));
        assert!(q.contains("b.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4.000,\nc.ts"));
        assert!(signal_strict_hls_splices(&p.replace("#EXTINF:4.000,\nc.ts","#EXTINF:3.000,\nc.ts"),&spans).is_none());
        assert!(signal_strict_hls_splices(p,&[Span{original_start_sec:0.0,original_end_sec:12.0,playback_start_sec:0.0,playback_end_sec:12.0},Span{original_start_sec:16.0,original_end_sec:20.0,playback_start_sec:11.0,playback_end_sec:15.0}]).is_none());
    }

    fn fixture(markers:usize)->String{
        let mut m=String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n");
        for i in 0..200{
            let marked=(0..markers).any(|j| i==4+8*j);
            if marked{m.push_str("#EXT-X-CUE-OUT:4\n");}
            m.push_str(&format!("#EXTINF:4.000,\nsegment-{i:03}.ts\n"));
            if marked{m.push_str("#EXT-X-CUE-IN\n");}
        }
        m.push_str("#EXT-X-ENDLIST\n");m
    }
    #[test]
    fn excessive_retained_ranges_never_modify_manifest(){
        let base=Url::parse("http://127.0.0.1:1/owned/fixture.m3u8").unwrap();
        let input=fixture(16);
        let plan=strict_explicit_hls_ad_plan(&input).expect("valid explicit intervals");
        assert_eq!(plan.retained.len(),17);assert!(!plan.fuse);
        let report=clean_authorized_hls_markers(&base,&input,true);
        assert_eq!(report.cleaned_playlist,input);assert_eq!(report.stats.removed_segments,0);
        assert_eq!(report.stats.timeline.unwrap().retained.len(),1);
    }
    #[test]
    fn admitted_edit_retains_complete_serialized_map_and_default_is_raw(){
        let base=Url::parse("http://127.0.0.1:1/owned/fixture.m3u8").unwrap();
        let input=fixture(2);
        let raw=clean_authorized_hls_markers(&base,&input,false);
        assert_eq!(raw.cleaned_playlist,input);assert_eq!(raw.stats.removed_segments,0);
        let report=clean_authorized_hls_markers(&base,&input,true);
        assert_eq!(report.stats.removed_segments,2);
        let map=report.stats.timeline.unwrap();assert_eq!(map.retained.len(),3);
        let encoded=serde_json::to_string(&map).unwrap();
        assert!(encoded.len()<=4096&&header::HeaderValue::from_str(&encoded).is_ok());
        assert_eq!(map.original_duration_sec,800.0);assert_eq!(map.playback_duration_sec,792.0);
    }
    #[test]
    fn explicit_pair_removes_only_pair_even_with_unmarked_suspicious_short_block(){
        let base=Url::parse("http://127.0.0.1:1/owned/main.m3u8").unwrap();
        let p=fixture(1).replace("#EXTINF:4.000,\nsegment-010.ts\n",
            "#EXT-X-DISCONTINUITY\n#EXT-X-PROGRAM-DATE-TIME:2026-12-29T00:00:40Z\n#EXTINF:4.000,OWNED chapter title\nprogram-ad-looking-logo.ts\n#EXT-X-DISCONTINUITY\n");
        let edited=clean_authorized_hls_markers(&base,&p,true);
        assert_eq!(edited.stats.removed_segments,1);
        assert_eq!(edited.stats.skipped_duration_sec,4.0);
        assert!(edited.cleaned_playlist.contains("#EXT-X-PROGRAM-DATE-TIME:2026-12-29T00:00:40Z\n#EXTINF:4.000,OWNED chapter title\nprogram-ad-looking-logo.ts"));
        assert!(!edited.cleaned_playlist.contains("segment-004.ts"));
        assert!(!edited.cleaned_playlist.contains("#EXT-X-CUE-OUT"));
        let unmarked=p.replace("#EXT-X-CUE-OUT:4\n","").replace("#EXT-X-CUE-IN\n","");
        assert_eq!(clean_authorized_hls_markers(&base,&unmarked,true).cleaned_playlist,unmarked);
        assert_eq!(clean_authorized_hls_markers(&base,&p,false).cleaned_playlist,p);
    }
    #[test]
    fn malicious_ambiguous_and_revoked_intervals_return_original_bytes(){
        let base=Url::parse("http://127.0.0.1:1/owned/main.m3u8").unwrap();
        let p=fixture(1);
        for bad in [
            p.replace("#EXT-X-CUE-IN\n","#EXT-X-CUE-IN:unrecognized\n"),
            p.replace("#EXT-X-CUE-OUT:4\n","#EXT-X-CUE-OUT:4.2\n"),
            p.replace("#EXTINF:4.000,\nsegment-004.ts","#EXT-X-CUE-OUT-CONT:ElapsedTime=9,Duration=4,SCTE35=abcd\n#EXTINF:4.000,\nsegment-004.ts"),
            p.replace("segment-004.ts","./segment-008.ts"),
            p.replace("segment-004.ts","http://127.0.0.1:2/owned/segment-004.ts"),
            p.replace("#EXTINF:4.000,\nsegment-004.ts","#EXT-X-DATERANGE:ID=\"chapter\"\n#EXTINF:4.000,\nsegment-004.ts"),
            p.replace("#EXT-X-VERSION:3\n","#EXT-X-VERSION:3\n#EXT-X-MEDIA-SEQUENCE:1\n"),
            p.replace("#EXT-X-PLAYLIST-TYPE:VOD","#EXT-X-PLAYLIST-TYPE:EVENT"),
            p.replace("#EXT-X-CUE-OUT:4\n","#EXT-OATCLS-SCTE35:opaque\n#EXT-X-DISCONTINUITY\n#EXT-X-CUE-OUT:4\n"),
        ]{
            let report=clean_authorized_hls_markers(&base,&bad,true);
            assert_eq!(report.cleaned_playlist,bad,"ambiguous input edited");assert_eq!(report.stats.removed_segments,0);
        }
    }
    #[test]
    fn well_formed_continuation_and_scte_date_pair_only(){
        let base=Url::parse("http://127.0.0.1:1/owned/main.m3u8").unwrap();
        let p=fixture(1);
        let cue=p.replace("#EXTINF:4.000,\nsegment-004.ts","#EXT-X-CUE-OUT-CONT:ElapsedTime=0,Duration=4,SCTE35=abcd\n#EXTINF:4.000,\nsegment-004.ts");
        assert_eq!(clean_authorized_hls_markers(&base,&cue,true).stats.removed_segments,1);
        for bad in [" ElapsedTime=oops,ElapsedTime=0,Duration=4","ElapsedTime=0, Duration=oops,Duration=4",
            "ElapsedTime=0, ELAPSEDTIME=0,Duration=4","ElapsedTime=0,Duration=4, SCTE35=abcd,SCTE35=abcd"] {
            let ambiguous=cue.replace("ElapsedTime=0,Duration=4,SCTE35=abcd",bad);
            assert_eq!(clean_authorized_hls_markers(&base,&ambiguous,true).cleaned_playlist,ambiguous);
        }
        let dated=p.replace("#EXT-X-CUE-OUT:4","#EXT-X-DATERANGE:ID=\"own-break\",START-DATE=\"2026-12-29T00:00:16Z\",PLANNED-DURATION=4,SCTE35-OUT=0xFC30")
          .replace("#EXT-X-CUE-IN","#EXT-X-DATERANGE:ID=\"own-break\",START-DATE=\"2026-12-29T00:00:16Z\",END-DATE=\"2026-12-29T00:00:20Z\",DURATION=4,SCTE35-IN=0xFC30");
        assert_eq!(clean_authorized_hls_markers(&base,&dated,true).stats.removed_segments,1);
        let wrong=dated.replace("00:00:20Z","00:00:30Z");
        assert_eq!(clean_authorized_hls_markers(&base,&wrong,true).cleaned_playlist,wrong);
        let dup=dated.replace("#EXTINF:4.000,\nsegment-012.ts", "#EXT-X-DATERANGE:ID=\"own-break\",PLANNED-DURATION=4,SCTE35-OUT=0xFC30\n#EXTINF:4.000,\nsegment-012.ts\n#EXT-X-DATERANGE:ID=\"own-break\",DURATION=4,SCTE35-IN=0xFC30");
        assert_eq!(clean_authorized_hls_markers(&base,&dup,true).cleaned_playlist,dup);
    }

}

fn hls_child_proxy_url(token:&str,target:&ProxiedTarget,abs:&Url)->String{
    if target.mount_grant.is_some(){
        use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(token.as_bytes());h.update(abs.as_str().as_bytes());let key=hex::encode(h.finalize());
        let Ok(mut map)=target.mount_hls_children.write()else{return format!("/api/media/{token}?sub=blocked")};
        if map.len()>=8192&&!map.contains_key(&key){return format!("/api/media/{token}?sub=blocked")}
        map.insert(key.clone(),abs.to_string());return format!("/api/media/{token}?sub={key}");
    }
    let enc:String=url::form_urlencoded::byte_serialize(abs.as_str().as_bytes()).collect();format!("/api/media/{token}?sub={enc}")
}
fn rewrite_auth_m3u8_for_media_token(token:&str,target:&ProxiedTarget,base:&Url,playlist:&str)->String{
    let mut out = String::with_capacity(playlist.len() + 512);
    for line in playlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(pos) = trimmed.find("URI=\"") {
                let start = pos + 5;
                if let Some(end_rel) = trimmed[start..].find('"') {
                    let raw_uri = &trimmed[start..start + end_rel];
                    let proxied=base.join(raw_uri).ok().filter(|abs|allow_hls_child(target,abs)).map(|abs|{
                        hls_child_proxy_url(token,target,&abs)
                    }).unwrap_or_else(||format!("/api/media/{token}?sub=blocked"));
                    out.push_str(&trimmed[..start]);
                    out.push_str(&proxied);
                    out.push_str(&trimmed[start + end_rel..]);
                    out.push('\n');
                    continue;
                }
            }
            out.push_str(line);
            out.push('\n');
        } else if let Ok(abs) = base.join(trimmed) {
            let permitted=allow_hls_child(target,&abs);
            if permitted{out.push_str(&hls_child_proxy_url(token,target,&abs));out.push('\n');}
            else{out.push_str(&format!("/api/media/{token}?sub=blocked\n"));}
        } else {
            out.push_str(&format!("/api/media/{token}?sub=blocked\n"));
        }
    }
    out
}

#[derive(Deserialize)]
struct MediaRemuxQuery {
    #[serde(default)]
    start: f64,
    #[serde(default)]
    timeline_only: bool,
    #[serde(default)]
    audio_idx: Option<usize>,
}

#[derive(Deserialize)]
struct MediaTranscodeQuery {
    #[serde(default)]
    start: f64,
    #[serde(default = "default_transcode_max_h")]
    max_h: u32,
    #[serde(default)]
    audio_idx: Option<usize>,
}

#[derive(Clone, Copy)]
struct RemuxTimeline {
    origin_sec: f64,
    duration_sec: Option<f64>,
}

fn ffmpeg_registered_input(state:&AppState,token:&str,mut target:ProxiedTarget)->ProxiedTarget{
    if target.url_or_path.starts_with("http://")||target.url_or_path.starts_with("https://"){
        target.url_or_path=format!("http://127.0.0.1:{}/api/media/{}",state.server_port,token);
        target.headers.clear();
    }
    target
}
fn probe_remux_timeline(ffprobe: &std::path::Path, target: &ProxiedTarget, start: f64) -> Result<RemuxTimeline, String> {
    use std::io::Read;
    let mut cmd = pack_runtime_trust::verified_tool_command(ffprobe)?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["-v", "error", "-select_streams", "v:0", "-show_packets", "-show_entries",
        "packet=pts_time,dts_time,flags:format=start_time,duration",
        "-read_intervals", &format!("{start:.3}%+#1"), "-of", "json"]);
    if !target.headers.is_empty() && (target.url_or_path.starts_with("https://") || target.url_or_path.starts_with("http://")) {
        let headers: String = target.headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        cmd.args(["-headers", &headers]);
    }
    cmd.arg(&target.url_or_path).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => { let _ = child.kill(); let _ = child.wait(); return Err("ffprobe timeline timeout".into()); }
        }
    };
    if !status.success() { return Err("ffprobe could not verify source timeline".into()); }
    let mut bytes = Vec::new();
    child.stdout.take().ok_or("missing ffprobe output")?.take(65536)
        .read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let info: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid ffprobe timeline JSON")?;
    let number = |value: &Value| value.as_str().and_then(|s| s.parse::<f64>().ok()).filter(|n| n.is_finite());
    let start_time = number(&info["format"]["start_time"]).ok_or("unknown source start time")?;
    if start_time.abs() > 0.10 { return Err("nonzero source origin requires a more specific seek adapter".into()); }
    let pkt = &info["packets"][0];
    if !pkt["flags"].as_str().is_some_and(|flags| flags.contains('K')) {
        return Err("source seek did not resolve to a random access point".into());
    }
    let dts = number(&pkt["dts_time"]).ok_or("keyframe DTS unavailable")? - start_time;
    if dts > start + 0.1 { return Err("source seek resolved after requested media position".into()); }
    Ok(RemuxTimeline {
        origin_sec: dts,
        duration_sec: number(&info["format"]["duration"]).filter(|n| *n > 0.0),
    })
}

fn find_verified_ffprobe_exe(state:&AppState)->Option<PathBuf>{
    // PATH presence is not provenance. A trusted OS package integration can
    // be added explicitly; no implicit legacy/external executable fallback.
    state.packs.find_ffprobe_exe()
}

fn default_transcode_max_h() -> u32 {
    1080
}

fn ffmpeg_hw_encoder_cache()->&'static std::sync::Mutex<Option<(std::path::PathBuf,Vec<String>)>>{
    static CACHE:std::sync::OnceLock<std::sync::Mutex<Option<(std::path::PathBuf,Vec<String>)>>>=std::sync::OnceLock::new();
    CACHE.get_or_init(||std::sync::Mutex::new(None))
}
fn cached_ffmpeg_hw_encoders(path:&std::path::Path)->Option<Vec<String>>{
    ffmpeg_hw_encoder_cache().lock().ok()?.as_ref()
        .filter(|(p,_)|p==path).map(|(_,enc)|enc.clone())
}
fn detect_ffmpeg_hw_encoders(ffmpeg_exe: &std::path::Path) -> Vec<String> {
    // Only called by real execution paths after integrity-checked executable lookup.
    if let Some(cached)=cached_ffmpeg_hw_encoders(ffmpeg_exe){return cached;}
    let Ok(mut cmd)=pack_runtime_trust::verified_tool_command(ffmpeg_exe)else{return Vec::new();};
    #[cfg(target_os="windows")] {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out)=cmd.args(["-hide_banner","-encoders"]).output()else{return Vec::new();};
    if !out.status.success(){return Vec::new();}
    let txt=String::from_utf8_lossy(&out.stdout);
    let found:Vec<String>=["h264_nvenc","h264_amf","h264_qsv"].into_iter().filter(|enc|txt.contains(enc)).map(str::to_string).collect();
    if let Ok(mut cache)=ffmpeg_hw_encoder_cache().lock(){*cache=Some((ffmpeg_exe.to_path_buf(),found.clone()));}
    found
}

fn find_ffmpeg_exe(state:&AppState)->Option<PathBuf>{
    state.packs.find_ffmpeg_exe()
}

// Cancellation-aware pipe pump. The child is never left running just because
// stdout is blocked waiting for the next network packet.
fn pipe_child_stdout(
    mut child: std::process::Child,
    mut stdout: std::process::ChildStdout,
    tx: &tokio::sync::mpsc::Sender<Result<Vec<u8>, std::io::Error>>,
) {
    use std::io::Read;
    let (reader_tx, reader_rx) = std::sync::mpsc::sync_channel(2);
    let reader = std::thread::spawn(move || {
        loop {
            let mut buf = vec![0u8; 64 * 1024];
            match stdout.read(&mut buf) {
                Ok(0) => { let _ = reader_tx.send(Ok(None)); break; }
                Ok(n) => { buf.truncate(n); if reader_tx.send(Ok(Some(buf))).is_err() { break; } }
                Err(e) => { let _ = reader_tx.send(Err(e)); break; }
            }
        }
    });
    let mut last_progress = Instant::now();
    let mut clean_eof = false;
    while !tx.is_closed() {
        match reader_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(Some(bytes))) => {
                last_progress = Instant::now();
                if tx.blocking_send(Ok(bytes)).is_err() { break; }
            }
            Ok(Ok(None)) => { clean_eof = true; break; }
            Ok(Err(err)) => { let _ = tx.blocking_send(Err(err)); break; }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if last_progress.elapsed() < Duration::from_secs(25) => {}
            Err(_) => {
                let _ = tx.blocking_send(Err(std::io::Error::other("FFmpeg media pipe timed out or disconnected")));
                break;
            }
        }
    }
    // Release any blocked producer before killing the process (which closes stdout).
    drop(reader_rx);
    if clean_eof {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() { let _ = tx.blocking_send(Err(std::io::Error::other("FFmpeg exited unsuccessfully"))); }
                    break;
                }
                Ok(None) if Instant::now() < deadline && !tx.is_closed() => std::thread::sleep(Duration::from_millis(20)),
                _ => { let _ = child.kill(); let _ = child.wait(); break; }
            }
        }
    } else { let _ = child.kill(); let _ = child.wait(); }
    let _ = reader.join();
}

fn complete_first_media_fragment(bytes: &[u8]) -> bool {
    let mut offset = 0usize;
    let mut saw_moof = false;
    while bytes.len().saturating_sub(offset) >= 8 {
        let size32 = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as u64;
        let kind = &bytes[offset + 4..offset + 8];
        let (size, header) = if size32 == 1 {
            if bytes.len().saturating_sub(offset) < 16 { return false; }
            (u64::from_be_bytes(bytes[offset + 8..offset + 16].try_into().unwrap()), 16)
        } else { (size32, 8) };
        if size < header || size > usize::MAX as u64 { return false; }
        let Some(end) = offset.checked_add(size as usize) else { return false; };
        if end > bytes.len() { return false; }
        if kind == b"moof" { saw_moof = true; }
        else if kind == b"mdat" && saw_moof { return true; }
        offset = end;
    }
    false
}
fn prime_media_fragment(mut stdout: std::process::ChildStdout) -> (std::process::ChildStdout, Vec<u8>, std::io::Result<usize>) {
    use std::io::Read;
    const LIMIT: usize = 32 * 1024 * 1024;
    let mut prefix = Vec::new();
    let mut scratch = vec![0u8; 64 * 1024];
    let result = loop {
        if prefix.len() >= LIMIT { break Err(std::io::Error::other("initial fragment exceeds byte budget")); }
        match stdout.read(&mut scratch) {
            Ok(0) => break Err(std::io::Error::other("FFmpeg exited before first complete fragment")),
            Ok(n) => {
                prefix.extend_from_slice(&scratch[..n]);
                if prefix.len() <= LIMIT && complete_first_media_fragment(&prefix) { break Ok(prefix.len()); }
            }
            Err(err) => break Err(err),
        }
    };
    (stdout, prefix, result)
}
fn media_process_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(2)))
}

fn build_transcode_command(
    ffmpeg_exe: &std::path::Path,
    target: &ProxiedTarget,
    start: f64,
    max_h: u32,
    audio_map: &str,
    hw_encoder: Option<&str>,
) -> Result<std::process::Command,String> {
    let mut cmd = pack_runtime_trust::verified_tool_command(ffmpeg_exe)?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if !target.headers.is_empty()
        && (target.url_or_path.starts_with("http://") || target.url_or_path.starts_with("https://"))
    {
        let mut hdr = String::new();
        for (k, v) in &target.headers {
            hdr.push_str(k);
            hdr.push_str(": ");
            hdr.push_str(v);
            hdr.push_str("\r\n");
        }
        cmd.args(["-headers", &hdr]);
    }
    if start.is_finite() && start > 1.0 {
        cmd.args(["-ss", &format!("{start:.1}")]);
    }
    let scale_vf = format!("scale=-2:'min(ih,{max_h})',format=yuv420p");
    cmd.args([
        "-i",
        &target.url_or_path,
        "-map",
        "0:v:0",
        "-map",
        audio_map,
        "-vf",
        &scale_vf,
    ]);
    match hw_encoder {
        Some("h264_nvenc") => {
            cmd.args(["-c:v", "h264_nvenc", "-preset", "p4", "-cq", "22", "-g", "48"]);
        }
        Some("h264_amf") => {
            cmd.args([
                "-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "22", "-qp_p",
                "22", "-g", "48",
            ]);
        }
        Some("h264_qsv") => {
            cmd.args([
                "-c:v",
                "h264_qsv",
                "-preset",
                "veryfast",
                "-global_quality",
                "22",
                "-g",
                "48",
            ]);
        }
        _ => {
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-tune",
                "zerolatency",
                "-crf",
                "21",
                "-g",
                "48",
            ]);
        }
    }
    cmd.args([
        "-c:a",
        "aac",
        "-b:a",
        "192k",
        "-ac",
        "2",
        "-movflags",
        "frag_keyframe+empty_moov+default_base_moof",
        "-f",
        "mp4",
        "pipe:1",
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    Ok(cmd)
}

/// Lightweight live container remux (video `-c:v copy` lossless passthrough + audio `-c:a aac`)
/// so Web/Mobile browsers can play MKV/DDP/DTS 4K streams with zero video transcoding overhead.
async fn api_media_remux(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<MediaRemuxQuery>,
) -> Response {
    if !q.start.is_finite() || q.start < 0.0 {return StatusCode::BAD_REQUEST.into_response();}
    let target=state.media_tokens.read().ok().and_then(|m|m.get(&token).cloned());
    let Some(target)=target else{return StatusCode::NOT_FOUND.into_response();};
    if !media_token_authority_current(&state,&target).await{return StatusCode::FORBIDDEN.into_response();}
    let target=ffmpeg_registered_input(&state,&token,target);
    let permit=match media_process_slots().clone().try_acquire_owned(){Ok(p)=>p,Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"ok":false,"error":"本机媒体处理并发预算已满，请稍后重试"}))).into_response()};
    let need_ffprobe=q.start>0.0||q.timeline_only;let need_ffmpeg=!q.timeline_only;
    let generation=state.packs.ffmpeg_probe_generation();
    let packs=state.packs.clone();
    // Timeline-only never needs FFmpeg. A real remux hashes each required execution closure once in this operation, off the async executor.
    let task=tokio::task::spawn_blocking(move||{let checked=packs.verified_remux_tools(need_ffmpeg,need_ffprobe);(permit,checked)}).await;
    let Ok((permit,Some((ffmpeg,ffprobe))))=task else{return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"ok":false,"error":"缺少当前可信 FFmpeg/ffprobe，无法验证媒体处理"}))).into_response();};
    if generation.is_none()||state.packs.ffmpeg_probe_generation()!=generation||!current_track_token(&state,&token).await{return StatusCode::FORBIDDEN.into_response();}
    let (timeline,permit)=if let Some(ffprobe)=ffprobe{
        let probe_target=target.clone();let start=q.start;
        match tokio::task::spawn_blocking(move||{let result=probe_remux_timeline(&ffprobe,&probe_target,start);(permit,result)}).await{
            Ok((permit,Ok(info)))=>(info,permit),
            _=>return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"ok":false,"error":"无法验证媒体实际转封装时间轴"}))).into_response(),
        }
    }else{(RemuxTimeline{origin_sec:0.0,duration_sec:None},permit)};
    if state.packs.ffmpeg_probe_generation()!=generation||!current_track_token(&state,&token).await{return StatusCode::FORBIDDEN.into_response();}
    if q.timeline_only{return Json(json!({"ok":true,"origin_sec":timeline.origin_sec,"duration_sec":timeline.duration_sec})).into_response();}
    let Some(ffmpeg_exe)=ffmpeg else{return StatusCode::SERVICE_UNAVAILABLE.into_response();};
    let mut cmd=match pack_runtime_trust::verified_tool_command(&ffmpeg_exe){
        Ok(cmd)=>cmd,
        Err(e)=>return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"ok":false,"error":e}))).into_response(),
    };
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if !target.headers.is_empty()
        && (target.url_or_path.starts_with("http://") || target.url_or_path.starts_with("https://"))
    {
        let mut hdr = String::new();
        for (k, v) in &target.headers {
            hdr.push_str(k);
            hdr.push_str(": ");
            hdr.push_str(v);
            hdr.push_str("\r\n");
        }
        cmd.args(["-headers", &hdr]);
    }
    if q.start > 0.0 {
        cmd.args(["-ss", &format!("{:.3}", q.start)]);
    }
    let audio_map = match q.audio_idx {
        Some(idx) => format!("0:{idx}?"),
        None => "0:a:0?".to_string(),
    };
    cmd.args([
        "-i",
        &target.url_or_path,
        "-map",
        "0:v:0",
        "-map",
        &audio_map,
        "-copyts", "-start_at_zero", "-avoid_negative_ts", "disabled",
        "-c:v",
        "copy",
        "-c:a",
        "aac",
        "-b:a",
        "192k",
        "-ac",
        "2",
        "-movflags",
        "frag_keyframe+empty_moov+default_base_moof",
        "-f",
        "mp4",
        "pipe:1",
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "ok": false, "error": format!("启动 ffmpeg 轻量转封装失败: {e}") })),
            )
                .into_response();
        }
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(16);
    std::thread::spawn(move || {
        let _permit = permit;
        pipe_child_stdout(child, stdout, &tx);
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    });

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header("X-Biro-Timeline-Origin-Sec", format!("{:.6}", timeline.origin_sec))
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(duration) = timeline.duration_sec {
        response = response.header("X-Biro-Timeline-Duration-Sec", format!("{duration:.6}"));
    }
    response.body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Universal live GPU hardware / software transcode fallback (`H.264 8-bit yuv420p + AAC` fragmented MP4)
/// trying detected GPU encoder (`h264_nvenc` / `h264_amf` / `h264_qsv`) first and transparently falling
/// back to `libx264` inside the same HTTP stream if hardware encoding fails to emit initial bytes.
async fn api_media_transcode(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<MediaTranscodeQuery>,
) -> Response {
    let Some(ffmpeg_exe) = find_ffmpeg_exe(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ok": false, "error": "本机未检测到 ffmpeg，无法启用全能软解转码" })),
        )
            .into_response();
    };
    let target = state
        .media_tokens
        .read()
        .ok()
        .and_then(|m| m.get(&token).cloned());
    let Some(target) = target else {
        return StatusCode::NOT_FOUND.into_response();
    };
    target.touch();
    let target=ffmpeg_registered_input(&state,&token,target);
    let permit = match media_process_slots().clone().try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok":false,"error":"本机媒体处理并发预算已满，请稍后重试"}))).into_response(),
    };

    let max_h = q.max_h.clamp(720, 2160);
    let start_sec = q.start;
    let audio_map = match q.audio_idx {
        Some(idx) => format!("0:{idx}?"),
        None => "0:a:0?".to_string(),
    };

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(16);
    std::thread::spawn(move || {
        let _permit = permit;
        let hw_enc = detect_ffmpeg_hw_encoders(&ffmpeg_exe).into_iter().next();
        let mut hw_streamed = false;

        if let Some(enc) = hw_enc {
            let hw_child=build_transcode_command(
                &ffmpeg_exe,&target,start_sec,max_h,&audio_map,Some(&enc),
            ).and_then(|mut cmd|cmd.spawn().map_err(|e|format!("FFmpeg硬件转码启动失败（系统错误 {:?}）",e.raw_os_error())));
            if let Ok(mut hw_child) = hw_child {
                if let Some(hw_stdout) = hw_child.stdout.take() {
                    let (first_tx, first_rx) = std::sync::mpsc::sync_channel(1);
                    std::thread::spawn(move || {
                        let _ = first_tx.send(prime_media_fragment(hw_stdout));
                    });
                    // A header-only response is not successful decoding/encoding.
                    // Only a complete moof+mdat may commit the hardware stream.
                    match first_rx.recv_timeout(Duration::from_secs(10)) {
                        Ok((hw_stdout, buf, Ok(n))) if n > 0 => {
                            hw_streamed = true;
                            if tx.blocking_send(Ok(buf[..n].to_vec())).is_ok() {
                                pipe_child_stdout(hw_child, hw_stdout, &tx);
                            } else {
                                let _ = hw_child.kill();
                                let _ = hw_child.wait();
                            }
                        }
                        _ => {
                            let _ = hw_child.kill();
                            let _ = hw_child.wait();
                        }
                    }
                } else {
                    let _ = hw_child.kill();
                    let _ = hw_child.wait();
                }
            }
        }

        if !hw_streamed && !tx.is_closed() {
            let sw_child=build_transcode_command(
                &ffmpeg_exe,&target,start_sec,max_h,&audio_map,None,
            ).and_then(|mut cmd|cmd.spawn().map_err(|e|format!("FFmpeg软件转码启动失败（系统错误 {:?}）",e.raw_os_error())));
            match sw_child {
                Ok(mut sw_child) => {
                    if let Some(sw_stdout) = sw_child.stdout.take() {
                        pipe_child_stdout(sw_child, sw_stdout, &tx);
                    } else {
                        let _ = sw_child.kill();
                        let _ = sw_child.wait();
                    }
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(std::io::Error::other(e)));
                }
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Deserialize,Default)]
struct TrackProbeQuery { async_probe:Option<String>, client_id:Option<String> }
#[derive(Deserialize)]
struct TrackProbeCancel {probe_id:Option<String>,client_id:String}
async fn current_track_token(state:&AppState,token:&str)->bool{
    if token.len()!=64||!token.bytes().all(|b|b.is_ascii_hexdigit()){return false;}
    let t=state.media_tokens.read().ok().and_then(|m|m.get(token).cloned());
    match t{Some(t)=>media_token_authority_current(state,&t).await,None=>false}
}
fn track_proxy_url(state:&AppState,token:&str)->String{format!("http://127.0.0.1:{}/api/media/{}",state.server_port,token)}
async fn probe_context_current(state:&AppState,token:&str,generation:&str)->bool{
    state.packs.ffmpeg_probe_generation().as_deref()==Some(generation)&&current_track_token(state,token).await
}
fn start_track_probe(state:AppState,token:String,generation:String,work:track_probe_jobs::Work){
    use std::sync::atomic::Ordering;
    tokio::spawn(async move {
        let id=work.id.clone();let cancel=work.cancel.clone();
        let active=|c:&std::sync::atomic::AtomicBool|!c.load(Ordering::Relaxed);
        if !active(&cancel)||!probe_context_current(&state,&token,&generation).await{state.track_probes.invalidate(&token,Some(&id));return;}
        let verify=state.clone();let verified=tokio::task::spawn_blocking(move||find_ffmpeg_exe(&verify)).await;
        if !active(&cancel)||!probe_context_current(&state,&token,&generation).await{state.track_probes.invalidate(&token,Some(&id));return;}
        let tool=match verified{Ok(Some(tool))=>tool,Ok(None)=>{state.track_probes.unavailable(&token,&id);return;},Err(_)=>{state.track_probes.failed(&token,&id,"tool_verification_failed");return;}};
        if !state.track_probes.probing(&token,&id){return;}
        let input=track_proxy_url(&state,&token);let probe_cancel=cancel.clone();let probe_spawns=work.spawns.clone();
        let result=tokio::task::spawn_blocking(move||subtitles::probe_media_tracks_checked(&tool,&input,&[],Some(&probe_cancel),Some(&probe_spawns))).await;
        if !active(&cancel)||!probe_context_current(&state,&token,&generation).await{state.track_probes.invalidate(&token,Some(&id));return;}
        match result{Ok(Ok(p))=>state.track_probes.ready(&token,&id,p),_=>state.track_probes.failed(&token,&id,"media_probe_failed")};
        // work retains the slot across even an uncancellable tool hash until it finishes.
        drop(work);
    });
}
struct TrackSubscription {registry:track_probe_jobs::TrackProbeRegistry,token:String,client:String,id:Option<String>}
impl Drop for TrackSubscription{fn drop(&mut self){if let Some(id)=self.id.as_deref(){self.registry.release(&self.token,id,&self.client);}}}
async fn api_media_tracks(State(state):State<AppState>,Path(token):Path<String>,Query(query):Query<TrackProbeQuery>)->Json<Value>{
    let immediate=query.async_probe.as_deref()==Some("1")||query.async_probe.as_deref()==Some("true");
    let client=if immediate{match query.client_id{Some(c) if track_probe_jobs::valid_client_id(&c)=>c,_=>return Json(json!({"ok":false,"error_code":"invalid_client_id","audio_tracks":[],"subtitle_tracks":[]}))}}else{uuid::Uuid::new_v4().simple().to_string()};
    let started=Instant::now();
    let mut subscription=TrackSubscription{registry:state.track_probes.clone(),token:token.clone(),client:client.clone(),id:None};
    loop{
        if !current_track_token(&state,&token).await{state.track_probes.invalidate(&token,None);return Json(json!({"ok":false,"state":"failed","error_code":"media_not_authorized","audio_tracks":[],"subtitle_tracks":[]}));}
        let Some(generation)=state.packs.ffmpeg_probe_generation()else{state.track_probes.invalidate(&token,None);return Json(track_probe_jobs::basic_response("unavailable",Some("ffmpeg_unavailable")))};
        let (reply,worker)=state.track_probes.subscribe(&token,&generation,&client);
        subscription.id=reply.get("probe_id").and_then(Value::as_str).map(str::to_owned);
        if let Some(work)=worker{start_track_probe(state.clone(),token.clone(),generation.clone(),work);}
        if immediate{
            // Explicit async subscription lives across HTTP polls until cancellation or completion.
            subscription.id=None;return Json(reply);
        }
        if !matches!(reply.get("state").and_then(Value::as_str),Some("verifying"|"probing"|"busy")){return Json(reply);}
        if started.elapsed()>=Duration::from_secs(80){return Json(track_probe_jobs::basic_response("failed",Some("probe_timeout")));}
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
async fn api_media_tracks_cancel(State(state):State<AppState>,Path(token):Path<String>,Json(req):Json<TrackProbeCancel>)->Json<Value>{
    if !track_probe_jobs::valid_client_id(&req.client_id)||req.probe_id.as_deref().is_some_and(|id|!track_probe_jobs::valid_client_id(id))||!current_track_token(&state,&token).await{return Json(json!({"ok":false,"error_code":"media_not_authorized"}));}
    Json(json!({"ok":true,"released":state.track_probes.cancel_client(&token,req.probe_id.as_deref(),&req.client_id)}))
}
struct CancelSubtitleTool(Arc<std::sync::atomic::AtomicBool>);
impl Drop for CancelSubtitleTool{fn drop(&mut self){self.0.store(true,std::sync::atomic::Ordering::Relaxed);}}
async fn api_media_extract_subtitle(State(state):State<AppState>,Path((token,idx)):Path<(String,usize)>)->Response{
    use std::sync::atomic::{AtomicBool,Ordering};
    if idx>65535||!current_track_token(&state,&token).await{return StatusCode::FORBIDDEN.into_response();}
    let Some(generation)=state.packs.ffmpeg_probe_generation()else{return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"ok":false,"error":"ffmpeg_unavailable"}))).into_response();};
    let Some(permit)=state.track_probes.try_tool_permit()else{return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"ok":false,"error":"tool_busy"}))).into_response();};
    let cancel=Arc::new(AtomicBool::new(false));let _guard=CancelSubtitleTool(cancel.clone());
    let task=tokio::spawn(async move{
        let _permit=permit;let verify=state.clone();
        let checked=tokio::task::spawn_blocking(move||find_ffmpeg_exe(&verify)).await;
        if cancel.load(Ordering::Relaxed)||!probe_context_current(&state,&token,&generation).await{return Err(StatusCode::FORBIDDEN);}
        let tool=match checked{Ok(Some(p))=>p,_=>return Err(StatusCode::SERVICE_UNAVAILABLE)};
        let input=track_proxy_url(&state,&token);let running=cancel.clone();
        let result=tokio::task::spawn_blocking(move||subtitles::extract_embedded_subtitle_vtt_checked(&tool,&input,&[],idx,Some(&running))).await;
        if cancel.load(Ordering::Relaxed)||!probe_context_current(&state,&token,&generation).await{return Err(StatusCode::FORBIDDEN);}
        match result{Ok(Ok(vtt))=>Ok(vtt),_=>Err(StatusCode::BAD_GATEWAY)}
    });
    match tokio::time::timeout(Duration::from_secs(85),task).await{
        Ok(Ok(Ok(vtt)))=>Response::builder().status(StatusCode::OK).header(header::CONTENT_TYPE,"text/vtt; charset=utf-8").header(header::ACCESS_CONTROL_ALLOW_ORIGIN,"*").header(header::ACCESS_CONTROL_EXPOSE_HEADERS,EXPOSED_CINEMA_HEADERS).header(header::CACHE_CONTROL,"private, no-store").body(Body::from(vtt)).unwrap_or_else(|_|StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Ok(Ok(Err(status)))=>(status,Json(json!({"ok":false,"error":"subtitle_unavailable"}))).into_response(),
        _=>(StatusCode::GATEWAY_TIMEOUT,Json(json!({"ok":false,"error":"subtitle_timeout"}))).into_response(),
    }
}

#[derive(Deserialize)]
struct DanmakuQuery {
    title: String,
    #[serde(default)]
    ep: Option<u32>,
    #[serde(default)]
    kind: Option<String>,
}

async fn api_danmaku_fetch(
    State(state): State<AppState>,
    Query(q): Query<DanmakuQuery>,
) -> Json<Value> {
    let res = danmaku::fetch_real_danmaku(
        &state.media_http,
        &q.title,
        q.ep,
        q.kind.as_deref().unwrap_or("movie"),
    )
    .await;
    Json(json!({
        "ok": true,
        "source": res.source,
        "episode_id": res.episode_id,
        "is_real": res.is_real,
        "comments": res.comments,
    }))
}

#[derive(Deserialize)]
struct DanmakuParseXmlReq {
    xml: String,
}

async fn api_danmaku_parse_xml(Json(req): Json<DanmakuParseXmlReq>) -> Json<Value> {
    let comments = danmaku::parse_bilibili_xml(&req.xml);
    Json(json!({
        "ok": true,
        "source": "local_xml",
        "is_real": true,
        "comments": comments,
    }))
}

#[derive(Deserialize)]
struct SubtitlesConvertReq {
    content: String,
    #[serde(default)]
    ext: Option<String>,
}

async fn api_subtitles_convert(Json(req): Json<SubtitlesConvertReq>) -> Json<Value> {
    let vtt = subtitles::convert_subtitle_to_vtt(
        &req.content,
        req.ext.as_deref().unwrap_or("srt"),
    );
    Json(json!({
        "ok": true,
        "vtt": vtt,
    }))
}

/// Proxies local/NAS files, upstream MP4s, OR authenticated HLS playlists (e.g. Quark/UC v2/play)
/// with full HTTP 206 Range + preserved auth headers and same-origin CORS headers for WebGL2.
async fn follow_public_media_redirect(
    mut resp: reqwest::Response,
    public_client: &Client,
    method: &Method,
    req_headers: &HeaderMap,
    scope: Option<&media_security::RegisteredMediaHttp>,
    target: Option<&ProxiedTarget>,
    deadline: Instant,
) -> reqwest::Response {
    let cloud_domains: &[String] = target.map(|t| t.redirect_header_domains.as_slice()).unwrap_or(&[]);
    let is_cloud_token = !cloud_domains.is_empty();
    for _ in 0..8 {
        if !resp.status().is_redirection() {
            return resp;
        }
        let Some(location) = resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()) else {
            return resp;
        };
        let Ok(next) = resp.url().join(location) else {
            return resp;
        };
        let next_str = next.as_str();
        if !is_safe_public_http_url(next_str, false) || next.origin() == resp.url().origin() {
            return resp;
        }
        // An accepted HTTPS source/redirect must not silently downgrade unless it is a
        // server-minted cloud-drive CDN token whose edge node uses a signed HTTP URL.
        let is_cloud_cdn_host = media_security::host_matches_domain_suffix(next_str, cloud_domains);
        let is_public_ip = media_security::is_public_ip_literal(next_str);
        if resp.url().scheme() == "https" && next.scheme() != "https" && !(is_cloud_token && (is_cloud_cdn_host || is_public_ip)) {
            return resp;
        }
        if let Some(scope) = scope {
            if !is_public_ip && next.scheme() == "https" {
                let _ = scope.admit(next_str);
            }
        }
        let client = public_client;
        let mut req = if *method == Method::HEAD {
            client.head(next.clone())
        } else {
            client.get(next.clone())
        };
        if let Some(range) = req_headers.get(header::RANGE) {
            req = req
                .header(header::RANGE, range)
                .header(header::ACCEPT_ENCODING, "identity");
        }
        if let Some(if_range) = req_headers.get(header::IF_RANGE) {
            req = req.header(header::IF_RANGE, if_range);
        }
        // Preserve cloud-drive CDN headers ONLY for server-minted cloud tokens jumping to
        // allowlisted cloud CDN subdomains (or UA/Referer for their public IP edge nodes).
        // Never transmit Cookies over plaintext HTTP downgrades; arbitrary third-party
        // origins never inherit cookies or Authorization headers.
        if let Some(t) = target {
            let next_is_https = next.scheme() == "https";
            if is_cloud_token && is_cloud_cdn_host {
                for (k, v) in &t.headers {
                    let allowed = if next_is_https {
                        matches!(k.as_str(), "user-agent" | "referer" | "origin" | "cookie")
                    } else {
                        matches!(k.as_str(), "user-agent" | "referer")
                    };
                    if allowed {
                        req = req.header(k.as_str(), v.as_str());
                    }
                }
            } else if is_cloud_token && is_public_ip {
                for (k, v) in &t.headers {
                    let allowed = if next_is_https {
                        matches!(k.as_str(), "user-agent" | "referer")
                    } else {
                        k.as_str() == "user-agent"
                    };
                    if allowed {
                        req = req.header(k.as_str(), v.as_str());
                    }
                }
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return resp;
        }
        match tokio::time::timeout(remaining, req.send()).await {
            Ok(Ok(next_resp)) => resp = next_resp,
            _ => return resp,
        }
    }
    resp
}
async fn api_media_proxy(
    State(state): State<AppState>,
    method: Method,
    Path(token): Path<String>,
    Query(q): Query<MediaProxyQuery>,
    req_headers: HeaderMap,
) -> Response {
    let target = state
        .media_tokens
        .read()
        .ok()
        .and_then(|m| m.get(&token).cloned());
    let Some(target) = target else {
        return StatusCode::NOT_FOUND.into_response();
    };
    target.touch();
    if !media_token_authority_current(&state,&target).await{
        tracing::info!(route="token",status=403,reason="source_revoked","playback transport result");
        return StatusCode::FORBIDDEN.into_response();
    }

    let mounted_child;
    let fetch_url=if let Some(sub)=q.sub.as_deref(){
        if target.mount_grant.is_some(){
            mounted_child=target.mount_hls_children.read().ok().and_then(|map|map.get(sub).cloned());
            let Some(url)=mounted_child.as_deref()else{return StatusCode::FORBIDDEN.into_response();};url
        }else{
            let Ok(parsed)=Url::parse(sub) else{return StatusCode::FORBIDDEN.into_response();};
            if !target.hls_children.read().ok().is_some_and(|set|set.contains(parsed.as_str())){return StatusCode::FORBIDDEN.into_response();}
            sub
        }
    }else{target.url_or_path.as_str()};
    if fetch_url.starts_with("http://") || fetch_url.starts_with("https://") {
        let same_origin=media_security::same_http_origin(&target.url_or_path,fetch_url);
        let trusted=target.trusted_origin&&same_origin;
        if !is_safe_public_http_url(fetch_url,trusted){return StatusCode::FORBIDDEN.into_response();}
        let extra=if same_origin{target.headers.clone()}else{HashMap::new()};
        let client=media_client_for(&state,&target,fetch_url,trusted,!extra.is_empty());
        let lower = fetch_url.to_ascii_lowercase();
        let looks_m3u8 = method == Method::GET && (lower.contains(".m3u8") || (q.sub.is_none()&&target.hls_hint));
        if looks_m3u8 {
            let manifest_cache_key = (
                format!("{token}|{}", q.sub.as_deref().unwrap_or("")),
                target.clean_vod_ads || target.clean_authorized_markers,
            );
            // Serve cached rewritten manifest in <0.2ms for non-mounted, non-custom-edit VOD playlists
            // (eliminates double-fetching after api_fastest_stream / variant pre-warming).
            if target.mount_grant.is_none() && !target.clean_authorized_markers {
                if let Ok(cache) = state.hls_manifest_cache.read() {
                    if let Some(hit) = cache.get(&manifest_cache_key) {
                        if hit.inserted_at.elapsed() < hit.ttl {
                            let mut response = build_hls_manifest_response(hit.rewritten.clone(), &hit.stats, true);
                            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                            return response;
                        }
                    }
                }
            }
            let manifest_deadline=Instant::now()+Duration::from_secs(14);
            let mut resp_opt = None;
            let mut tried_referer = false;
            for attempt in 0..3 {
                let mut req=client.get(fetch_url);
                for (k,v) in &extra {
                    req = req.header(k, v);
                }
                if tried_referer && extra.is_empty() && target.mount_grant.is_none() {
                    if let Some((ref_hdr, org_hdr)) = build_cdn_referer_origin(fetch_url) {
                        req = req.header(header::REFERER, ref_hdr).header(header::ORIGIN, org_hdr);
                    }
                }
                let remaining=manifest_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero(){break;}
                match tokio::time::timeout(remaining,req.send()).await {
                    Ok(Ok(r)) => {
                        let r = if target.mount_grant.is_some()&&!target.allow_public_mount_redirect{r}else{follow_public_media_redirect(r,&state.public_auth_media_http,&method,&req_headers,target.public_scope.as_deref(),Some(&target),manifest_deadline).await};
                        let code = r.status().as_u16();
                        if r.status().is_success() {
                            resp_opt = Some(r);
                            break;
                        }
                        // One fast Referer/Origin retry for anonymous public CDNs that enforce anti-hotlink 401/403.
                        if matches!(code, 401 | 403) && !tried_referer && extra.is_empty() && target.mount_grant.is_none() {
                            tried_referer = true;
                            continue;
                        }
                        // Fail fast on permanent 4xx (400/403/404/410) instead of burning 3 retries!
                        if matches!(code, 400..=428 | 430..=499) || attempt == 2 {
                            resp_opt = Some(r);
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(if attempt == 0 { 120 } else { 260 })).await;
                    }
                    _ => {
                        if attempt < 2 {
                            tokio::time::sleep(Duration::from_millis(if attempt == 0 { 120 } else { 260 })).await;
                        }
                    }
                }
            }
            let Some(resp) = resp_opt else {
                for src_id in &target.catalog_sources {
                    state.catalog.record_playback_health(src_id, false, None, Some("network")).await;
                }
                tracing::info!(route="hls",status=502,reason="first_response_unavailable","playback transport result");
                return StatusCode::BAD_GATEWAY.into_response();
            };
            let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
            let final_url = resp.url().clone();
            if !status.is_success() {
                for src_id in &target.catalog_sources {
                    state.catalog.record_playback_health(src_id, false, None, Some("http")).await;
                }
                tracing::info!(route="hls",status=status.as_u16(),reason="upstream_status","playback transport result");
                return status.into_response();
            }
            let Ok(Some(bytes))=tokio::time::timeout(manifest_deadline.saturating_duration_since(Instant::now()),media_security::bounded_bytes(resp,media_security::MAX_MANIFEST_BYTES)).await else{return StatusCode::BAD_GATEWAY.into_response();};
            let Ok(body_text)=String::from_utf8(bytes) else{return StatusCode::BAD_GATEWAY.into_response();};
            if !body_text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U"){
                tracing::info!(route="hls",status=502,reason="invalid_manifest","playback transport result");
                return StatusCode::BAD_GATEWAY.into_response();
            }
            if !media_token_authority_current(&state,&target).await{return StatusCode::FORBIDDEN.into_response();}
            // Revalidate edit permission independently of ordinary viewing authority:
            // another still-enabled origin/hub grant cannot revive revoked consent.
            let allow_edit=target.clean_authorized_markers&&
                // Editing consent binds the original authorized representation.
                // A redirected different origin may be viewed under normal media
                // authority, but must never inherit permission to edit.
                media_security::same_http_origin(&target.url_or_path,final_url.as_str())&&
                current_custom_hls_edit_issuer(&state,&target.url_or_path,&target.catalog_sources).await;
            let report = if allow_edit {
                clean_authorized_hls_markers(&final_url, &body_text, true)
            } else if target.clean_vod_ads {
                core_player::hls_cleaner::clean_m3u8_playlist(&final_url, &body_text)
            } else {
                clean_authorized_hls_markers(&final_url, &body_text, false)
            };
            let rewritten=rewrite_auth_m3u8_for_media_token(&token,&target,&final_url,&report.cleaned_playlist);
            if target.mount_grant.is_none() && !allow_edit {
                let ttl = hls_manifest_ttl(&report.cleaned_playlist);
                if let Ok(mut cache) = state.hls_manifest_cache.write() {
                    insert_hls_manifest_cache(
                        &mut cache,
                        manifest_cache_key,
                        CachedManifest {
                            rewritten: rewritten.clone(),
                            stats: report.stats.clone(),
                            inserted_at: Instant::now(),
                            ttl,
                        },
                    );
                }
                // Warm first 2 opening VOD segments in background using this token's scoped client
                // so HLS.js / mpv hit RAM in <0.2ms on first frame!
                if extra.is_empty() && report.cleaned_playlist.lines().any(|l| l.trim() == "#EXT-X-ENDLIST") {
                    spawn_scoped_hls_segment_prefetch(
                        state.clone(),
                        token.clone(),
                        target.clone(),
                        final_url.clone(),
                        report.cleaned_playlist.clone(),
                    );
                }
            }
            let mut response=build_hls_manifest_response(rewritten,&report.stats,false);
            response.headers_mut().insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));
            return response;
        }
        // Serve pre-warmed opening VOD `.ts` segments from scoped RAM cache in <0.2ms!
        if q.sub.is_some()
            && method == Method::GET
            && target.mount_grant.is_none()
            && req_headers.get(header::RANGE).is_none_or(|v| v.to_str().is_ok_and(|s| s.trim().eq_ignore_ascii_case("bytes=0-")))
        {
            let seg_key = format!("{token}|{fetch_url}");
            if let Ok(cache) = state.hls_seg_cache.read() {
                if let Some((ct, bytes, ts)) = cache.get(&seg_key) {
                    if ts.elapsed() < Duration::from_secs(45) {
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, ct.as_str())
                            .header(header::CONTENT_LENGTH, bytes.len().to_string())
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
                            .header(header::ACCEPT_RANGES, "bytes")
                            .header("X-Cinema-Seg-Cache", "HIT")
                            .header("X-Content-Type-Options", "nosniff")
                            .header("Content-Security-Policy", "default-src 'none'; sandbox")
                            .body(Body::from(bytes.clone()))
                            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                    }
                }
            }
        }
        // Cold start goes straight to the authorized origin. Only a previously
        // observed stable representation may try bounded warm prefetch.
        let first_response_deadline=Instant::now()+Duration::from_secs(18);
        if target.mount_grant.is_none() && method == Method::GET && q.sub.is_none() {
            if let Some(resp) = state.media_prefetch.serve_warm_range(&token,client,fetch_url,&extra,&req_headers,
                Duration::from_secs(2).min(first_response_deadline.saturating_duration_since(Instant::now()))).await{
                return resp;
            }
        }
        let response=proxy_http_stream(
            client,
            &method,
            fetch_url,
            &extra,
            &req_headers,
            Some((&token,&target)),
            (target.mount_grant.is_none()||target.allow_public_mount_redirect).then_some(&state.public_auth_media_http),
            (target.mount_grant.is_none()&&q.sub.is_none()).then_some(state.media_prefetch.as_ref()),
            first_response_deadline,
            q.sub.is_some(),
        ).await;
        if let Some(grant)=target.mount_grant.clone(){
            if !mounted_library::current(&state,&grant){return StatusCode::FORBIDDEN.into_response();}
            use futures_util::StreamExt;
            let (mut parts,body)=response.into_parts();parts.headers.insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));let state=state.clone();
            let guarded=body.into_data_stream().take_while(move |_|futures_util::future::ready(mounted_library::current(&state,&grant)));
            Response::from_parts(parts,Body::from_stream(guarded))
        }else{response}
    } else {
        proxy_local_file(&target.url_or_path, &req_headers).await
    }
}

async fn api_media_stats(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Json<Value> {
    Json(state.media_prefetch.stats_json(&token).await)
}

#[derive(Deserialize)]
struct HlsProxyQuery {
    url: String,
    #[serde(default)]
    raw: Option<u8>,
}

fn is_allowed_hls_url(u: &str) -> bool {
    is_safe_public_http_url(u, false)
}

const HLS_TS_PROBE_MAX_BYTES: usize = 8192;
const HLS_TS_PROBE_REQ_TIMEOUT_MS: u64 = 300;
const HLS_TS_PROBE_TOTAL_BUDGET_MS: u64 = 450;
const HLS_TS_PROBE_CACHE_CAPACITY: usize = 256;

struct HlsTsProbeCache {
    entries: HashMap<String, (Option<Vec<u8>>, u64)>,
    tick: u64,
}

fn hls_ts_probe_cache() -> &'static Mutex<HlsTsProbeCache> {
    static CACHE: std::sync::OnceLock<Mutex<HlsTsProbeCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(HlsTsProbeCache {
            entries: HashMap::with_capacity(HLS_TS_PROBE_CACHE_CAPACITY),
            tick: 0,
        })
    })
}

fn hls_ts_probe_cache_get(url: &str) -> Option<Option<Vec<u8>>> {
    let mut guard = hls_ts_probe_cache().lock().ok()?;
    guard.tick = guard.tick.wrapping_add(1);
    let tick = guard.tick;
    let entry = guard.entries.get_mut(url)?;
    entry.1 = tick;
    Some(entry.0.clone())
}

fn hls_ts_probe_cache_put(url: String, data: Option<Vec<u8>>) {
    if let Ok(mut guard) = hls_ts_probe_cache().lock() {
        guard.tick = guard.tick.wrapping_add(1);
        let tick = guard.tick;
        if guard.entries.len() >= HLS_TS_PROBE_CACHE_CAPACITY && !guard.entries.contains_key(&url) {
            if let Some(oldest_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone())
            {
                guard.entries.remove(&oldest_key);
            }
        }
        guard.entries.insert(url, (data, tick));
    }
}

async fn fetch_hls_ts_probe_8kb(http: Client, seg_url: String, deadline: Instant) -> Option<Vec<u8>> {
    if !is_allowed_hls_url(&seg_url) {
        return None;
    }
    if let Some(cached) = hls_ts_probe_cache_get(&seg_url) {
        return cached;
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return None;
    }
    let req_timeout = remaining.min(Duration::from_millis(HLS_TS_PROBE_REQ_TIMEOUT_MS));

    let fetched = tokio::time::timeout(req_timeout, async {
        let mut resp = http
            .get(&seg_url)
            .header(header::RANGE, "bytes=0-8191")
            .timeout(req_timeout)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() && resp.status() != StatusCode::PARTIAL_CONTENT {
            return None;
        }
        let mut buf = Vec::with_capacity(HLS_TS_PROBE_MAX_BYTES);
        while buf.len() < HLS_TS_PROBE_MAX_BYTES {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    let take = chunk.len().min(HLS_TS_PROBE_MAX_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }
        if buf.is_empty() { None } else { Some(buf) }
    })
    .await
    .ok()
    .flatten();

    hls_ts_probe_cache_put(seg_url, fetched.clone());
    fetched
}

/// Unified lossless M3U8 cleaner & URL rewriter used across all 3 HLS entry points
/// (`api_fastest_stream`, `spawn_hls_prefetch`, `api_hls_proxy`), enforcing SSRF checks,
/// 8KB concurrent TS probing (300ms/req, 450ms total budget), and 256-entry LRU probe caching.
async fn clean_and_rewrite_m3u8(
    state: &AppState,
    final_url: &Url,
    playlist: &str,
    clean_enabled: bool,
    raw_bypass: bool,
) -> (String, String, HlsCleanStats) {
    let (cleaned, stats) = if clean_enabled && !raw_bypass && !playlist.contains("#EXT-X-STREAM-INF") {
        let client = state.stream_http.clone();
        let budget = Duration::from_millis(HLS_TS_PROBE_TOTAL_BUDGET_MS);
        let deadline = Instant::now() + budget;
        let rep = match tokio::time::timeout(
            budget,
            clean_m3u8_playlist_with_probe(final_url, playlist, move |seg_url| {
                fetch_hls_ts_probe_8kb(client.clone(), seg_url, deadline)
            }),
        )
        .await
        {
            Ok(r) => r,
            Err(_) => core_player::hls_cleaner::preserve_hls_manifest(playlist),
        };
        (rep.cleaned_playlist, rep.stats)
    } else {
        let preserved = core_player::hls_cleaner::preserve_hls_manifest(playlist);
        (preserved.cleaned_playlist, preserved.stats)
    };

    let rewritten = rewrite_m3u8_urls(final_url, &cleaned, raw_bypass);
    (cleaned, rewritten, stats)
}

#[derive(Deserialize)]
struct FastestStreamReq {
    candidates: Vec<String>,
    #[serde(default)]
    candidate_ids: Vec<String>,
    #[serde(default)]
    raw: bool,
}

fn build_cdn_referer_origin(raw_url: &str) -> Option<(String, String)> {
    let parsed = Url::parse(raw_url).ok()?;
    let origin = parsed.origin().ascii_serialization();
    if origin == "null" || origin.is_empty() {
        return None;
    }
    Some((format!("{origin}/"), origin))
}

/// Fetches an HLS M3U8 manifest with automatic anti-hotlink `Referer`/`Origin` fallback
/// so CDNs that enforce same-origin Referer checks (e.g. 360zy, regional CDN nodes) succeed reliably.
async fn fetch_m3u8_with_referer_fallback(
    client: &Client,
    raw_url: &str,
    timeout: Duration,
) -> Option<(Url, String)> {
    let mut attempt_referer = false;
    for attempt in 0..2 {
        let mut req = client.get(raw_url).timeout(timeout);
        if attempt_referer {
            if let Some((ref_hdr, org_hdr)) = build_cdn_referer_origin(raw_url) {
                req = req
                    .header(header::REFERER, ref_hdr)
                    .header(header::ORIGIN, org_hdr);
            }
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let final_url = resp.url().clone();
                if let Some(bytes)=media_security::bounded_bytes(resp,media_security::MAX_MANIFEST_BYTES).await {
                    let text=String::from_utf8_lossy(&bytes).into_owned();
                    if text.contains("#EXTM3U") {
                        return Some((final_url, text));
                    }
                }
                if attempt == 0 {
                    attempt_referer = true;
                    continue;
                }
                return None;
            }
            Ok(resp) if matches!(resp.status().as_u16(), 401 | 403 | 502 | 503) && attempt == 0 => {
                attempt_referer = true;
                continue;
            }
            Err(_) if attempt == 0 => {
                attempt_referer = true;
                continue;
            }
            _ => return None,
        }
    }
    None
}

/// Races up to 8 candidate M3U8 lines concurrently with 2-stage reachability verification
/// (manifest `#EXTM3U` + variant playlist + first segment reachability), caches the fastest winning
/// manifest & opening segments in RAM for 0ms player start, and feeds back wins/failures into the
/// playback circuit breaker immediately!
async fn api_fastest_stream(
    State(state): State<AppState>,
    Json(req): Json<FastestStreamReq>,
) -> Json<Value> {
    let want_vod_clean = !req.raw;
    let mut races=tokio::task::JoinSet::new();
    let mut registered_tokens: Vec<String> = Vec::new();
    for (idx,raw) in req.candidates.into_iter().take(8).enumerate(){
        let source=req.candidate_ids.get(idx).filter(|s|!s.is_empty()).cloned();
        if !is_safe_public_http_url(&raw,false)||!raw.to_ascii_lowercase().contains(".m3u8"){continue;}
        let sources=catalog_media_authorized_sources(&state,&raw,source.as_deref()).await;
        if sources.is_empty(){continue;}
        let token=register_media_token_scoped(&state,raw,HashMap::new(),false,true,true);
        attach_token_authority(&state,&token,sources.clone(),false);
        if want_vod_clean {
            if let Ok(mut map) = state.media_tokens.write() {
                if let Some(t) = map.get_mut(&token) {
                    t.clean_vod_ads = true;
                }
            }
        }
        registered_tokens.push(token.clone());
        let run_state=state.clone();
        races.spawn(async move{
            let started=Instant::now();
            let outcome=tokio::time::timeout(Duration::from_millis(4500),async{
                // Stage 1: Fetch & rewrite root playlist via the exact scoped media route (populates hls_manifest_cache).
                let response=api_media_proxy(State(run_state.clone()),Method::GET,Path(token.clone()),Query(MediaProxyQuery{sub:None}),HeaderMap::new()).await;
                if !response.status().is_success(){return None;}
                let body=axum::body::to_bytes(response.into_body(),media_security::MAX_MANIFEST_BYTES).await.ok()?;
                let mut text=std::str::from_utf8(&body).ok()?.to_string();
                // Stage 2: Follow 1 master->variant hop if needed, then verify the first real segment!
                for _hop in 0..2 {
                    let first=text.lines().map(str::trim).find(|l|!l.is_empty()&&!l.starts_with('#'))?;
                    let url=Url::parse("https://localhost/").ok()?.join(first).ok()?;
                    if url.path()!=format!("/api/media/{token}"){return None;}
                    let sub=url.query_pairs().find(|(k,_)|k=="sub")?.1.into_owned();
                    let is_variant = sub.to_ascii_lowercase().contains(".m3u8") || text.contains("#EXT-X-STREAM-INF");
                    if is_variant {
                        let var_resp = api_media_proxy(State(run_state.clone()),Method::GET,Path(token.clone()),Query(MediaProxyQuery{sub:Some(sub)}),HeaderMap::new()).await;
                        if !var_resp.status().is_success(){return None;}
                        let var_body = axum::body::to_bytes(var_resp.into_body(),media_security::MAX_MANIFEST_BYTES).await.ok()?;
                        text = std::str::from_utf8(&var_body).ok()?.to_string();
                        continue;
                    }
                    // Plain GET (avoid Range: bytes=0-63 which some MacCMS CDNs reject with 403/416)
                    // and check first data chunk so we confirm a live playable stream in minimal latency.
                    let seg_resp = api_media_proxy(State(run_state.clone()),Method::GET,Path(token.clone()),Query(MediaProxyQuery{sub:Some(sub.clone())}),HeaderMap::new()).await;
                    if !seg_resp.status().is_success(){return None;}
                    let ct = seg_resp.headers().get(header::CONTENT_TYPE).and_then(|v|v.to_str().ok()).unwrap_or("video/mp2t").to_string();
                    use futures_util::StreamExt;
                    let mut stream = seg_resp.into_body().into_data_stream();
                    let first_chunk = stream.next().await?.ok()?;
                    if first_chunk.is_empty() { return None; }
                    let seg_cache_key = format!("{token}|{sub}");
                    return Some((idx,token.clone(),started.elapsed().as_millis().min(u32::MAX as u128) as u32,seg_cache_key,ct,first_chunk,stream));
                }
                None
            }).await.ok().flatten();
            (outcome, sources)
        });
    }
    let cleanup_losing_tokens = |winner: Option<&str>| {
        if let Ok(mut map) = state.media_tokens.write() {
            for tok in &registered_tokens {
                if winner != Some(tok.as_str()) {
                    map.remove(tok);
                }
            }
        }
    };
    while let Some(completed)=races.join_next().await{
        if let Ok((outcome, sources)) = completed {
            if let Some((idx,token,latency,seg_cache_key,ct,first_chunk,mut stream)) = outcome {
                races.abort_all();
                cleanup_losing_tokens(Some(&token));
                // Only cache the single winning candidate's opening segment so losing tasks never leak downloads.
                let seg_cache_state = state.clone();
                tokio::spawn(async move {
                    use futures_util::StreamExt;
                    let mut full = Vec::with_capacity(first_chunk.len() * 4);
                    full.extend_from_slice(&first_chunk);
                    while let Some(item) = stream.next().await {
                        let Ok(chunk) = item else { return; };
                        if full.len().saturating_add(chunk.len()) > 6 * 1024 * 1024 { return; }
                        full.extend_from_slice(&chunk);
                    }
                    if !full.is_empty() {
                        insert_hls_seg_cache(
                            &seg_cache_state.hls_seg_cache,
                            seg_cache_key,
                            ct,
                            axum::body::Bytes::from(full),
                        );
                    }
                });
                for src_id in &sources {
                    state.catalog.record_playback_health(src_id, true, Some(latency), None).await;
                }
                return Json(json!({"ok":true,"best_index":idx,"latency_ms":latency,
                    "proxy_url":format!("/api/media/{token}"),"is_hls":true,"raw":!want_vod_clean,"clean_hls_ads":want_vod_clean}));
            } else {
                for src_id in &sources {
                    state.catalog.record_playback_health(src_id, false, None, Some("timeout")).await;
                }
            }
        }
    }
    cleanup_losing_tokens(None);
    Json(json!({"ok":false}))
}

fn spawn_scoped_hls_segment_prefetch(
    state: AppState,
    token: String,
    target: ProxiedTarget,
    media_base: Url,
    cleaned_playlist: String,
) {
    let seg_urls: Vec<String> = cleaned_playlist
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| media_base.join(l).ok())
        .filter(|u| {
            let lower = u.as_str().to_ascii_lowercase();
            !lower.contains(".m3u8") && allow_hls_child(&target, u)
        })
        .map(|u| u.to_string())
        .take(2)
        .collect();
    if seg_urls.is_empty() {
        return;
    }
    tokio::spawn(async move {
        for seg_url in seg_urls {
            let cache_key = format!("{token}|{seg_url}");
            if let Ok(cache) = state.hls_seg_cache.read() {
                if cache.get(&cache_key).is_some_and(|(_, _, t)| t.elapsed() < Duration::from_secs(45)) {
                    continue;
                }
            }
            let st = state.clone();
            let tgt = target.clone();
            tokio::spawn(async move {
                let same_origin = media_security::same_http_origin(&tgt.url_or_path, &seg_url);
                let trusted = tgt.trusted_origin && same_origin;
                let client = media_client_for(&st, &tgt, &seg_url, trusted, false);
                if let Ok(resp) = client
                    .get(&seg_url)
                    .timeout(Duration::from_secs(6))
                    .send()
                    .await
                {
                    if resp.status().is_success() {
                        let ct_raw = resp
                            .headers()
                            .get(header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("video/mp2t")
                            .to_ascii_lowercase();
                        if let Some(mut bytes) = media_security::bounded_bytes(resp, 6 * 1024 * 1024).await {
                            let mut ct = media_security::media_content_type(&ct_raw).to_string();
                            if ct_raw.starts_with("image/") || ct_raw.contains("octet-stream") || ct_raw.is_empty() {
                                if let Some(off) = strip_fake_image_ts_prefix(&bytes) {
                                    bytes.drain(..off);
                                    ct = "video/mp2t".into();
                                }
                            }
                            insert_hls_seg_cache(
                                &st.hls_seg_cache,
                                cache_key,
                                ct,
                                axum::body::Bytes::from(bytes),
                            );
                        }
                    }
                }
            });
        }
    });
}

const EXPOSED_CINEMA_HEADERS: &str =
    "X-Cinema-Ads-Removed, X-Cinema-Ads-Skipped-Sec, X-Cinema-Ads-Circuit-Broken, X-Cinema-Manifest-Cache, X-Biro-Timeline-Origin-Sec, X-Biro-Timeline-Duration-Sec, X-Cinema-HLS-Safety, X-Cinema-Timeline-V1, X-Cinema-HLS-Plan-Identity";

fn hls_manifest_ttl(playlist: &str) -> Duration {
    if playlist.lines().any(|l| l.trim() == "#EXT-X-ENDLIST") { return Duration::from_secs(45); }
    if playlist.contains("#EXT-X-STREAM-INF") { return Duration::from_secs(20); }
    if playlist.contains("#EXT-X-PART") || playlist.contains("#EXT-X-SERVER-CONTROL") { return Duration::from_secs(1); }
    let target = playlist.lines().find_map(|l| l.trim().strip_prefix("#EXT-X-TARGETDURATION:"))
        .and_then(|v| v.parse::<u64>().ok()).unwrap_or(2);
    Duration::from_secs((target / 2).clamp(1, 5))
}
fn build_hls_manifest_response(body: String, stats: &HlsCleanStats, cache_hit: bool) -> Response {
    let plan_identity=if stats.safety_state=="edited"{
        use sha2::{Digest,Sha256};Some(format!("{:x}",Sha256::digest(body.as_bytes())))
    }else{None};
    let mut b = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Cinema-Ads-Removed", stats.removed_segments.to_string())
        .header(
            "X-Cinema-Ads-Skipped-Sec",
            format!("{:.1}", stats.skipped_duration_sec),
        )
        .header(
            "X-Cinema-Ads-Circuit-Broken",
            if stats.circuit_broken { "1" } else { "0" },
        );
    b = b.header("X-Cinema-HLS-Safety", stats.safety_state.as_str());
    if let Some(timeline) = &stats.timeline {
        if let Ok(map) = serde_json::to_string(timeline) {
            if map.len() <= 4096 { b = b.header("X-Cinema-Timeline-V1", map); }
        }
    }
    if cache_hit {
        b = b.header("X-Cinema-Manifest-Cache", "HIT");
    }
    if let Some(plan_identity)=plan_identity{
        b=b.header("X-Cinema-HLS-Plan-Identity",plan_identity);
    }
    b.body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Same-origin HLS manifest & segment proxy:
/// - Serves pre-raced manifests & prefetched initial segments from RAM in <1ms!
/// - Uses shared `core_player::hls_cleaner` (4-signal + 4KB TS probe + 12% fuse)
/// - Honors `?raw=1` (bypassing both cleaning & cleaned RAM cache and propagating `&raw=1` to child playlists)
async fn api_hls_proxy(
    State(state): State<AppState>,
    Query(q): Query<HlsProxyQuery>,
    req_headers: HeaderMap,
) -> Response {
    if !is_allowed_hls_url(&q.url) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let sources=catalog_media_authorized_sources(&state,&q.url,None).await;
    if sources.is_empty(){return StatusCode::FORBIDDEN.into_response();}
    let token=register_media_token_scoped(&state,q.url.clone(),HashMap::new(),false,true,q.url.to_ascii_lowercase().contains(".m3u8"));
    attach_token_authority(&state,&token,sources,false);
    return api_media_proxy(State(state),Method::GET,Path(token),Query(MediaProxyQuery{sub:None}),req_headers).await;


}

fn rewrite_m3u8_urls(base: &Url, playlist: &str, raw_bypass: bool) -> String {
    let raw_suffix = if raw_bypass { "&raw=1" } else { "" };
    let mut out = String::with_capacity(playlist.len() + 512);
    for line in playlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            // Rewrite URI="..." attributes inside EXT-X-MEDIA / EXT-X-MAP / EXT-X-KEY tags.
            if let Some(pos) = trimmed.find("URI=\"") {
                let start = pos + 5;
                if let Some(end_rel) = trimmed[start..].find('"') {
                    let raw_uri = &trimmed[start..start + end_rel];
                    if let Ok(abs) = base.join(raw_uri) {
                        let enc: String =
                            url::form_urlencoded::byte_serialize(abs.as_str().as_bytes()).collect();
                        let child_raw = if abs.as_str().to_ascii_lowercase().contains(".m3u8") {
                            raw_suffix
                        } else {
                            ""
                        };
                        let proxied = format!("/api/hls-proxy?url={enc}{child_raw}");
                        out.push_str(&trimmed[..start]);
                        out.push_str(&proxied);
                        out.push_str(&trimmed[start + end_rel..]);
                        out.push('\n');
                        continue;
                    }
                }
            }
            out.push_str(line);
            out.push('\n');
        } else if let Ok(abs) = base.join(trimmed) {
            let enc: String =
                url::form_urlencoded::byte_serialize(abs.as_str().as_bytes()).collect();
            let child_raw = if abs.as_str().to_ascii_lowercase().contains(".m3u8") {
                raw_suffix
            } else {
                ""
            };
            out.push_str("/api/hls-proxy?url=");
            out.push_str(&enc);
            out.push_str(child_raw);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Detect HLS segments disguised with a fake JPEG/PNG/GIF/BMP/WebP image header
/// prepended immediately before real 188-byte MPEG-TS packets (triple 0x47 sync).
fn strip_fake_image_ts_prefix(buf: &[u8]) -> Option<usize> {
    if buf.len() < 378 {
        return None;
    }
    let has_fake_image_magic = buf.starts_with(&[0xff, 0xd8, 0xff])
        || buf.starts_with(b"\x89PNG\r\n\x1a\n")
        || buf.starts_with(b"GIF8")
        || buf.starts_with(b"BM")
        || (buf.len() >= 12 && buf.starts_with(b"RIFF") && &buf[8..12] == b"WEBP");
    if !has_fake_image_magic {
        return None;
    }
    let limit = buf.len().saturating_sub(377).min(4096);
    for i in 1..=limit {
        if buf[i] == 0x47 && buf[i + 188] == 0x47 && buf[i + 376] == 0x47 {
            return Some(i);
        }
    }
    None
}

async fn proxy_http_stream(
    client: &Client,
    method: &Method,
    url: &str,
    extra_headers: &HashMap<String, String>,
    req_headers: &HeaderMap,
    media_token: Option<(&str,&ProxiedTarget)>,
    redirect_public:Option<&Client>,
    observed_prefetch:Option<&media_prefetch::MediaPrefetchEngine>,
    first_byte_deadline:Instant,
    is_hls_child: bool,
) -> Response {
    let range_hdr = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let mut resp_opt = None;
    for attempt in 0..3 {
        let mut req = if *method == Method::HEAD {
            client.head(url)
        } else {
            client.get(url)
        };
        for (k, v) in extra_headers {
            req = req.header(k, v);
        }
        if let Some(ref range) = range_hdr {
            req = req.header(header::RANGE, range);
            if let Some(if_range) = req_headers.get(header::IF_RANGE) {
                req = req.header(header::IF_RANGE, if_range);
            }
            req = req.header(header::ACCEPT_ENCODING, "identity");
        }
        let remaining=first_byte_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero(){break;}
        match tokio::time::timeout(remaining,req.send()).await {
            Ok(Ok(r)) => {
                let r=if let Some(public)=redirect_public{follow_public_media_redirect(r,public,method,req_headers,media_token.and_then(|(_,t)|t.public_scope.as_deref()),media_token.map(|(_,t)|t),first_byte_deadline).await}else{r};
                let code = r.status().as_u16();
                if matches!(code, 429 | 500 | 502 | 503 | 504) && attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(if attempt == 0 { 160 } else { 360 })).await;
                    continue;
                }
                resp_opt = Some(r);
                break;
            }
            Ok(Err(_)) if attempt < 2 => {
                tokio::time::sleep(Duration::from_millis(if attempt == 0 { 160 } else { 360 })).await;
            }
            _ => break,
        }
    }
    let Some(resp) = resp_opt else {
        tracing::info!(route="media",status=502,reason="first_response_unavailable","playback transport result");
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    if !status.is_success(){tracing::info!(route="media",status=status.as_u16(),reason="upstream_status","playback transport result");}
    let scoped_mount=media_token.is_some_and(|(_,target)|target.mount_grant.is_some());
    if scoped_mount&&!status.is_success(){return status.into_response();}
    if let (Some(prefetch),Some((token,_)))=(observed_prefetch,media_token){
        if media_security::same_http_origin(url,resp.url().as_str()){
            prefetch.observe_direct_response(token,resp.status(),resp.headers());
        }
    }
    // Rewrite signed HLS playlists that omit `.m3u8` from their URL path when Content-Type advertises M3U8
    // OR when a small non-Range text/octet-stream response begins with `#EXTM3U`.
    let ct_lower = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let declared_len = resp
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let maybe_untyped_m3u8 = range_hdr.is_none()
        && status == StatusCode::OK
        && declared_len.map(|l| l > 0 && l <= 512 * 1024).unwrap_or(false)
        && (ct_lower.contains("text/plain") || ct_lower.contains("octet-stream") || ct_lower.is_empty());
    if *method == Method::GET
        && status.is_success()
        && (ct_lower.contains("mpegurl") || ct_lower.contains("m3u8") || maybe_untyped_m3u8)
    {
        if let Some((tok,target)) = media_token {
            let final_url = resp.url().clone();
            let orig_ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/octet-stream")
                .to_string();
            if let Some(raw_bytes)=media_security::bounded_bytes(resp,media_security::MAX_MANIFEST_BYTES).await {
                let prefix = std::str::from_utf8(&raw_bytes[..raw_bytes.len().min(64)]).unwrap_or("");
                if ct_lower.contains("mpegurl") || ct_lower.contains("m3u8") || prefix.trim_start().starts_with("#EXTM3U") {
                    let body_text = String::from_utf8_lossy(&raw_bytes);
                    let rewritten=rewrite_auth_m3u8_for_media_token(tok,target,&final_url,&body_text);
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl; charset=utf-8")
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
                        .header(header::CACHE_CONTROL, "no-store")
                        .body(Body::from(rewritten))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
                if scoped_mount&&!orig_ct.to_ascii_lowercase().starts_with("video/")&&!orig_ct.to_ascii_lowercase().starts_with("audio/")&&!orig_ct.to_ascii_lowercase().starts_with("application/octet-stream"){return StatusCode::BAD_GATEWAY.into_response();}
                return Response::builder()
                    .status(status)
                    .header(header::CONTENT_TYPE,media_security::media_content_type(&orig_ct))
                    .header("X-Content-Type-Options","nosniff")
                    .header("Content-Security-Policy","default-src 'none'; sandbox")
                    .header(header::CONTENT_LENGTH, raw_bytes.len().to_string())
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .body(Body::from(raw_bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }
            return StatusCode::BAD_GATEWAY.into_response();
        }
    }
    if scoped_mount&&!ct_lower.starts_with("video/")&&!ct_lower.starts_with("audio/")&&!ct_lower.starts_with("application/octet-stream")&&*method!=Method::HEAD{return StatusCode::BAD_GATEWAY.into_response();}
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
        .header(header::ACCEPT_RANGES, "bytes")
        .header("X-Content-Type-Options","nosniff")
        .header("Content-Security-Policy","default-src 'none'; sandbox")
        .header(header::CONTENT_TYPE,media_security::media_content_type(&ct_lower));
    for name in [header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ETAG, header::LAST_MODIFIED, header::CACHE_CONTROL] {
        if let Some(val) = resp.headers().get(&name) {
            if let Ok(hv) = HeaderValue::from_bytes(val.as_bytes()) {
                builder = builder.header(HeaderName::from(name), hv);
            }
        }
    }
    if *method == Method::HEAD {
        builder
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
    } else if is_hls_child
        && !scoped_mount
        && (status == StatusCode::OK || status == StatusCode::PARTIAL_CONTENT)
        && (range_hdr.is_none() || range_hdr.as_deref().is_some_and(|r| r.trim().eq_ignore_ascii_case("bytes=0-")))
        && (ct_lower.starts_with("image/") || ct_lower.contains("octet-stream") || ct_lower.is_empty())
    {
        use futures_util::StreamExt;
        let mut upstream = resp.bytes_stream();
        let mut peek = Vec::with_capacity(4096);
        while peek.len() < 4096 {
            match upstream.next().await {
                Some(Ok(chunk)) => peek.extend_from_slice(&chunk),
                Some(Err(_)) => return StatusCode::BAD_GATEWAY.into_response(),
                None => break,
            }
        }
        let strip_offset = strip_fake_image_ts_prefix(&peek).unwrap_or(0);
        if strip_offset > 0 {
            let mut stripped_builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
                .header(header::ACCEPT_RANGES, "bytes")
                .header("X-Content-Type-Options", "nosniff")
                .header("Content-Security-Policy", "default-src 'none'; sandbox")
                .header(header::CONTENT_TYPE, "video/mp2t");
            if let Some(len) = declared_len.and_then(|l| l.checked_sub(strip_offset as u64)) {
                stripped_builder = stripped_builder.header(header::CONTENT_LENGTH, len.to_string());
            }
            let head = axum::body::Bytes::copy_from_slice(&peek[strip_offset..]);
            let stream = futures_util::stream::once(async move { Ok::<axum::body::Bytes, reqwest::Error>(head) }).chain(upstream);
            stripped_builder
                .body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        } else {
            let head = axum::body::Bytes::from(peek);
            let stream = futures_util::stream::once(async move { Ok::<axum::body::Bytes, reqwest::Error>(head) }).chain(upstream);
            builder
                .body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    } else {
        builder
            .body(Body::from_stream(resp.bytes_stream()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
    }
}

#[cfg(test)]
#[test]
fn strips_fake_image_prefix_from_hls_ts_segment() {
    let mut disguised = vec![0u8; 75 + 188 * 4];
    disguised[..4].copy_from_slice(&[0xff, 0xd8, 0xff, 0xe0]);
    for pkt in 0..4 {
        disguised[75 + pkt * 188] = 0x47;
    }
    assert_eq!(strip_fake_image_ts_prefix(&disguised), Some(75));

    let mut plain_ts = vec![0u8; 188 * 4];
    for pkt in 0..4 {
        plain_ts[pkt * 188] = 0x47;
    }
    assert_eq!(strip_fake_image_ts_prefix(&plain_ts), None);

    let mut real_jpeg = vec![0x11u8; 600];
    real_jpeg[..4].copy_from_slice(&[0xff, 0xd8, 0xff, 0xe0]);
    assert_eq!(strip_fake_image_ts_prefix(&real_jpeg), None);
}

async fn proxy_local_file(path_str: &str, req_headers: &HeaderMap) -> Response {
    let Ok(canonical)=tokio::fs::canonicalize(path_str).await else{return StatusCode::NOT_FOUND.into_response();};
    if canonical.to_string_lossy()!=path_str{return StatusCode::FORBIDDEN.into_response();}
    let mut file = match tokio::fs::File::open(&canonical).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let total_len = match file.metadata().await {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => return StatusCode::FORBIDDEN.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let (start, end, is_partial) = if let Some(r) = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
    {
        match core_casting::proxy::parse_single_byte_range(r, total_len) {
            Some((s, e)) => (s, e, true),
            None => return StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        }
    } else if total_len == 0 {
        (0, 0, false)
    } else {
        (0, total_len - 1, false)
    };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let content_len = if total_len == 0 { 0 } else { end - start + 1 };
    let byte_stream = stream::unfold((file, content_len), |(mut f, rem)| async move {
        if rem == 0 {
            return None;
        }
        let n = (rem as usize).min(512 * 1024);
        let mut buf = vec![0u8; n];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(read) => {
                buf.truncate(read);
                Some((Ok::<Vec<u8>, std::io::Error>(buf), (f, rem - read as u64)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    });
    let ct = if path_str.to_ascii_lowercase().ends_with(".mkv") {
        "video/x-matroska"
    } else if path_str.to_ascii_lowercase().ends_with(".webm") {
        "video/webm"
    } else {
        "video/mp4"
    };
    let mut builder = Response::builder()
        .status(if is_partial { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
        .header(header::CONTENT_LENGTH, content_len.to_string());
    if is_partial {
        builder = builder.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total_len}"));
    }
    builder
        .body(Body::from_stream(byte_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ======================== Hardware, Player, Progress, Sources, Sync, Cast, Cache ========================

async fn api_hardware(State(state): State<AppState>) -> Json<Value> {
    let hw = state.core.hardware_profile().ok();
    let caps = state.core.hardware_capabilities().ok();
    Json(json!({ "ok": true, "hardware": hw, "capabilities": caps }))
}

#[derive(Deserialize)]
struct PlanReq {
    enhancement: EnhancementConfig,
    specs: MediaSpecs,
}

async fn api_player_plan(State(state): State<AppState>, Json(req): Json<PlanReq>) -> Json<Value> {
    match state.core.resolve_mpv_plan(&req.enhancement, &req.specs) {
        Ok(plan) => Json(json!({ "ok": true, "plan": plan })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct HintReq {
    kind: MediaKind,
    specs: MediaSpecs,
    enhancement: EnhancementConfig,
}

async fn api_player_hint(State(state): State<AppState>, Json(req): Json<HintReq>) -> Json<Value> {
    match state
        .core
        .evaluate_oneshot_hint(req.kind, &req.specs, &req.enhancement)
    {
        Ok(hint) => Json(json!({ "ok": true, "hint": hint })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct DismissHintReq {
    hint_key: String,
}

async fn api_dismiss_hint(
    State(state): State<AppState>,
    Json(req): Json<DismissHintReq>,
) -> Json<Value> {
    match state.core.dismiss_hint(&req.hint_key) {
        Ok(()) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct WatchdogReq {
    enhancement: EnhancementConfig,
    telemetry: PlaybackTelemetry,
}

async fn api_watchdog(State(state): State<AppState>, Json(req): Json<WatchdogReq>) -> Json<Value> {
    match state.core.evaluate_watchdog(&req.enhancement, &req.telemetry) {
        Ok(dec) => Json(json!({ "ok": true, "decision": dec })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct StageReq {
    stage2: bool,
    #[serde(default)]
    pack_dir: Option<String>,
}

async fn api_configure_stage(
    State(state): State<AppState>,
    Json(req): Json<StageReq>,
) -> Json<Value> {
    let stage = if req.stage2 {
        MpvBackendStage::Stage2CustomLibplacebo
    } else {
        MpvBackendStage::Stage1MediaKit
    };
    let pack = req
        .pack_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let has_enhancer = state.packs.has_vapoursynth_runtime()
                || state.packs.find_rife_script().is_some()
                || state.packs.find_l4_span_model().is_some()
                || state.packs.find_l4_animejanai_model().is_some();
            if req.stage2 && has_enhancer {
                Some(state.packs.enhancer_dir())
            } else {
                None
            }
        });
    let pack_str = pack.as_ref().map(|p| p.to_string_lossy().to_string());
    match state.core.configure_player_stage(stage, pack) {
        Ok(()) => {
            let _ = state.core.set_setting(
                "player_stage_v1",
                &json!({
                    "stage2": req.stage2,
                    "pack_dir": pack_str,
                }),
            );
            Json(json!({
                "ok": true,
                "stage2": req.stage2,
                "stage": stage,
                "pack_dir": pack_str,
            }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct SaveProgressReq {
    media_id: String,
    position_ms: u64,
    duration_ms: u64,
    // Old callers can include unknown fields; this endpoint is position-only.
    #[serde(flatten)]
    extra: HashMap<String, Value>,
}

async fn api_save_progress(
    State(state): State<AppState>,
    Json(req): Json<SaveProgressReq>,
) -> Json<Value> {
    if req.position_ms > i64::MAX as u64 || req.duration_ms > i64::MAX as u64 {
        return Json(json!({"ok":false,"error":"legacy progress position outside storage bounds"}));
    }
    let tracks_ignored = req.extra.contains_key("selected_audio_track") || req.extra.contains_key("selected_subtitle_track");
    let completed = req.duration_ms > 0 && (req.position_ms as u128) * 100 >= (req.duration_ms as u128) * 92;
    let wp = WatchProgress {
        media_id: req.media_id,
        position_ms: req.position_ms,
        duration_ms: req.duration_ms,
        completed,
        selected_audio_track: None,
        selected_subtitle_track: None,
        updated_at: Utc::now(),
    };
    match state.core.record_legacy_watch_progress(wp) {
        Ok(()) => Json(json!({ "ok": true, "track_updates_ignored":tracks_ignored, "track_authority":"/api/episode-progress" })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct ProgressQuery {
    media_id: Option<String>,
}

#[derive(Deserialize)]
struct EpisodeProgressQuery {
    media_id: Option<String>,
    episode_id: Option<String>,
}

async fn api_get_episode_progress(State(state): State<AppState>, Query(q): Query<EpisodeProgressQuery>) -> Json<Value> {
    if let (Some(media_id), Some(episode_id)) = (&q.media_id, &q.episode_id) {
        return match state.core.get_episode_progress(media_id, episode_id) {
            Ok(progress) => Json(json!({"ok":true,"progress":progress})),
            Err(e) => Json(json!({"ok":false,"error":e.to_string()})),
        };
    }
    if q.episode_id.is_some() {
        return Json(json!({"ok":false,"error":"episode_id requires media_id"}));
    }
    match state.core.list_episode_progress(q.media_id.as_deref()) {
        Ok(items) => Json(json!({"ok":true,"items":items})),
        Err(e) => Json(json!({"ok":false,"error":e.to_string()})),
    }
}

async fn api_post_episode_progress(State(state): State<AppState>, Json(event): Json<core_storage::episode_progress::EpisodeProgressInput>) -> Json<Value> {
    match state.core.record_episode_progress(event) {
        Ok(record) => Json(json!({"ok":true,"progress":record})),
        Err(e) => Json(json!({"ok":false,"error":e.to_string()})),
    }
}

async fn api_list_progress(
    State(state): State<AppState>,
    Query(q): Query<ProgressQuery>,
) -> Json<Value> {
    if let Some(id) = q.media_id {
        let p = state.core.get_watch_progress(&id).ok().flatten();
        return Json(json!({ "ok": true, "progress": p }));
    }
    Json(json!({ "ok": true, "progress": null }))
}

async fn api_get_settings(State(state): State<AppState>) -> Json<Value> {
    let saved = state.core.get_setting("user_preferences").ok().flatten();
    Json(json!({ "ok": true, "settings": saved }))
}

async fn api_save_settings(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    match state.core.set_setting("user_preferences", &payload) {
        Ok(()) => Json(json!({ "ok": true, "settings": payload })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

const USER_LIBRARY_STATE_KEY: &str = "user_library_state_v1";
const WEBDAV_SYNC_CONFIG_KEY: &str = "webdav_sync_config_v1";

fn merge_user_library_states(base: &Value, incoming: &Value) -> Value {
    let (favorites, favorite_versions) = favorites::merge(base, incoming);

    let mut cw_map: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    for src in [base, incoming] {
        if let Some(arr) = src.get("continueWatching").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(id) = item.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let inc_ts = item.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0);
                let replace = match cw_map.get(id) {
                    None => true,
                    Some(prev) => {
                        let prev_ts = prev.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0);
                        inc_ts >= prev_ts
                    }
                };
                if replace {
                    cw_map.insert(id.to_string(), item.clone());
                }
            }
        }
    }
    let mut continue_watching: Vec<Value> = cw_map.into_values().collect();
    continue_watching.sort_by(|a, b| {
        let ta = a.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0);
        let tb = b.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0);
        tb.cmp(&ta)
    });
    // Keep old-app pending review records until explicit user recheck/removal.
    // Ordinary recent-history retention is unchanged.
    let mut ordinary=0usize;
    continue_watching.retain(|row|row["migrationNeedsRecheck"].as_bool()==Some(true)||{
        ordinary+=1;ordinary<=100
    });

    let taste = incoming
        .get("taste")
        .filter(|v| v.is_object())
        .or_else(|| base.get("taste").filter(|v| v.is_object()))
        .cloned()
        .unwrap_or_else(|| json!({}));

    let updated_at = chrono::Utc::now().timestamp_millis();
    json!({
        "favorites": favorites,
        "favoriteVersions": favorite_versions,
        "continueWatching": continue_watching,
        "taste": taste,
        "updatedAt": updated_at,
    })
}

fn empty_library() -> Value {
    json!({ "favorites": [], "continueWatching": [], "taste": {}, "updatedAt": 0 })
}

fn read_library_for_update(state: &AppState) -> Result<Value, String> {
    let saved = state.core.get_setting(USER_LIBRARY_STATE_KEY).map_err(|e| e.to_string())?;
    let value = saved.unwrap_or_else(empty_library);
    if !favorites::valid(&value) {
        return Err("本地收藏格式错误，已停止写入".into());
    }
    Ok(value)
}

fn load_webdav_sync_config(state: &AppState) -> Value {
    state
        .core
        .get_setting(WEBDAV_SYNC_CONFIG_KEY)
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({ "webdav_url": "", "username": "", "password": "", "companion_url": "", "auto_sync": false }))
}

async fn api_get_user_state(State(state): State<AppState>) -> Json<Value> {
    let library = match read_library_for_update(&state) {
        Ok(v) => v,
        Err(e) => return Json(json!({"ok": false, "error": e})),
    };
    Json(json!({
        "ok": true,
        "state": library,
        "sync_config": load_webdav_sync_config(&state),
    }))
}

async fn api_save_user_state(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let _write = state.library_write.lock().await;
    let cur = match read_library_for_update(&state) {
        Ok(v) => v,
        Err(e) => return Json(json!({"ok": false, "error": e})),
    };
    let mut next;
    if let Some(change) = payload.get("favorite_change") {
        next = cur;

        if let Err(e) = favorites::change(&mut next, change) {
            return Json(json!({"ok": false, "error": e}));
        }
        next["updatedAt"] = json!(chrono::Utc::now().timestamp_millis());
    } else {
        if payload.get("favoriteVersions").is_some() && !favorites::valid(&payload) {
            return Json(json!({"ok": false, "error": "收藏版本格式错误"}));
        }
        let replace = payload["replace"] == true;
        next = merge_user_library_states(&cur, &payload);
        if replace || payload["replace_favorites"] == true {
            if let Err(e) = favorites::replace_list(&cur, &payload, &mut next) {
                return Json(json!({"ok": false, "error": e}));
            }
        }
        if replace || payload["replace_continue_watching"] == true {
            next["continueWatching"] = payload.get("continueWatching").cloned().unwrap_or_else(|| json!([]));
        }
        if replace {
            next["taste"] = payload.get("taste").cloned().unwrap_or_else(|| json!({}));
        }
    }
    match state.core.set_setting(USER_LIBRARY_STATE_KEY, &next) {
        Ok(()) => Json(json!({ "ok": true, "state": next })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn api_export_user_state(State(state): State<AppState>) -> Json<Value> {
    let episodes = match state.core.list_episode_progress(None) {
        Ok(items) => items,
        Err(e) => return Json(json!({"ok":false,"error":e.to_string()})),
    };
    let lib = match read_library_for_update(&state) {
        Ok(v) => v,
        Err(e) => return Json(json!({"ok": false, "error": e})),
    };
    let settings = state
        .core
        .get_setting("user_preferences")
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}));
    let raw_sync_cfg = load_webdav_sync_config(&state);
    // Strip secrets from shareable backups; keep non-secret endpoint/username metadata only.
    let mut sync_cfg = raw_sync_cfg.clone();
    let mut redacted_fields: Vec<&str> = Vec::new();
    if let Some(obj) = sync_cfg.as_object_mut() {
        for secret_key in ["password", "companion_token", "token", "secret"] {
            if obj.get(secret_key).and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
                redacted_fields.push(secret_key);
            }
            if obj.contains_key(secret_key) {
                obj.insert(secret_key.into(), json!(""));
            }
        }
        obj.insert("credentials_redacted".into(), json!(true));
        obj.insert("requires_reauth".into(), json!(redacted_fields));
    }
    Json(json!({
        "ok": true,
        "backup": {
            "app": "Biro",
            "version": 2,
            "exported_at": chrono::Utc::now().to_rfc3339(),
            "episodeProgress": episodes,
            "settings": settings,
            "favoriteVersions": lib.get("favoriteVersions").cloned().unwrap_or_else(|| json!({})),
            "favorites": lib.get("favorites").cloned().unwrap_or_else(|| json!([])),
            "continueWatching": lib.get("continueWatching").cloned().unwrap_or_else(|| json!([])),
            "taste": lib.get("taste").cloned().unwrap_or_else(|| json!({})),
            "sync_config": sync_cfg,
        }
    }))
}

async fn api_import_user_state(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let src = payload.get("backup").unwrap_or(&payload);
    if !src.is_object() || ((src.get("favorites").is_some() || src.get("favoriteVersions").is_some()) && !favorites::valid(src)) {
        return Json(json!({ "ok": false, "error": "备份文件格式无效" }));
    }
    let _write = state.library_write.lock().await;
    let cur = match read_library_for_update(&state) {
        Ok(v) => v,
        Err(e) => return Json(json!({"ok": false, "error": e})),
    };
    // Missing episodeProgress means legacy backup, not deletion.
    if let Some(records) = src.get("episodeProgress") {
        let records: Vec<core_storage::episode_progress::EpisodeProgressRecord> =
            match serde_json::from_value(records.clone()) {
                Ok(value) => value,
                Err(_) => return Json(json!({"ok":false,"error":"备份逐集进度格式无效"})),
            };
        if let Err(e) = state.core.merge_episode_progress_records(records) {
            return Json(json!({"ok":false,"error":e.to_string()}));
        }
    }
    let merged = merge_user_library_states(&cur, src);
    if let Err(e) = state.core.set_setting(USER_LIBRARY_STATE_KEY, &merged) {
        return Json(json!({ "ok": false, "error": e.to_string() }));
    }
    let mut merged_settings = state
        .core
        .get_setting("user_preferences")
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}));
    if let (Some(base_obj), Some(inc_obj)) = (
        merged_settings.as_object_mut(),
        src.get("settings").and_then(|v| v.as_object()),
    ) {
        for (k, v) in inc_obj {
            base_obj.insert(k.clone(), v.clone());
        }
        let _ = state.core.set_setting("user_preferences", &merged_settings);
    }
    let mut reauth_required: Vec<String> = Vec::new();
    if let Some(sc) = src.get("sync_config").filter(|v| v.is_object()) {
        let mut merged_sc = load_webdav_sync_config(&state);
        if let (Some(dst), Some(inc)) = (merged_sc.as_object_mut(), sc.as_object()) {
            for (k, v) in inc {
                if matches!(k.as_str(), "credentials_redacted" | "requires_reauth") {
                    continue;
                }
                if matches!(k.as_str(), "password" | "companion_token" | "token" | "secret") {
                    let inc_non_empty = v.as_str().is_some_and(|s| !s.is_empty());
                    if inc_non_empty {
                        dst.insert(k.clone(), v.clone());
                    } else if dst.get(k).and_then(Value::as_str).unwrap_or("").is_empty()
                        && inc.get("webdav_url").and_then(Value::as_str).is_some_and(|u| !u.is_empty())
                    {
                        reauth_required.push(k.clone());
                    }
                    continue;
                }
                dst.insert(k.clone(), v.clone());
            }
        }
        let _ = state.core.set_setting(WEBDAV_SYNC_CONFIG_KEY, &merged_sc);
    }
    Json(json!({
        "ok": true,
        "state": merged,
        "settings": merged_settings,
        "reauth_required": reauth_required,
    }))
}

async fn api_get_sync_config(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "config": load_webdav_sync_config(&state) }))
}

async fn api_save_sync_config(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    match state.core.set_setting(WEBDAV_SYNC_CONFIG_KEY, &payload) {
        Ok(()) => Json(json!({ "ok": true, "config": payload })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn resolve_universal_with_catalog(
    state: &AppState,
    input: premium_sources::ResolveMediaInput,
) -> premium_sources::ResolvedMediaMeta {
    // 1. Instant 0ms local catalog lookup on cleaned input
    let pre_clean = premium_sources::extract_clean_media_title(
        if !input.share_title.trim().is_empty() {
            &input.share_title
        } else if !input.raw_title.trim().is_empty() {
            &input.raw_title
        } else {
            &input.file_name
        },
    );
    let pre_card = if !pre_clean.is_empty() {
        state.catalog.find_best_card_by_title(&pre_clean).await
    } else {
        None
    };

    let mut meta = state
        .hub
        .resolve_universal_media(&input, pre_card.as_ref())
        .await;

    // 2. If cross-language scraper resolved a canonical Chinese title (e.g. Renegade Immortal -> 仙逆),
    //    fuse against Biro's local catalog card to inherit exact canonical ID, widescreen backdrop & rating!
    if meta.matched_card_id.is_none() && !meta.title.trim().is_empty() {
        if let Some(card) = state.catalog.find_best_card_by_title(&meta.title).await {
            meta.matched_card_id = Some(card.id.clone());
            let meta_has_cjk = meta.title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            let card_adds_sequel = ["第二季", "第三季", "第四季", "第五季", "第2季", "第3季", "特别版", "剧场版"]
                .iter()
                .any(|tag| card.title.contains(tag) && !meta.title.contains(tag));
            if !card.title.trim().is_empty() && (!meta_has_cjk || !card_adds_sequel) {
                meta.title = card.title;
            }
            let has_distinct_meta_bg = meta.backdrop_url.is_some() && meta.backdrop_url != meta.poster_url;
            let card_has_distinct_bg = card.backdrop_url.is_some() && card.backdrop_url != card.poster_url;
            if let Some(bg) = card.backdrop_url {
                if !has_distinct_meta_bg || card_has_distinct_bg {
                    meta.backdrop_url = Some(bg);
                }
            }
            if let Some(p) = card.poster_url {
                meta.poster_url = Some(p);
            }
            if meta.rating.is_none() {
                meta.rating = card.rating;
            }
            if meta.genres.is_empty() {
                meta.genres = card.genres;
            }
            if meta.overview.is_empty() {
                meta.overview = card.overview;
            }
            meta.kind = card.kind;
        }
    }
    meta
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ResolveMediaMetaReq {
    Batch {
        items: Vec<premium_sources::ResolveMediaInput>,
    },
    Single(premium_sources::ResolveMediaInput),
}

async fn api_media_resolve_meta(
    State(state): State<AppState>,
    Json(req): Json<ResolveMediaMetaReq>,
) -> Json<Value> {
    match req {
        ResolveMediaMetaReq::Single(item) => {
            let resolved = resolve_universal_with_catalog(&state, item).await;
            Json(json!({ "ok": true, "meta": resolved }))
        }
        ResolveMediaMetaReq::Batch { items } => {
            let futs = items.into_iter().take(20).map(|item| {
                let st = state.clone();
                let req_id = item.id.clone();
                async move {
                    let meta = resolve_universal_with_catalog(&st, item).await;
                    json!({ "id": req_id, "meta": meta })
                }
            });
            let results = futures_util::future::join_all(futs).await;
            Json(json!({ "ok": true, "results": results }))
        }
    }
}

#[derive(Deserialize, Default)]
struct LibraryQuery {
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn api_library(
    State(state): State<AppState>,
    Query(q): Query<LibraryQuery>,
) -> Json<Value> {
    let all_items = state.core.list_library(None, 10_000).unwrap_or_default();
    let total = all_items.len();
    let offset = q.offset.unwrap_or(0).min(total);
    let limit = q.limit.unwrap_or(2000).clamp(1, 10_000);
    let has_more = offset.saturating_add(limit) < total;
    let mut items: Vec<WebMediaCard> = all_items
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(media_item_to_card)
        .collect();
    // Auto-scrape up to 8 local/WebDAV/AList library items missing posters so they match flagship UI
    let need_idxs: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, c)| c.poster_url.is_none()&&!mount_registry::remote_media_id(&c.id))
        .map(|(i, _)| i)
        .take(8)
        .collect();
    if !need_idxs.is_empty() {
        let futs = need_idxs.into_iter().map(|idx| {
            let st = state.clone();
            let card = items[idx].clone();
            async move {
                let meta = resolve_universal_with_catalog(
                    &st,
                    premium_sources::ResolveMediaInput {
                        id: card.id.clone(),
                        raw_title: card.title.clone(),
                        file_name: card.title.clone(),
                        source_kind: card.source_label.clone(),
                        ..Default::default()
                    },
                )
                .await;
                (idx, meta)
            }
        });
        for (idx, meta) in futures_util::future::join_all(futs).await {
            if let Some(slot) = items.get_mut(idx) {
                if !meta.title.trim().is_empty() {
                    slot.title = meta.title;
                }
                if slot.poster_url.is_none() {
                    slot.poster_url = meta.poster_url;
                }
                if slot.backdrop_url.is_none() {
                    slot.backdrop_url = meta.backdrop_url;
                }
                if slot.rating.is_none() {
                    slot.rating = meta.rating;
                }
                if slot.year.is_none() {
                    slot.year = meta.year;
                }
                if slot.genres.is_empty() {
                    slot.genres = meta.genres;
                }
                if !meta.spec_badges.is_empty() {
                    slot.source_label = meta.spec_badges.join(" · ");
                }
            }
        }
    }
    let addons = state.addons.read().map(|g| g.clone()).unwrap_or_default();
    let mut sources = state
        .mounted_sources
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    for entry in mounted_library::list_snapshot(&state){sources.retain(|v|v["id"]!=entry["id"]);sources.push(entry);}
    let cache = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    let cache_policy = state.cache_policy.read().ok().map(|p| p.clone());
    Json(json!({
        "ok": true,
        "items": items,
        "total": total,
        "offset": offset,
        "limit": limit,
        "has_more": has_more,
        "addons": addons,
        "sources": sources,
        "cache": cache,
        "cache_policy": cache_policy
    }))
}

#[derive(Default,Deserialize)]
struct ScanOptions {
    include_subfolders: Option<bool>, max_depth: Option<usize>, max_pages: Option<usize>,
    max_entries: Option<usize>, max_items: Option<usize>, deadline_ms: Option<u64>,
}
impl ScanOptions {
    fn policy(self, local:bool) -> core_sources::ScanPolicy {
        let mut p=if local {core_sources::ScanPolicy::local_default()} else {core_sources::ScanPolicy::default()};
        if let Some(v)=self.include_subfolders {p.include_subfolders=v; if v&&p.max_depth==0 {p.max_depth=4;}}
        if let Some(v)=self.max_depth {p.max_depth=v;}
        if let Some(v)=self.max_pages {p.max_pages=v;}
        if let Some(v)=self.max_entries {p.max_entries=v;}
        if let Some(v)=self.max_items {p.max_items=v;}
        if let Some(v)=self.deadline_ms {p.deadline_ms=v;}
        p.bounded()
    }
}
fn scan_response(report:core_sources::ScanReport, with_items:bool)->Value {
    let ok=report.state!=core_sources::ScanState::Unavailable;
    let mut v=json!({"ok":ok,"count":report.items.len(),"scan_status":report.state,"partial":report.state==core_sources::ScanState::Partial,
        "issue_counts":report.issue_counts,"raw_entries":report.raw_entries,"pages":report.pages,"directories":report.directories,"scan_policy":report.policy});
    if with_items {v["items"]=json!(report.items.into_iter().map(media_item_to_card).collect::<Vec<_>>());}
    if !ok {v["error"]=json!("目录不可用，已保留旧入库记录");}
    v
}
fn record_mounted_scan(state:&AppState,sid:&str,kind:&str,label:String,scan_state:core_sources::ScanState) {
    if scan_state==core_sources::ScanState::Unavailable{return;}
    if let Ok(mut list)=state.mounted_sources.write() {
        list.retain(|item|item["id"].as_str()!=Some(sid));
        list.push(json!({"id":sid,"kind":kind,"label":label,"status":if scan_state==core_sources::ScanState::Partial{"部分扫描"}else{"已扫描"}}));
    }
}
#[derive(Deserialize)]
struct ScanLocalReq {
    path: String,
    #[serde(default)]
    is_smb: bool,
    #[serde(flatten)]
    options: ScanOptions,
}
async fn api_scan_local(State(state): State<AppState>,Json(req): Json<ScanLocalReq>)->Json<Value>{
    let sid=if req.is_smb {"smb:nas"}else{"local:disk"};
    let kind=if req.is_smb{"smb"}else{"local"};
    match state.core.scan_local_or_smb_report(sid,&req.path,req.is_smb,req.options.policy(true)).await {
        Ok(report)=>{
            record_mounted_scan(&state,sid,kind,format!("{} · {} ({} 部)",if req.is_smb{"NAS SMB"}else{"本地目录"},req.path,report.items.len()),report.state);
            Json(scan_response(report,true))
        },
        Err(_)=>Json(json!({"ok":false,"error":"扫描配置或入库失败，未主动删除旧记录"})),
    }
}
#[derive(Deserialize)]
struct ScanRemoteReq {
    kind:String, base_url:String, username:Option<String>, password:Option<String>, user_id:Option<String>, token:Option<String>, root_path:Option<String>,
    mount_id:Option<String>, mount_new:Option<bool>, account_profile:Option<String>, confirm_same_account:Option<bool>,
    #[serde(flatten)]
    options:ScanOptions,
}
async fn api_scan_remote(State(state):State<AppState>,Json(req):Json<ScanRemoteReq>)->Json<Value>{mounted_library::scan(state,req).await}

#[derive(Deserialize)]
struct InstallAddonReq {
    input: String,
}

async fn api_install_stremio(
    State(state): State<AppState>,
    Json(req): Json<InstallAddonReq>,
) -> Json<Value> {
    let trimmed = req.input.trim();
    let res = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        state.core.fetch_stremio_manifest_url(trimmed).await
    } else {
        state.core.parse_stremio_manifest_raw(trimmed)
    };
    match res {
        Ok(manifest) => {
            let entry = json!({
                "id": manifest.id,
                "name": manifest.name,
                "version": manifest.version,
                "url": if trimmed.starts_with("http") { trimmed } else { "inline-json" },
                "protocol": if manifest.x_cinema.is_some() { "xCinema 超集协议" } else { "标准 Stremio 协议" }
            });
            if let Ok(mut list) = state.addons.write() {
                if !list.iter().any(|x| x["id"] == entry["id"]) {
                    list.push(entry.clone());
                }
            }
            Json(json!({ "ok": true, "manifest": manifest, "entry": entry }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct SyncReq {
    webdav_url: String,
    username: Option<String>,
    password: Option<String>,
    companion_url: Option<String>,
}

async fn api_run_sync(State(state): State<AppState>, Json(req): Json<SyncReq>) -> Json<Value> {
    let base_url = req.webdav_url.trim().trim_end_matches('/').to_string();
    if base_url.is_empty() {
        return Json(json!({ "ok": false, "error": "请输入 WebDAV 同步地址" }));
    }
    let _sync = state.webdav_sync.lock().await;
    // Persist WebDAV config in local SQLite so users never have to re-type credentials.
    let mut cfg = load_webdav_sync_config(&state);
    if let Some(obj) = cfg.as_object_mut() {
        obj.insert("webdav_url".into(), json!(base_url));
        obj.insert("username".into(), json!(req.username.as_deref().unwrap_or("")));
        obj.insert("password".into(), json!(req.password.as_deref().unwrap_or("")));
        obj.insert(
            "companion_url".into(),
            json!(req.companion_url.as_deref().unwrap_or("")),
        );
    }
    let _ = state.core.set_setting(WEBDAV_SYNC_CONFIG_KEY, &cfg);

    // 1. Run core HLC oplog sync (best-effort if server doesn't support PROPFIND yet).
    let oplog_res = state
        .core
        .run_webdav_oplog_sync(
            &base_url,
            req.username.clone(),
            req.password.clone(),
            vec!["ios-primary".into(), "android-primary".into()],
            req.companion_url.clone().filter(|s| !s.trim().is_empty()),
            None,
        )
        .await;

    // 2. Sync compact JSON snapshot (`biro-user-state.json`) so watch history, favorites,
    //    and preferences merge cleanly across Windows / Android / iOS on any WebDAV (Jianguoyun/Alist/NAS).
    let snap_url = format!("{base_url}/biro-user-state.json");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap_or_default();
    let merged = match sync_library_snapshot(&state, &client, &snap_url, &req).await {
        Ok(v) => v,
        Err(e) => return Json(json!({"ok": false, "error": e})),
    };

    // A separate v2 snapshot is essential: older releases only rewrite
    // biro-user-state.json, so absence of their unknown fields cannot erase
    // episode revisions or tombstones for current devices.
    let episode_url = format!("{base_url}/biro-episode-progress-v2.json");
    let episodes = match sync_episode_progress_snapshot(&state, &client, &episode_url, &req).await {
        Ok(items) => items,
        Err(error) => return Json(json!({"ok":false,"error":error,"library_synced":true,"episode_progress_synced":false,"state":merged})),
    };
    Json(json!({
        "ok": true,
        "state": merged,
        "episode_progress_synced": true,
        "episode_progress_count": episodes,
        "oplog_synced": oplog_res.is_ok(),
        "report": oplog_res.ok(),
    }))
}

// Serialize only local read/modify/write operations. Never block favorite clicks during HTTP.
async fn sync_library_snapshot(
    state: &AppState, client: &Client, url: &str, req: &SyncReq,
) -> Result<Value, String> {
    let auth = |request: reqwest::RequestBuilder| match req.username.as_deref().filter(|s| !s.is_empty()) {
        Some(user) => request.basic_auth(user, req.password.as_deref()),
        None => request,
    };
    for _ in 0..4 {
        let response = auth(client.get(url)).header(header::CACHE_CONTROL, "no-cache")
            .send().await.map_err(|e| format!("连接 WebDAV 失败：{e}"))?;
        let mut put = auth(client.put(url));
        let remote = match response.status() {
            StatusCode::NOT_FOUND => {
                put = put.header(header::IF_NONE_MATCH, "*");
                None
            }
            status if status.is_success() => {
                let tag=single_strong_dav_etag(response.headers()).ok_or("WebDAV 未返回强 ETag，为防止覆盖其他设备的收藏，已停止写入")?;
                put = put.header(header::IF_MATCH, tag);
                let value = response.json::<Value>().await.map_err(|_| "WebDAV 快照读取失败，已停止覆盖")?;
                if !favorites::valid(&value) {
                    return Err("WebDAV 收藏格式错误，已停止覆盖".into());
                }
                Some(value)
            }
            status => return Err(format!("WebDAV 拉取失败（HTTP {status}），请检查地址/应用密码")),
        };
        let merged = {
            let _write = state.library_write.lock().await;
            let current = read_library_for_update(state)?;
            if let Some(snapshot) = remote {
                let merged = merge_user_library_states(&current, &snapshot);
                state.core.set_setting(USER_LIBRARY_STATE_KEY, &merged).map_err(|e| e.to_string())?;
                merged
            } else {
                current
            }
        };
        let result = put.json(&merged).send().await.map_err(|e| format!("WebDAV 写入失败：{e}"))?;
        if result.status() == StatusCode::PRECONDITION_FAILED {
            continue;
        }
        if !result.status().is_success() {
            return Err(format!("WebDAV 写入失败（HTTP {}），请确认目录存在且有写入权限", result.status()));
        }
        let latest = read_library_for_update(state)?;
        if latest["favoriteVersions"] == merged["favoriteVersions"] && latest["favorites"] == merged["favorites"] {
            return Ok(latest);
        }
        // A user changed a favorite during PUT. Publish it before claiming success.
    }
    Err("收藏同步期间数据持续变动，请稍后重试".into())
}

fn single_strong_dav_etag(headers:&HeaderMap)->Option<&HeaderValue>{
    let mut values=headers.get_all(header::ETAG).iter();
    let tag=values.next()?;
    if values.next().is_some(){return None;}
    let b=tag.as_bytes();
    // RFC 9110 entity-tag = [weak] DQUOTE *etagc DQUOTE. Only a single
    // strong opaque tag is suitable for our compare-and-swap PUT.
    if b.len()<2||b[0]!=b'"'||b[b.len()-1]!=b'"'{return None;}
    b[1..b.len()-1].iter().all(|&c|c==0x21||(0x23..=0x7e).contains(&c)||c>=0x80).then_some(tag)
}
#[cfg(test)]
#[test]
fn single_dav_etag_rejects_invalid_or_duplicate_validators(){
    let mut h=HeaderMap::new();
    for invalid in [r#"W/"v1""#,r#""a", "b""#,r#""a b""#,"*","\"a\tb\""]{
        if let Ok(value)=HeaderValue::from_str(invalid){
            h.insert(header::ETAG,value);
            assert!(single_strong_dav_etag(&h).is_none());
        }
    }
    h.insert(header::ETAG,HeaderValue::from_static(r#""a,b!#""#));
    assert!(single_strong_dav_etag(&h).is_some());
    h.append(header::ETAG,HeaderValue::from_static(r#""another""#));
    assert!(single_strong_dav_etag(&h).is_none());
    h.remove(header::ETAG);assert!(single_strong_dav_etag(&h).is_none());
}
// A complete, ordered revision set including tombstones survives clients
// which know only legacy user state snapshots.
type EpisodeRecord = core_storage::episode_progress::EpisodeProgressRecord;
fn sort_episode_records(items: &mut [EpisodeRecord]) {
    items.sort_by(|a,b| (&a.input.media_id, &a.input.episode_id).cmp(&(&b.input.media_id, &b.input.episode_id)));
}
async fn sync_episode_progress_snapshot(state: &AppState, client: &Client, url: &str, req: &SyncReq) -> Result<usize, String> {
    const MAX_SNAPSHOT: usize = 16 * 1024 * 1024;
    let auth = |request: reqwest::RequestBuilder| match req.username.as_deref().filter(|s| !s.is_empty()) {
        Some(user) => request.basic_auth(user, req.password.as_deref()),
        None => request,
    };
    for _ in 0..4 {
        let mut response = auth(client.get(url)).header(header::CACHE_CONTROL, "no-cache")
            .send().await.map_err(|e| format!("逐集进度同步读取失败：{e}"))?;
        let missing = response.status() == StatusCode::NOT_FOUND;
        if !missing && !response.status().is_success() {
            return Err(format!("逐集进度同步读取失败：HTTP {}", response.status()));
        }
        let tag=single_strong_dav_etag(response.headers()).cloned();
        let mut remote: Vec<EpisodeRecord> = Vec::new();
        if !missing {
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
                if chunk.len() > MAX_SNAPSHOT.saturating_sub(body.len()) {
                    return Err("逐集快照超出安全大小限制，已停止覆盖".into());
                }
                body.extend_from_slice(&chunk);
            }
            let snapshot: Value = serde_json::from_slice(&body).map_err(|_| "逐集快照 JSON 损坏，已停止覆盖")?;
            if snapshot["version"] != 2 { return Err("逐集快照版本不受支持，已停止覆盖".into()); }
            remote = serde_json::from_value(snapshot["episodeProgress"].clone())
                .map_err(|_| "逐集进度格式错误，已停止覆盖")?;
            sort_episode_records(&mut remote);
            if remote.windows(2).any(|pair| pair[0].input.media_id == pair[1].input.media_id && pair[0].input.episode_id == pair[1].input.episode_id) {
                return Err("逐集快照存在重复媒体/分集标识，已停止覆盖".into());
            }
            state.core.merge_episode_progress_records(remote.clone()).map_err(|e| e.to_string())?;
        }
        let mut outgoing = state.core.list_episode_progress(None).map_err(|e| e.to_string())?;
        sort_episode_records(&mut outgoing);
        // No-op sync does not create empty files or require that old DAV
        // servers return validators for resources we will not modify.
        if remote == outgoing {
            let mut check = state.core.list_episode_progress(None).map_err(|e| e.to_string())?;
            sort_episode_records(&mut check);
            if check == outgoing { return Ok(outgoing.len()); }
            continue;
        }
        let put = if missing {
            auth(client.put(url)).header(header::IF_NONE_MATCH, "*")
        } else {
            auth(client.put(url)).header(header::IF_MATCH, tag.ok_or("逐集进度服务器无强 ETag，已停止覆盖")?)
        };
        let bytes = serde_json::to_vec(&json!({"version":2,"episodeProgress":outgoing}))
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_SNAPSHOT { return Err("逐集进度快照太大，已保留本地数据".into()); }
        let result = put.header(header::CONTENT_TYPE, "application/json").body(bytes).send().await
            .map_err(|e| format!("逐集进度上传失败：{e}"))?;
        if result.status() == StatusCode::PRECONDITION_FAILED { continue; }
        if !result.status().is_success() { return Err(format!("逐集进度上传失败：HTTP {}", result.status())); }
        let mut latest = state.core.list_episode_progress(None).map_err(|e| e.to_string())?;
        sort_episode_records(&mut latest);
        if latest == outgoing { return Ok(latest.len()); }
    }
    Err("逐集进度同步期间持续变化，请稍后重试，本地数据已保留".into())
}

#[cfg(test)]
fn is_rfc1918_lan_v4(ip: std::net::Ipv4Addr) -> bool {
    core_casting::is_rfc1918_lan_v4(ip)
}

#[cfg(test)]
fn parse_ipconfig_preferred_lan_v4(output: &str) -> Option<String> {
    let mut best: Option<(i32, String)> = None;
    let mut current_score: i32 = 0;
    let mut skip_adapter = false;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // New adapter header starts at column 0 and ends with ':'
        if !raw_line.starts_with(' ') && !raw_line.starts_with('\t') && trimmed.ends_with(':') {
            let low = trimmed.to_ascii_lowercase();
            skip_adapter = [
                "vethernet", "wsl", "hyper-v", "mihomo", "clash", "wireguard", "tailscale",
                "zerotier", "vmware", "virtualbox", "bluetooth", "loopback", "tunnel", "tun", "tap",
            ]
            .iter()
            .any(|k| low.contains(k));
            current_score = if skip_adapter {
                -100
            } else if low.contains("wlan") || low.contains("wi-fi") || trimmed.contains("无线") {
                100
            } else if low.contains("ethernet") || trimmed.contains("以太网") {
                90
            } else {
                50
            };
            continue;
        }
        if skip_adapter {
            continue;
        }
        if raw_line.contains("IPv4") {
            if let Some((_, rhs)) = trimmed.split_once(':') {
                let candidate = rhs.trim().split('(').next().unwrap_or("").trim();
                if let Ok(ip) = candidate.parse::<std::net::Ipv4Addr>() {
                    if is_rfc1918_lan_v4(ip) {
                        let bonus = if ip.octets()[0] == 192 && ip.octets()[1] == 168 { 10 } else { 0 };
                        let score = current_score + bonus;
                        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                            best = Some((score, ip.to_string()));
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, ip)| ip)
}

fn detect_lan_ipv4() -> String {
    core_casting::preferred_lan_ipv4()
}

fn resolve_cast_lan_ipv4(requested: Option<&str>) -> String {
    if let Some(req_ip) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        if core_casting::list_physical_lan_ipv4s()
            .iter()
            .any(|iface| iface.ip == req_ip)
        {
            return req_ip.to_string();
        }
    }
    detect_lan_ipv4()
}

fn parse_dlna_device_xml(location: &str, xml: &str) -> (String, Option<String>) {
    core_casting::dlna::parse_device_description_xml(location, xml)
}

#[derive(Deserialize, Default)]
struct DiscoverDlnaQuery {
    #[serde(default)]
    hint_ips: Option<String>,
}

async fn api_discover_dlna(
    State(state): State<AppState>,
    Query(q): Query<DiscoverDlnaQuery>,
) -> Json<Value> {
    let lan_ips = core_casting::list_physical_lan_ipv4s();
    let lan_ip = lan_ips
        .first()
        .map(|i| i.ip.clone())
        .unwrap_or_else(detect_lan_ipv4);
    let hint_ips: Vec<std::net::Ipv4Addr> = q
        .hint_ips
        .as_deref()
        .unwrap_or("")
        .split(',')
        .filter_map(|s| s.trim().parse::<std::net::Ipv4Addr>().ok())
        .filter(|ip| core_casting::is_rfc1918_lan_v4(*ip))
        .take(16)
        .collect();
    // Use 2800ms (>= UPnP MX:2 + 300ms round-2 stagger + LAN jitter) + optional Unicast SSDP probes for Bonjour-discovered TVs.
    let ssdp_report = state
        .core
        .discover_dlna_with_diagnostics(2800, &hint_ips)
        .await
        .unwrap_or_default();
    let lan_http = state.lan_http.clone();

    let mut dlna_futs = Vec::new();
    for (usn, location) in ssdp_report.locations {
        let http = lan_http.clone();
        dlna_futs.push(async move {
            let resp = http.get(&location).send().await.ok()?;
            let bytes = media_security::bounded_bytes(resp, 512 * 1024).await?;
            let xml = String::from_utf8(bytes).ok()?;
            let (friendly, control_url) = parse_dlna_device_xml(&location, &xml);
            let control_url = control_url?;
            Some(json!({
                "usn": usn,
                "friendly_name": friendly,
                "location": location,
                "control_url": control_url,
                "has_av_transport": true,
            }))
        });
    }
    let dlna: Vec<Value> = futures_util::future::join_all(dlna_futs)
        .await
        .into_iter()
        .flatten()
        .collect();
    let self_device_id = state.core.device_id().to_string();
    let peers: Vec<_> = state
        .core
        .discover_lan_handoff_peers(800)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.id != self_device_id)
        .collect();
    Json(json!({
        "ok": true,
        "lan_ip": lan_ip,
        "lan_ips": lan_ips,
        "dlna": dlna,
        "lan_peers": peers,
        "diagnostics": {
            "interfaces_probed": ssdp_report.interfaces_probed,
            "multicast_blocked": ssdp_report.multicast_blocked,
            "send_errors": ssdp_report.send_errors,
        },
    }))
}

#[derive(Deserialize)]
struct CastPushReq {
    /// `"dlna"` | `"handoff"` | `"lan_url"` | `"airplay"`
    kind: String,
    #[serde(default)]
    control_url: String,
    #[serde(default)]
    endpoint: String,
    stream_url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    media_id: String,
    #[serde(default)]
    episode_id: Option<String>,
    #[serde(default)]
    selected_audio_track: Option<String>,
    #[serde(default)]
    selected_subtitle_track: Option<String>,
    #[serde(default)]
    position_sec: u64,
    #[serde(default)]
    use_proxy: bool,
    #[serde(default)]
    lan_ip: Option<String>,
}

/// Fast probe (<2.5s) checking whether a public remote media URL can be pulled directly by a TV
/// without custom anti-hotlink headers and without fake-image-prefixed MPEG-TS segments.
async fn probe_tv_direct_reachable(client: &reqwest::Client, raw_url: &str, is_hls: bool) -> bool {
    let deadline = Duration::from_millis(2400);
    if is_hls {
        let Ok(Ok(resp)) = tokio::time::timeout(deadline, client.get(raw_url).send()).await else {
            return false;
        };
        if !resp.status().is_success() {
            return false;
        }
        let final_url = resp.url().clone();
        let Ok(Some(bytes)) = tokio::time::timeout(
            Duration::from_millis(1800),
            media_security::bounded_bytes(resp, 128 * 1024),
        )
        .await
        else {
            return false;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return false;
        };
        if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
            return false;
        }
        // Check first non-comment URI: if it's a segment, verify it isn't blocked or fake-PNG disguised.
        let Some(first_uri) = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
        else {
            return true;
        };
        let Ok(seg_url) = final_url.join(first_uri) else {
            return false;
        };
        if seg_url.as_str().to_ascii_lowercase().contains(".m3u8") {
            // Master playlist pointing to variant playlist: check variant quickly.
            let Ok(Ok(vresp)) = tokio::time::timeout(
                Duration::from_millis(1800),
                client.get(seg_url.as_str()).send(),
            )
            .await
            else {
                return false;
            };
            if !vresp.status().is_success() {
                return false;
            }
            let v_final = vresp.url().clone();
            let Ok(Some(vbytes)) = tokio::time::timeout(
                Duration::from_millis(1600),
                media_security::bounded_bytes(vresp, 128 * 1024),
            )
            .await
            else {
                return false;
            };
            let Ok(vtext) = String::from_utf8(vbytes) else {
                return false;
            };
            let Some(v_seg) = vtext
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#'))
            else {
                return true;
            };
            let Ok(leaf_url) = v_final.join(v_seg) else {
                return false;
            };
            return probe_segment_clean_and_open(client, leaf_url.as_str()).await;
        }
        return probe_segment_clean_and_open(client, seg_url.as_str()).await;
    }

    let Ok(Ok(resp)) = tokio::time::timeout(
        deadline,
        client.get(raw_url).header(header::RANGE, "bytes=0-1023").send(),
    )
    .await
    else {
        return false;
    };
    resp.status().is_success()
}

async fn probe_segment_clean_and_open(client: &reqwest::Client, seg_url: &str) -> bool {
    let Ok(Ok(resp)) = tokio::time::timeout(
        Duration::from_millis(1800),
        client.get(seg_url).header(header::RANGE, "bytes=0-4095").send(),
    )
    .await
    else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let mut stream = resp.bytes_stream();
    let mut peek = Vec::with_capacity(4096);
    use futures_util::StreamExt;
    while peek.len() < 4096 {
        match tokio::time::timeout(Duration::from_millis(1200), stream.next()).await {
            Ok(Some(Ok(chunk))) => peek.extend_from_slice(&chunk),
            _ => break,
        }
    }
    if peek.is_empty() {
        return false;
    }
    // If segment is disguised with a fake PNG/JPEG/GIF/WebP header, TV cannot decode it directly -> must use LAN HLS proxy.
    strip_fake_image_ts_prefix(&peek).is_none()
}

fn should_cast_via_local_media_hop(target: &ProxiedTarget) -> bool {
    !target.redirect_header_domains.is_empty() || target.allow_public_mount_redirect
}

async fn api_cast_push(
    State(state): State<AppState>,
    Json(req): Json<CastPushReq>,
) -> Json<Value> {
    let lan_ip = resolve_cast_lan_ipv4(req.lan_ip.as_deref());
    let title = if req.title.trim().is_empty() {
        "Biro 影院投屏".to_string()
    } else {
        req.title.trim().to_string()
    };

    // Unwrap internal `/api/media/{token}` (including ?query or /remux|/transcode suffix) or `/api/hls-proxy?url=...`
    // back to the real upstream source + anti-hotlink headers so TVs never receive a 127.0.0.1 loopback URL.
    let mut raw_url = req.stream_url.trim().to_string();
    if let Ok(parsed_local) = Url::parse(&raw_url) {
        if matches!(parsed_local.host_str(), Some("127.0.0.1" | "localhost"))
            && parsed_local.port() == Some(state.server_port)
        {
            let mut rel = parsed_local.path().to_string();
            if let Some(q) = parsed_local.query() {
                rel.push('?');
                rel.push_str(q);
            }
            raw_url = rel;
        }
    }

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut protected_token = false;
    let mut is_hls_hint = false;
    let mut force_local_media_hop = false;

    if let Some(rest) = raw_url.strip_prefix("/api/media/") {
        let tok = rest
            .split(['?', '#', '/'])
            .next()
            .unwrap_or("")
            .trim();
        let target_opt = state
            .media_tokens
            .read()
            .ok()
            .and_then(|m| m.get(tok).cloned());
        let Some(target) = target_opt else {
            return Json(json!({"ok": false, "error": "媒体授权已失效，请重新播放后再投屏"}));
        };
        if !media_token_authority_current(&state, &target).await {
            return Json(json!({"ok": false, "error": "媒体来源授权已撤销"}));
        }
        target.touch();
        is_hls_hint = target.hls_hint || target.url_or_path.to_ascii_lowercase().contains(".m3u8");
        // Cloud-drive & OpenList tokens rely on cinema-server's cross-subdomain 302 header
        // preservation and DoH TUN fallback; route LocalCastProxy through /api/media/{tok}
        // so the TV still gets a clean LAN proxy URL without breaking CDN 302 auth.
        if should_cast_via_local_media_hop(&target) {
            raw_url = format!("http://127.0.0.1:{}/api/media/{}", state.server_port, tok);
            force_local_media_hop = true;
        } else {
            raw_url = target.url_or_path.clone();
            headers = target.headers.clone();
        }
        protected_token = true;
    } else if raw_url.starts_with("/api/hls-proxy?") {
        if let Ok(parsed) = Url::parse(&format!("http://127.0.0.1{raw_url}")) {
            if let Some((_, u)) = parsed.query_pairs().find(|(k, _)| k == "url") {
                raw_url = u.into_owned();
                is_hls_hint = true;
            }
        }
    }

    if raw_url.is_empty() {
        return Json(json!({ "ok": false, "error": "缺少可投屏的视频流地址" }));
    }
    if raw_url.starts_with("biro-hub://") {
        return Json(json!({ "ok": false, "error": "4K 网盘/磁力直链需先开始播放解析完成后再投屏" }));
    }

    let is_remote_http = raw_url.starts_with("http://") || raw_url.starts_with("https://");
    if !protected_token {
        if is_remote_http {
            let configured = is_safe_public_http_url(&raw_url, true)
                && configured_media_origin(&state, &raw_url).await;
            let public_safe = is_safe_public_http_url(&raw_url, false);
            let catalog_ok = public_safe
                && !catalog_media_authorized_sources(&state, &raw_url, None)
                    .await
                    .is_empty();
            let hub_ok = public_safe && state.hub.direct_media_grant(&raw_url).is_some();
            if !(configured || catalog_ok || hub_ok) {
                return Json(json!({"ok": false, "error": "未授权的视频来源"}));
            }
        } else {
            let Some(path) = allowed_indexed_local_path(&state, &raw_url) else {
                return Json(json!({"ok": false, "error": "本地媒体尚未扫描授权"}));
            };
            raw_url = path;
        }
    }

    let raw_path_lower = raw_url
        .split(['?', '#'])
        .next()
        .unwrap_or(&raw_url)
        .to_ascii_lowercase();
    let is_hls = is_hls_hint
        || raw_path_lower.ends_with(".m3u8")
        || raw_url.to_ascii_lowercase().contains(".m3u8");

    let mut needs_lan_proxy = req.use_proxy
        || force_local_media_hop
        || !is_remote_http
        || !headers.is_empty()
        || raw_url.contains("127.0.0.1")
        || raw_url.contains("localhost");

    // For AirPlay & DLNA HLS without explicit proxy, verify the TV can actually fetch the public stream
    // cleanly without anti-hotlink 403 or fake-PNG disguised MPEG-TS headers; auto-proxy if not.
    let mut proxy_reason = if force_local_media_hop {
        "cloud_drive_proxy"
    } else if req.use_proxy {
        "user_proxy"
    } else if !is_remote_http {
        "local_file"
    } else if !headers.is_empty() {
        "auth_headers"
    } else if needs_lan_proxy {
        "loopback_source"
    } else {
        "direct_public"
    };

    if !needs_lan_proxy && matches!(req.kind.as_str(), "airplay" | "dlna") {
        let direct_ok = probe_tv_direct_reachable(&state.public_media_http, &raw_url, is_hls).await;
        if !direct_ok {
            needs_lan_proxy = true;
            proxy_reason = "auto_proxy_compat";
        }
    }

    let make_candidate = |url_str: String, hdrs: &HashMap<String, String>| core_domain::StreamCandidate {
        id: format!("cast:{}", uuid::Uuid::new_v4().simple()),
        source_id: "cast".into(),
        source_kind: if url_str.starts_with("http://") || url_str.starts_with("https://") {
            core_domain::SourceKind::StremioAddon
        } else {
            core_domain::SourceKind::Local
        },
        label: title.clone(),
        url: url_str,
        headers: hdrs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        specs: MediaSpecs::default(),
        subtitles: vec![],
        danmaku: None,
        skip_segments: vec![],
        measured_ttfb_ms: None,
    };

    let target_url = if needs_lan_proxy {
        let candidate = make_candidate(raw_url.clone(), &headers);
        let reg_res = if is_hls && is_remote_http {
            state
                .core
                .ensure_cast_hls_proxy(SocketAddr::from(([0, 0, 0, 0], 0)), &lan_ip, candidate, true)
                .await
        } else {
            state
                .core
                .ensure_cast_proxy(SocketAddr::from(([0, 0, 0, 0], 0)), &lan_ip, candidate)
                .await
        };
        match reg_res {
            Ok((_tok, proxy_url)) => proxy_url,
            Err(e) => {
                return Json(json!({ "ok": false, "error": format!("启动局域网投屏代理失败: {e}") }));
            }
        }
    } else {
        raw_url.clone()
    };

    match req.kind.as_str() {
        "airplay" => Json(json!({
            "ok": true,
            "mode": "airplay",
            "url": target_url,
            "lan_play_url": target_url,
            "lan_ip": lan_ip,
            "proxied": needs_lan_proxy,
            "is_hls": is_hls,
            "reason": proxy_reason,
        })),
        "dlna" => {
            if req.control_url.trim().is_empty() {
                return Json(json!({ "ok": false, "error": "该设备缺少 DLNA AVTransport 控制地址" }));
            }
            match state
                .core
                .cast_to_dlna(req.control_url.trim(), &target_url, &title)
                .await
            {
                Ok(()) => {
                    if req.position_sec > 5 {
                        if let Some(ctrl) = state.dlna_ctrl.as_ref() {
                            let _ = ctrl.seek(req.control_url.trim(), req.position_sec).await;
                        }
                    }
                    Json(json!({
                        "ok": true,
                        "mode": "dlna",
                        "lan_play_url": target_url,
                        "proxied": needs_lan_proxy,
                        "is_hls": is_hls,
                        "reason": proxy_reason,
                    }))
                }
                Err(e) => Json(json!({ "ok": false, "error": format!("DLNA 推送失败: {e}") })),
            }
        }
        "handoff" => {
            if req.endpoint.trim().is_empty() {
                return Json(json!({ "ok": false, "error": "缺少目标接力设备地址" }));
            }
            let payload = core_casting::handoff::HandoffPayload {
                protocol_version: 1,
                sender_device_id: state.core.device_id().into(),
                media_id: if req.media_id.is_empty() { "handoff".into() } else { req.media_id },
                title: title.clone(),
                candidate: make_candidate(target_url.clone(), &HashMap::new()),
                position_ms: req.position_sec.saturating_mul(1000),
                selected_audio_track: req.selected_audio_track,
                selected_subtitle_track: req.selected_subtitle_track,
                episode_id: req.episode_id,
                handoff_id: Some(uuid::Uuid::new_v4().to_string()),
            };
            match state.core.send_handoff(req.endpoint.trim(), &payload).await {
                Ok(()) => Json(json!({ "ok": true, "mode": "handoff", "lan_play_url": target_url })),
                Err(e) => Json(json!({ "ok": false, "error": format!("局域网接力失败: {e}") })),
            }
        }
        _ => Json(json!({
            "ok": true,
            "mode": "lan_url",
            "lan_ip": lan_ip,
            "lan_play_url": target_url,
            "proxied": needs_lan_proxy,
            "is_hls": is_hls,
            "reason": proxy_reason,
        })),
    }
}

#[derive(Deserialize)]
struct CastControlReq {
    control_url: String,
    action: String,
    #[serde(default)]
    position_sec: u64,
}

async fn api_cast_control(
    State(state): State<AppState>,
    Json(req): Json<CastControlReq>,
) -> Json<Value> {
    let Some(ctrl) = state.dlna_ctrl.as_ref() else {
        return Json(json!({ "ok": false, "error": "DLNA 控制器初始化失败" }));
    };
    let res: Result<Value, String> = match req.action.as_str() {
        "seek" => ctrl
            .seek(req.control_url.trim(), req.position_sec)
            .await
            .map(|_| json!({}))
            .map_err(|e| e.to_string()),
        "position" => ctrl
            .get_position(req.control_url.trim())
            .await
            .map(|p| json!(p))
            .map_err(|e| e.to_string()),
        "play" => ctrl.play(req.control_url.trim()).await.map(|_| json!({})).map_err(|e| e.to_string()),
        "pause" => ctrl.pause(req.control_url.trim()).await.map(|_| json!({})).map_err(|e| e.to_string()),
        "stop" => ctrl.stop(req.control_url.trim()).await.map(|_| json!({})).map_err(|e| e.to_string()),
        "transport" => ctrl.get_transport_state(req.control_url.trim()).await.map(|value| json!({"transport_state":value})).map_err(|e| e.to_string()),
        _ => Err(format!("unsupported action: {}", req.action)),
    };
    match res {
        Ok(data) => Json(json!({ "ok": true, "data": data })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

async fn api_cast_handoff_pending(State(state): State<AppState>) -> Json<Value> {
    match state.core.peek_incoming_handoff() {
        Ok(payload) => {
            if let Some(ref p) = payload {
                admit_handoff_url(&state, &p.candidate.url);
            }
            Json(json!({"ok":true,"handoff":payload}))
        }
        Err(error) => Json(json!({"ok":false,"error":error.to_string()})),
    }
}

#[derive(Deserialize)]
struct CastHandoffAckReq { handoff_id: String }

async fn api_cast_handoff_ack(State(state): State<AppState>, Json(req): Json<CastHandoffAckReq>) -> Json<Value> {
    match state.core.acknowledge_incoming_handoff(&req.handoff_id) {
        Ok(acknowledged) => Json(json!({"ok":true,"acknowledged":acknowledged})),
        Err(error) => Json(json!({"ok":false,"error":error.to_string()})),
    }
}

async fn api_packs_list(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "packs": state.packs.list_status(),
        "mirrors": state.packs.last_mirror_probes(),
        "config": state.packs.get_config(),
        "ai_status": build_ai_status_value(&state),
    }))
}

fn build_ai_status_value(state: &AppState) -> Value {
    // A status poll is not an executable lookup. Present the last verified
    // deployment, keeping execution-time full hash/path checks in actual routes.
    let mut hints=state.packs.deployment_ai_hints();
    let hw=state.core.hardware_profile().unwrap_or_default();
    hints.vram_mb=hw.vram_mb;
    hints.is_discrete_gpu=hw.is_discrete_gpu;
    hints.gpu_name=hw.gpu_name;
    let cached_encoders=hints.ffmpeg_path.as_deref().and_then(cached_ffmpeg_hw_encoders);
    hints.ffmpeg_hw_encoders=cached_encoders.clone().unwrap_or_default();
    let mut value=state.ai_gpu.status_json(hints);
    value["runtime_evidence"]=json!("session_verified_deployment");
    value["execution_recheck_required"]=json!(true);
    value["ffmpeg_encoder_probe"]=json!(if cached_encoders.is_some(){"previous_execution"}else{"not_probed"});
    value
}

// Accept an exact generated Biro root-media token, never a user-controlled
// FFmpeg path, protocol, arbitrary URL, child key or alternate API endpoint.
fn whisper_media_token(raw:&str,port:u16)->Option<&str>{
    if port==0{return None;}
    let absolute=format!("http://127.0.0.1:{port}/api/media/");
    let token=raw.strip_prefix("/api/media/").or_else(||raw.strip_prefix(&absolute))?;
    (token.len()==64&&token.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))).then_some(token)
}
async fn whisper_authorized_proxy(state:&AppState,raw:&str)->Option<String>{
    let token=whisper_media_token(raw,state.server_port)?;
    let mut target=state.media_tokens.read().ok()?.get(token)?.clone();
    // ASR source time is canonical. Never silently transcribe a cleaned timeline.
    if target.clean_authorized_markers{return None;}
    let explicitly_scoped=target.local_media_id.is_some()||target.mount_grant.is_some()
        ||!target.catalog_sources.is_empty()||target.configured_origin_required||target.hub_grant.is_some();
    if !explicitly_scoped{
        // Older internal Hub proxy tokens did not carry an issuer. Reattach only
        // a current explicit source grant, not a broad public-host allowance.
        if !is_safe_public_http_url(&target.url_or_path,true){return None;}
        let grant=state.hub.direct_media_grant(&target.url_or_path);
        let configured=configured_media_origin(state,&target.url_or_path).await;
        if grant.is_none()&&!configured{return None;}
        let mut map=state.media_tokens.write().ok()?;
        let current=map.get_mut(token)?;
        if current.url_or_path!=target.url_or_path||current.created_at!=target.created_at||current.clean_authorized_markers{return None;}
        current.hub_grant=grant;current.configured_origin_required=configured;
        target=current.clone();
    }
    if !media_token_authority_current(state,&target).await{return None;}
    Some(format!("http://127.0.0.1:{}/api/media/{token}",state.server_port))
}

async fn api_whisper_sub_start(
    State(state): State<AppState>,
    Json(mut req): Json<whisper_sub::WhisperSubStartReq>,
) -> Json<Value> {
    let Some(proxy)=whisper_authorized_proxy(&state,&req.stream_url).await else{
        return Json(json!({"ok":false,"code":"media_not_authorized","error":"请先播放当前已授权原始媒体；不允许外部地址或未知时轴"}));
    };
    req.stream_url=proxy.clone();
    // Cheap installed-session hints only improve the missing-pack UX. They
    // never grant runtime authority and are followed by full seal checks.
    let hints=state.packs.deployment_ai_hints();
    if hints.ffmpeg_path.is_none(){return Json(json!({"ok":false,"need_pack":"ffmpeg-core","error":"请先安装并核验 FFmpeg"}));}
    if !hints.whisper_ready{return Json(json!({"ok":false,"need_pack":"whisper-ai-sub","error":"请先安装并核验 Whisper 本地字幕组件"}));}
    let check_state=state.clone();
    let job=state.whisper.start_verified_job(state.http.clone(),req,move |cancelled|async move{
        let tool_state=check_state.clone();let flag=cancelled.clone();
        let tools=tokio::task::spawn_blocking(move||->Result<(PathBuf,PathBuf,PathBuf),String>{
            use std::sync::atomic::Ordering;
            if flag.load(Ordering::Acquire){return Err("字幕作业已取消".into());}
            let ffmpeg=find_ffmpeg_exe(&tool_state).ok_or_else(||"FFmpeg 安全核验失败，请重新校验扩展包".to_string())?;
            if flag.load(Ordering::Acquire){return Err("字幕作业已取消".into());}
            let cli=tool_state.packs.find_whisper_cli().ok_or_else(||"Whisper CLI 安全核验失败，请重新校验扩展包".to_string())?;
            if flag.load(Ordering::Acquire){return Err("字幕作业已取消".into());}
            let model=tool_state.packs.find_whisper_model().ok_or_else(||"Whisper 模型安全核验失败，请重新校验扩展包".to_string())?;
            Ok((ffmpeg,cli,model))
        }).await.map_err(|_|"字幕安全核验工作线程失败".to_string())??;
        if cancelled.load(std::sync::atomic::Ordering::Acquire){return Err("字幕作业已取消".into());}
        if whisper_authorized_proxy(&check_state,&proxy).await.as_deref()!=Some(proxy.as_str()){
            return Err("当前原始媒体授权已撤销，未启动字幕工具".into());
        }
        Ok(tools)
    });
    Json(json!({"ok":job.status!="failed","error":job.error.clone(),"job":job}))
}

#[cfg(test)]
mod whisper_media_authority_tests{
    use super::*;
    #[test]
    fn only_exact_current_loopback_root_token_is_admitted(){
        let token="a123".repeat(16);
        let relative=format!("/api/media/{token}");
        let absolute=format!("http://127.0.0.1:12345{relative}");
        assert_eq!(whisper_media_token(&relative,12345),Some(token.as_str()));
        assert_eq!(whisper_media_token(&absolute,12345),Some(token.as_str()));
        for bad in [format!("{relative}?sub=child"),format!("{relative}/remux"),format!("{relative}#x"),
            format!("http://127.0.0.1:12346{relative}"),format!("https://127.0.0.1:12345{relative}"),
            format!("http://example.invalid{relative}"),format!("http://localhost:12345{relative}"),
            format!("//127.0.0.1:12345{relative}"),"file:///OWNED-fixture.mp4".into(),"concat:fixture".into(),
            "/api/settings".into(),format!("{relative}%2fwrong"),format!("/api/media/{}",token.to_ascii_uppercase())]{
            assert!(whisper_media_token(&bad,12345).is_none(),"invalid token input admitted");
        }
        assert!(whisper_media_token(&relative,0).is_none());
    }
}

#[derive(Deserialize)]
struct WhisperCancelReq { job_id: String }

async fn api_whisper_sub_cancel(State(state): State<AppState>, Json(req): Json<WhisperCancelReq>) -> Json<Value> {
    let cancelled = state.whisper.cancel_job(&req.job_id);
    Json(json!({"ok":cancelled,"cancelled":cancelled}))
}

async fn api_whisper_sub_status(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
) -> Json<Value> {
    match state.whisper.get_job(&job_id) {
        Some(job) => Json(json!({ "ok": true, "job": job })),
        None => Json(json!({ "ok": false, "error": "未找到字幕生成任务" })),
    }
}

async fn api_whisper_sub_vtt(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
) -> Response {
    match state.whisper.get_job(&job_id).and_then(|j| j.vtt) {
        Some(vtt) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/vtt; charset=utf-8")],
            vtt,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "subtitle not ready").into_response(),
    }
}

async fn api_hw_decode_caps() -> Json<Value> {
    let matrix = tokio::task::spawn_blocking(core_hw::probe_hardware_decode_matrix)
        .await
        .unwrap_or_else(|_| core_hw::probe_hardware_decode_matrix());
    Json(json!({
        "ok": true,
        "matrix": matrix,
    }))
}

async fn api_ai_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "ai": build_ai_status_value(&state),
        "native_player": state.native_mpv.status(),
    }))
}

#[derive(Deserialize)]
struct LamaInpaintReq {
    image_b64: String,
    boxes: Vec<ai_engine::NormalizedMaskBox>,
    #[serde(default)]
    mask_b64: Option<String>,
    #[serde(default = "default_lama_dilate")]
    dilate_px: u32,
    #[serde(default = "default_lama_feather")]
    feather_px: u32,
    #[serde(default)]
    opaque_box: bool,
    #[serde(default)]
    engine: Option<String>,
}

fn default_lama_dilate() -> u32 {
    3
}

fn default_lama_feather() -> u32 {
    4
}

async fn api_ai_lama_inpaint(
    State(_state): State<AppState>,
    Json(_req): Json<LamaInpaintReq>,
) -> Json<Value> {
    Json(json!({
        "ok": false,
        "retired": true,
        "error": "实时 AI 去水印已下线，请使用零拷贝原生逆混合（alpha_deblend_purify.glsl）或 16-bit 无损导出",
    }))
}

async fn api_native_player_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "status": state.native_mpv.status(),
        "ai": build_ai_status_value(&state),
    }))
}

async fn api_native_player_events(
    State(state): State<AppState>,
) -> axum::response::sse::Sse<
    impl futures_util::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>,
> {
    use axum::response::sse::{Event, KeepAlive, Sse};
    let rx = native_mpv::subscribe_live_events();
    let stream = futures_util::stream::unfold((state, rx, true), |(st, mut rx, first)| async move {
        if !first {
            // Coalesce bursty mpv property-change notifications at ~120ms min cadence
            // while waking immediately when idle, with a 1500ms safety heartbeat.
            let _ = tokio::time::timeout(Duration::from_millis(1500), rx.recv()).await;
            tokio::time::sleep(Duration::from_millis(80)).await;
            while rx.try_recv().is_ok() {}
        }
        let live = st.native_mpv.live_state();
        let payload = serde_json::to_string(&json!({ "ok": true, "live": live }))
            .unwrap_or_else(|_| "{\"ok\":false}".to_string());
        Some((Ok(Event::default().event("live").data(payload)), (st, rx, false)))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
}

async fn api_native_player_live(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "live": state.native_mpv.live_state(),
    }))
}

async fn api_native_player_osd_dimensions(State(state): State<AppState>) -> Json<Value> {
    match state.native_mpv.query_osd_dimensions() {
        Some(dims) => Json(json!({ "ok": true, "osd_dimensions": dims })),
        None => Json(json!({ "ok": false, "osd_dimensions": Value::Null })),
    }
}

fn r73_mode_requested(sr:&str,interp:&str)->(bool,bool,bool,bool){
    (
        matches!(sr,"real_esrgan_onnx"|"apisr_onnx"),
        interp=="rife_v4_26_heavy",
        matches!(sr,"span_onnx"|"flagship"),
        matches!(interp,"rife_v4_25_lite"|"rife_60fps"|"rife_lite_half_scale"),
    )
}
// Real HD budget (up to 1080p landscape/portrait) to protect 6–8GB GPUs from 4K OOM.
fn r73_live_budget(size:Option<(u32,u32)>)->bool{
    size.is_some_and(|(w,h)|w>0&&h>0&&w.max(h)<=1920&&w.min(h)<=1080)
}
#[cfg(test)]
#[test]
fn r73_live_budget_is_measured_fail_closed_and_orientation_aware(){
    assert!(r73_live_budget(Some((320,180))));
    assert!(r73_live_budget(Some((1280,720))));
    assert!(r73_live_budget(Some((1920,1080))));
    assert!(r73_live_budget(Some((1080,1920))));
    for size in [None,Some((0,180)),Some((2560,1440)),Some((3840,2160))]{
        assert!(!r73_live_budget(size));
    }
}

fn r73_live_request_denial(sr:&str,interp:&str,size:Option<(u32,u32)>,_manual_animation:bool)->Option<&'static str>{
    let (apisr,heavy,span,lite)=r73_mode_requested(sr,interp);
    let wants_ai = apisr || heavy || span || lite || packs::artcnn_dml_id(sr).is_some();
    if !wants_ai { return None; }
    if let Some((w,h)) = size {
        if w == 0 || h == 0 || w.max(h) > 1920 || w.min(h) > 1080 {
            return Some("当前片源超过 1080p，为防止显存过载已自动保留原画");
        }
    }
    None
}
#[cfg(test)]#[test]fn native_vs_public_live_lock_preserves_original_source_and_no_mixed_model_bypass(){
    for i in ["rife_v4_26_heavy","rife_v4_25_lite","rife_60fps"]{
        assert!(r73_live_request_denial("off",i,Some((1920,1080)),false).is_none());
        assert!(r73_live_request_denial("off",i,Some((3840,2160)),false).is_some());
    }
    for k in ["real_esrgan_onnx","apisr_onnx","span_onnx","artcnn_dml_c4f16","artcnn_dml_c4f32"]{
        assert!(r73_live_request_denial(k,"off",Some((1280,720)),false).is_none());
        assert!(r73_live_request_denial(k,"off",Some((1920,1080)),false).is_none());
        assert!(r73_live_request_denial(k,"off",Some((1080,1920)),false).is_none());
        assert!(r73_live_request_denial(k,"off",Some((3840,2160)),false).is_some());
    }
    assert!(r73_live_request_denial("off","off",None,false).is_none());
}
async fn verified_r73_paths(state:&AppState,sr:&str,interp:&str,size:Option<(u32,u32)>)->packs::DmlLaunchPaths{
    let (want_apisr,want_heavy,want_span,want_lite)=r73_mode_requested(sr,interp);
    let art=packs::artcnn_dml_id(sr);
    let budget=size.is_none() || r73_live_budget(size);
    if (!want_apisr&&!want_heavy&&!want_span&&!want_lite&&art.is_none())||!budget{return packs::DmlLaunchPaths::default();}
    let pack_mgr=state.packs.clone();
    tokio::task::spawn_blocking(move||pack_mgr.verified_dml_launch_paths(want_apisr,want_heavy,want_span,want_lite,art))
        .await.unwrap_or_default()
}

// Verified GPU-Next shader & RTX VSR modes are unlocked once native-mpv-gpu is sealed & active.
fn unverified_spatial_public_denial(sr:&str)->Option<&'static str> {
    match sr {
        "animejanai_onnx" | "anime_janai_onnx" => Some("AnimeJaNai 模型因开源协议限制暂不随通用包分发"),
        _ => None,
    }
}
#[cfg(test)]
#[test]
fn unverified_public_spatial_modes_denied_preserving_other_modes(){
    assert!(unverified_spatial_public_denial("animejanai_onnx").is_some());
    for mode in ["off","fsr_easu","light","cas_light","rtx_vsr","art_cnn_c4_f16","art_cnn_c4_f32","cinema","anime4k_small","anime4k_medium","anime4k_large","anime","artcnn_dml_c4f16","artcnn_dml_c4f32","span_onnx","real_esrgan_onnx"]{
        assert!(unverified_spatial_public_denial(mode).is_none());
    }
}
// Browser proof-based overlays never use this unproved native uniform ROI.
// Exposing the shader for low-level diagnostics is not public authorization.
fn unverified_native_alpha_public_denial(alpha:Option<&native_mpv::AlphaPurifyParams>)->Option<&'static str>{
    alpha.filter(|p|p.enabled).map(|_|"原生局部校正尚未通过真实画质验证，保留原画。")
}
#[cfg(test)]
#[test]
fn public_native_alpha_requires_proof_not_uniform_enabled_flag(){
    assert!(unverified_native_alpha_public_denial(None).is_none());
    let mut params=native_mpv::AlphaPurifyParams::default();
    assert!(unverified_native_alpha_public_denial(Some(&params)).is_none());
    params.enabled=true;params.roi=[0.1,0.1,0.2,0.2];params.alpha=0.3;params.w_rgb=[1.0,1.0,1.0];
    assert!(unverified_native_alpha_public_denial(Some(&params)).is_some());
    params.alpha=0.0;assert!(unverified_native_alpha_public_denial(Some(&params)).is_some());
    params.enabled=false;assert!(unverified_native_alpha_public_denial(Some(&params)).is_none());
}
async fn api_native_player_launch(
    State(state): State<AppState>,
    Json(mut req): Json<native_mpv::NativeLaunchReq>,
) -> Json<Value> {
    if let Some(reason)=unverified_spatial_public_denial(&req.super_res){
        return Json(json!({"ok":false,"changed":false,"preserve_original":true,"error":reason}));
    }
    if let Some(reason)=unverified_native_alpha_public_denial(req.alpha_purify.as_ref()){
        return Json(json!({"ok":false,"changed":false,"preserve_original":true,"error":reason}));
    }
    let Some(expected_mpv) = state.packs.deployment_ai_hints().mpv_path else {
        return Json(json!({
            "ok": false,
            "need_pack": "native-mpv-gpu",
            "error": "原生 GPU-Next 内核尚未可信核验或运行目录已变化；请在扩展包核验安装，暂用浏览器播放",
        }));
    };

    // Native playback uses the same registered token/authorization as HTML,
    // not an arbitrary direct URL or local path supplied to mpv.
    let port=if state.server_port>0{state.server_port}else{8789};
    let request_path=req.stream_url.strip_prefix(&format!("http://127.0.0.1:{port}")).unwrap_or(&req.stream_url);
    let Some(token)=request_path.strip_prefix("/api/media/").filter(|t|t.len()==64&&t.bytes().all(|v|v.is_ascii_hexdigit()))else{
        return Json(json!({"ok":false,"error":"原生播放需要已注册且授权的媒体线路"}));
    };
    let target=state.media_tokens.read().ok().and_then(|map|map.get(token).cloned());
    let Some(target)=target else{return Json(json!({"ok":false,"error":"媒体线路授权已失效"}));};
    if !media_token_authority_current(&state,&target).await{return Json(json!({"ok":false,"error":"媒体来源授权已撤销"}));}
    req.stream_url=format!("http://127.0.0.1:{port}/api/media/{token}");

    state.packs.ensure_bundled_shaders();
    state.packs.normalize_installed_vapoursynth();
    let shaders_dir = state.packs.shaders_dir();
    let native_cache_root = state.packs.data_dir();
    let is_art=packs::artcnn_dml_id(&req.super_res).is_some();
    let (want_apisr,want_heavy,want_span,want_lite)=r73_mode_requested(&req.super_res,&req.interp);
    let wants_dml_pack = is_art || want_apisr || want_heavy || want_span || want_lite;
    let size=req.source_size_hint.map(|hint|(hint.width,hint.height));
    if let Some(reason)=r73_live_request_denial(&req.super_res,&req.interp,size,req.span_manual_animation){return Json(json!({"ok":false,"changed":false,"preserve_original":true,"error":reason}));}
    let dml=verified_r73_paths(&state,&req.super_res,&req.interp,size).await;
    if wants_dml_pack && dml.runtime.is_none() {
        return Json(json!({
            "ok": false,
            "need_pack": "ai-sr-rife-dml",
            "preserve_original": true,
            "error": "需先在扩展包中下载并启用「AI 超分与补帧包」",
        }));
    }
    let tensorrt_ready = state.packs.has_tensorrt_runtime();
    let tensorrt_plugins_dir = state.packs.verified_tensorrt_plugins_dir();
    let hw = state.core.hardware_profile().unwrap_or_default();
    let Some(mpv_exe)=state.packs.find_mpv_exe().filter(|p|p==&expected_mpv)else{
        return Json(json!({"ok":false,"need_pack":"native-mpv-gpu","error":"运行前内核完整性核验失败，请重新核验安装"}));
    };
    let ctl=state.native_mpv.clone();
    // The model probe can wait for decoded output. Never block the HTTP runtime
    // that also serves the authorized stream to this embedded child.
    let art_prior=req.art_relaunch.as_ref().map(|v|v.session_id.clone());
    let result=tokio::task::spawn_blocking(move||{
    let env = native_mpv::NativeLaunchEnv {
        shaders_dir: &shaders_dir,
        cache_root:Some(&native_cache_root),
        vapoursynth_dir: dml.runtime.as_deref(),
        rife_vpy: dml.lite.as_deref(), // only exact full-flow Lite key may use this path
        rife_heavy_vpy: dml.heavy.as_deref(),
        l4_span_vpy: dml.span.as_deref(),
        l4_realesrgan_vpy: dml.apisr.as_deref(), // exact APISR asset only
        artcnn_dml_vpy:dml.art.as_deref(),
        l4_animejanai_vpy: None,
        tensorrt_ready,
        tensorrt_plugins_dir: tensorrt_plugins_dir.as_deref(),
        vram_mb: hw.vram_mb,
        is_discrete_gpu: hw.is_discrete_gpu,
    };
        ctl.launch(&mpv_exe,&env,&req)
    }).await.unwrap_or_else(|_|Err("无法核验当前原生会话".into()));
    match result {
        Ok(info) => Json(json!({ "ok": true, "session": info })),
        Err(e) => {let preserved=is_art&&art_prior.as_deref().is_some_and(|sid|{let v=state.native_mpv.status();v["running"]==true&&v["session"]["session_id"]==sid});Json(json!({"ok":false,"preserve_original":preserved,"error":e}))},
    }
}

// Immediate manual-model guard. This consumes the live decoder receipt issued by
// native_vs_evidence::manual_source_ready for this authorized source, not request metadata.
fn r73_hot_span_source_verified(current:&Value, sample:&Value, expected:Option<&str>)->bool {
    let Some(id)=current["session"]["session_id"].as_str().filter(|id|!id.is_empty())else{return false;};
    let Some(wid)=current["session"]["wid"].as_u64().filter(|w|*w>0)else{return false;};
    expected==Some(id) && current["session"]["embedded"]==true &&
        sample["running"]==true && sample["vo_configured"]==true &&
        sample["busy"]!=true && sample["render_reconfig_pending"]!=true &&
        sample["session"]["session_id"].as_str()==Some(id) &&
        sample["session"]["embedded"]==true && sample["session"]["wid"].as_u64()==Some(wid) &&
        sample["runtime"]["r73_spatial_source_verified"]==true
}

#[cfg(test)]
#[test]
fn r73_hot_span_requires_fresh_native_source_signal_before_any_pack_work() {
    let session=json!({"session_id":"fixture-39","wid":81,"embedded":true});
    let current=json!({"session":session});
    let live=json!({"session":session,"running":true,"vo_configured":true,
       "video_w":320,"video_h":180,"runtime":{"r73_spatial_source_verified":true}});
    let valid=|z:&Value,id:Option<&str>|r73_hot_span_source_verified(&current,z,id);
    assert!(valid(&live,Some("fixture-39")));
    assert!(!valid(&live,None) && !valid(&live,Some("previous-session")));
    // The trusted decoder sets the receipt false for the actual PQ/yuv420p10 input,
    // unknown/unsupported range, matrix, chroma, FPS, or a different media token.
    for signal in [json!(false),Value::Null,json!("true")] {
        let mut z=live.clone();z["runtime"]["r73_spatial_source_verified"]=signal;
        assert!(!valid(&z,Some("fixture-39")));
    }
    for (path,value) in [("/running",json!(false)),("/vo_configured",json!(false)),
       ("/session/session_id",json!("other")),("/session/wid",json!(82)),("/session/embedded",json!(false))] {
        let mut z=live.clone();*z.pointer_mut(path).unwrap()=value;assert!(!valid(&z,Some("fixture-39")));
    }
    for k in ["busy","render_reconfig_pending"] {
        let mut z=live.clone();z[k]=json!(true);assert!(!valid(&z,Some("fixture-39")));
    }
}
async fn api_native_player_hot_update(
    State(state): State<AppState>,
    Json(req): Json<native_mpv::NativeHotUpdateReq>,
) -> Json<Value> {
    let current=state.native_mpv.status();
    let sr=req.super_res.as_deref().or_else(||current["session"]["super_res"].as_str()).unwrap_or("off");
    if let Some(reason)=unverified_spatial_public_denial(sr){
        return Json(json!({"ok":false,"applied":false,"changed":false,"preserve_original":true,"needs_relaunch":false,"error":reason}));
    }
    if let Some(reason)=unverified_native_alpha_public_denial(req.alpha_purify.as_ref()){
        return Json(json!({"ok":false,"applied":false,"changed":false,"preserve_original":true,"needs_relaunch":false,"error":reason}));
    }
    let interp=req.interp.as_deref().or_else(||current["session"]["interp"].as_str()).unwrap_or("off");
    let (want_apisr,want_heavy,want_span,want_lite)=r73_mode_requested(sr,interp);
    let wants_dml_pack = want_apisr || want_heavy || want_span || want_lite || packs::artcnn_dml_id(sr).is_some();
    let sample=if wants_dml_pack {
        let native=state.native_mpv.clone();
        tokio::task::spawn_blocking(move||native.live_state()).await.unwrap_or_default()
    }else{Value::Null};
    let size=if sample["running"]==true && sample["session"]["session_id"]==current["session"]["session_id"] {
        sample["video_w"].as_u64().and_then(|w|u32::try_from(w).ok()).zip(sample["video_h"].as_u64().and_then(|h|u32::try_from(h).ok()))
    }else{None};
    if let Some(reason)=r73_live_request_denial(sr,interp,size,req.span_manual_animation){return Json(json!({"ok":false,"applied":false,"changed":false,"preserve_original":true,"needs_relaunch":false,"error":reason}));}
    state.packs.ensure_bundled_shaders();
    let shaders_dir = state.packs.shaders_dir();
    let native_cache_root = state.packs.data_dir();
    let dml=verified_r73_paths(&state,sr,interp,size).await;
    if wants_dml_pack && dml.runtime.is_none() {
        return Json(json!({
            "ok": false,
            "applied": false,
            "changed": false,
            "preserve_original": true,
            "needs_relaunch": false,
            "need_pack": "ai-sr-rife-dml",
            "error": "需先在扩展包中下载并启用「AI 超分与补帧包」",
        }));
    }
    let tensorrt_ready = state.packs.has_tensorrt_runtime();
    let tensorrt_plugins_dir = state.packs.verified_tensorrt_plugins_dir();
    let hw = state.core.hardware_profile().unwrap_or_default();
    let ctl=state.native_mpv.clone();
    let result=tokio::task::spawn_blocking(move||{
    let env = native_mpv::NativeLaunchEnv {
        shaders_dir: &shaders_dir,
        cache_root:Some(&native_cache_root),
        vapoursynth_dir: dml.runtime.as_deref(),
        rife_vpy: dml.lite.as_deref(), // only exact full-flow Lite key may use this path
        rife_heavy_vpy: dml.heavy.as_deref(),
        l4_span_vpy: dml.span.as_deref(),
        l4_realesrgan_vpy: dml.apisr.as_deref(), // exact APISR asset only
        artcnn_dml_vpy:dml.art.as_deref(),
        l4_animejanai_vpy: None,
        tensorrt_ready,
        tensorrt_plugins_dir: tensorrt_plugins_dir.as_deref(),
        vram_mb: hw.vram_mb,
        is_discrete_gpu: hw.is_discrete_gpu,
    };
        ctl.hot_update(&env,&req)
    }).await.unwrap_or_else(|_|Err("无法核验当前原生会话".into()));
    match result {
        Ok(val) => {
            let recover=val.get("recover_to_web").and_then(Value::as_bool)==Some(true);
            Json(json!({
                "ok": !recover&&val.get("ok").and_then(Value::as_bool).unwrap_or(true),
                "stale": val.get("stale").and_then(Value::as_bool).unwrap_or(false),
                "applied": !recover&&val.get("applied").and_then(Value::as_bool).unwrap_or(false),
                "running": val.get("running").and_then(Value::as_bool).unwrap_or(false),
                "needs_relaunch": !recover&&val.get("needs_relaunch").and_then(Value::as_bool).unwrap_or(false),
                "art_relaunch_ticket":val.get("art_relaunch_ticket").cloned().unwrap_or(Value::Null),
                "session": val.get("session").cloned().unwrap_or(Value::Null),
                "warnings": val.get("warnings").cloned().unwrap_or(json!([])),
                "recover_to_web": recover,
                "failed_session_id": val.get("failed_session_id").cloned().unwrap_or(Value::Null),
                "failed_super_res": val.get("failed_super_res").cloned().unwrap_or(Value::Null),
                "failed_interp": val.get("failed_interp").cloned().unwrap_or(Value::Null),
                "reason": val.get("reason").cloned().unwrap_or(Value::Null),
            }))
        },
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct NativeCmdReq {
    command: Value,
    #[serde(default)]
    expected_session_id: String,
}

async fn api_native_player_command(
    State(state): State<AppState>,
    Json(req): Json<NativeCmdReq>,
) -> Json<Value> {
    match state.native_mpv.send_command(req.command, &req.expected_session_id) {
        Ok(res) => Json(json!({ "ok": true, "result": res })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct NativeStopReq {
    #[serde(default)]
    expected_session_id: String,
}

async fn api_native_player_stop(State(state): State<AppState>, Json(req): Json<NativeStopReq>) -> Json<Value> {
    match state.native_mpv.stop_confirmed_session(&req.expected_session_id) {
        Ok(stopped) => Json(json!({ "ok": true, "stopped": stopped })),
        Err(error) => Json(json!({ "ok": false, "error": error })),
    }
}

async fn api_packs_save_config(
    State(state): State<AppState>,
    Json(req): Json<packs::PackDownloadConfig>,
) -> Json<Value> {
    let saved = state.packs.set_config(req);
    if let Ok(val) = serde_json::to_value(&saved) {
        let _ = state.core.set_setting("packs_config_v1", &val);
    }
    if !saved.custom_pack_dir.is_empty() {
        let _ = state.core.configure_player_stage(
            MpvBackendStage::Stage2CustomLibplacebo,
            Some(PathBuf::from(&saved.custom_pack_dir)),
        );
        let _ = state.core.set_setting(
            "player_stage_v1",
            &json!({
                "stage2": true,
                "pack_dir": saved.custom_pack_dir,
            }),
        );
    }
    let manifest_sync = if !saved.custom_manifest_url.is_empty() {
        match state.packs.sync_custom_manifest().await {
            Ok(n) => json!({ "synced": true, "custom_packs": n }),
            Err(e) => json!({ "synced": false, "error": e }),
        }
    } else {
        let _ = state.packs.sync_custom_manifest().await;
        json!({ "synced": true, "custom_packs": 0 })
    };
    Json(json!({
        "ok": true,
        "config": saved,
        "manifest_sync": manifest_sync,
        "packs": state.packs.list_status(),
    }))
}

async fn api_packs_probe_mirrors(State(state): State<AppState>) -> Json<Value> {
    let mirrors = state.packs.probe_mirrors().await;
    Json(json!({
        "ok": true,
        "mirrors": mirrors,
    }))
}

#[derive(Deserialize)]
struct PackActionReq {
    pack_id: String,
}

async fn api_packs_install(
    State(state): State<AppState>,
    Json(req): Json<PackActionReq>,
) -> Json<Value> {
    match state.packs.start_install(&req.pack_id) {
        Ok(progress) => Json(json!({ "ok": true, "progress": progress })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

async fn api_packs_cancel(
    State(state): State<AppState>,
    Json(req): Json<PackActionReq>,
) -> Json<Value> {
    let cancelled = state.packs.cancel_install(&req.pack_id);
    Json(json!({ "ok": true, "cancelled": cancelled }))
}

async fn api_packs_uninstall(
    State(state): State<AppState>,
    Json(req): Json<PackActionReq>,
) -> Json<Value> {
    match state.packs.uninstall_pack(&req.pack_id) {
        Ok(removed) => Json(json!({
            "ok": true,
            "removed_files": removed,
            "packs": state.packs.list_status(),
        })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

async fn api_packs_verify(
    State(state): State<AppState>,
    Json(req): Json<PackActionReq>,
) -> Json<Value> {
    let packs=state.packs.clone();
    match tokio::task::spawn_blocking(move||packs.verify_pack(&req.pack_id)).await {
        Ok(Ok(report))=>Json(json!({"ok":true,"report":report})),
        Ok(Err(e))=>Json(json!({"ok":false,"error":e})),
        Err(_)=>Json(json!({"ok":false,"error":"后台核验任务失败"})),
    }
}

fn persist_cache_policy(state: &AppState, policy: &CachePolicyConfig) {
    if let Ok(val) = serde_json::to_value(policy) {
        let _ = state.core.set_setting("cache_policy", &val);
    }
}

fn clear_all_caches_now(state: &AppState) -> u64 {
    let freed = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.clear_category(None).ok())
        .unwrap_or(0);
    if let Ok(mut ram) = state.img_ram_cache.write() {
        ram.clear();
    }
    if let Ok(mut neg) = state.img_neg_cache.write() {
        neg.clear();
    }
    let now_ms = chrono::Utc::now().timestamp_millis().max(0);
    if let Ok(mut p) = state.cache_policy.write() {
        p.last_auto_clear_ms = now_ms;
        persist_cache_policy(state, &p);
    }
    freed
}

fn run_cache_janitor_tick(state: &AppState) {
    // 1. Always enforce oldest-to-newest disk quota silently
    if let Ok(mut c) = state.img_cache.lock() {
        let _ = c.enforce_quota();
    }
    // Prune expired in-memory HLS segments & image cache entries so stale blobs never linger.
    if let Ok(mut segs) = state.hls_seg_cache.write() {
        segs.retain(|_, (_, _, t)| t.elapsed() < Duration::from_secs(45));
    }
    if let Ok(mut ram) = state.img_ram_cache.write() {
        ram.retain(|_, (_, _, t)| t.elapsed() < Duration::from_secs(3600));
    }
    // 2. If scheduled periodic full-cache cleanup is enabled, check interval
    let policy_snap = state.cache_policy.read().ok().map(|p| p.clone());
    let Some(policy) = policy_snap else { return };
    if !policy.auto_clear_enabled {
        return;
    }
    let now_ms = chrono::Utc::now().timestamp_millis().max(0);
    let interval_ms = i64::from(policy.auto_clear_interval_days.clamp(1, 365)) * 86_400_000;
    if policy.last_auto_clear_ms <= 0 {
        if let Ok(mut p) = state.cache_policy.write() {
            p.last_auto_clear_ms = now_ms;
            persist_cache_policy(state, &p);
        }
        return;
    }
    if now_ms.saturating_sub(policy.last_auto_clear_ms) >= interval_ms {
        let _ = clear_all_caches_now(state);
    }
}

async fn api_cache_usage(State(state): State<AppState>) -> Json<Value> {
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    let policy = state.cache_policy.read().ok().map(|p| p.clone());
    Json(json!({ "ok": true, "cache": report, "policy": policy }))
}

#[derive(Deserialize)]
struct QuotaReq {
    quota_mb: u64,
}

async fn api_cache_quota(State(state): State<AppState>, Json(req): Json<QuotaReq>) -> Json<Value> {
    let clamped_mb = req.quota_mb.clamp(64, 8192);
    let freed = state
        .img_cache
        .lock()
        .ok()
        .and_then(|mut c| c.set_quota_bytes(clamped_mb * 1024 * 1024).ok())
        .unwrap_or(0);
    if freed > 0 {
        if let Ok(mut ram) = state.img_ram_cache.write() {
            ram.clear();
        }
    }
    let policy = if let Ok(mut p) = state.cache_policy.write() {
        p.quota_mb = clamped_mb;
        persist_cache_policy(&state, &p);
        Some(p.clone())
    } else {
        None
    };
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    Json(json!({ "ok": true, "freed_bytes": freed, "cache": report, "policy": policy }))
}

#[derive(Deserialize)]
struct CachePolicyReq {
    #[serde(default)]
    auto_clear_enabled: Option<bool>,
    #[serde(default)]
    auto_clear_interval_days: Option<u32>,
}

async fn api_cache_policy(
    State(state): State<AppState>,
    Json(req): Json<CachePolicyReq>,
) -> Json<Value> {
    let now_ms = chrono::Utc::now().timestamp_millis().max(0);
    let policy = if let Ok(mut p) = state.cache_policy.write() {
        if let Some(en) = req.auto_clear_enabled {
            p.auto_clear_enabled = en;
            if en && p.last_auto_clear_ms <= 0 {
                p.last_auto_clear_ms = now_ms;
            }
        }
        if let Some(days) = req.auto_clear_interval_days {
            p.auto_clear_interval_days = days.clamp(1, 365);
        }
        persist_cache_policy(&state, &p);
        Some(p.clone())
    } else {
        None
    };
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    Json(json!({ "ok": true, "cache": report, "policy": policy }))
}

async fn api_cache_clear(State(state): State<AppState>) -> Json<Value> {
    let freed = clear_all_caches_now(&state);
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    let policy = state.cache_policy.read().ok().map(|p| p.clone());
    Json(json!({ "ok": true, "freed_bytes": freed, "cache": report, "policy": policy }))
}

async fn build_storage_paths_response(state: &AppState) -> Value {
    let cfg = state
        .storage_cfg
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let eff = storage_config::resolve_effective_paths(&state.active_data_root, &cfg);
    let cache_dir = eff.cache_dir.clone();
    let packs_enh = state.packs.enhancer_dir();
    let packs_sh = state.packs.shaders_dir();
    let torrent_dir = eff.torrent_dir.clone();
    let db_path = state.active_data_root.join("cinema.db");
    let (cache_bytes, packs_bytes, torrent_bytes, db_bytes) = tokio::task::spawn_blocking(move || {
        let cb = storage_config::measure_dir_bytes(&cache_dir, 6);
        let pb = storage_config::measure_dir_bytes(&packs_enh, 6)
            .saturating_add(storage_config::measure_dir_bytes(&packs_sh, 4));
        let tb = storage_config::measure_dir_bytes(&torrent_dir, 4);
        let db = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        (cb, pb, tb, db)
    })
    .await
    .unwrap_or((0, 0, 0, 0));

    json!({
        "ok": true,
        "config_file": eff.config_file.to_string_lossy(),
        "default_data_root": eff.default_data_root.to_string_lossy(),
        "active_data_root": eff.active_data_root.to_string_lossy(),
        "configured_data_root": eff.configured_data_root.to_string_lossy(),
        "cache_dir": eff.cache_dir.to_string_lossy(),
        "packs_dir": eff.packs_dir.to_string_lossy(),
        "torrent_dir": eff.torrent_dir.to_string_lossy(),
        "restart_required_for_db": eff.restart_required_for_db,
        "config": cfg,
        "sizes": {
            "cache_bytes": cache_bytes,
            "packs_bytes": packs_bytes,
            "torrent_bytes": torrent_bytes,
            "db_bytes": db_bytes,
        },
    })
}

async fn api_storage_paths(State(state): State<AppState>) -> Json<Value> {
    Json(build_storage_paths_response(&state).await)
}

#[derive(Deserialize)]
struct StoragePathsUpdateReq {
    #[serde(default)]
    data_root: Option<String>,
    #[serde(default)]
    cache_dir: Option<String>,
    #[serde(default)]
    packs_dir: Option<String>,
    #[serde(default)]
    torrent_dir: Option<String>,
    #[serde(default = "hub_default_true")]
    migrate: bool,
    #[serde(default)]
    reset: bool,
}

async fn api_storage_paths_save(
    State(state): State<AppState>,
    Json(req): Json<StoragePathsUpdateReq>,
) -> Json<Value> {
    let prev_cfg = state
        .storage_cfg
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let prev_eff = storage_config::resolve_effective_paths(&state.active_data_root, &prev_cfg);

    let mut next_cfg = if req.reset {
        storage_config::StoragePathsConfig::default()
    } else {
        prev_cfg.clone()
    };

    if !req.reset {
        if let Some(v) = req.data_root {
            next_cfg.data_root = v.trim().to_string();
        }
        if let Some(v) = req.cache_dir {
            next_cfg.cache_dir = v.trim().to_string();
        }
        if let Some(v) = req.packs_dir {
            next_cfg.packs_dir = v.trim().to_string();
        }
        if let Some(v) = req.torrent_dir {
            next_cfg.torrent_dir = v.trim().to_string();
        }
    }

    for raw in [
        next_cfg.data_root.as_str(),
        next_cfg.cache_dir.as_str(),
        next_cfg.packs_dir.as_str(),
        next_cfg.torrent_dir.as_str(),
    ] {
        if !raw.is_empty() {
            if let Err(e) = storage_config::validate_writable_dir(std::path::Path::new(raw)) {
                return Json(json!({ "ok": false, "error": e }));
            }
        }
    }

    let next_eff = storage_config::resolve_effective_paths(&state.active_data_root, &next_cfg);
    for dir in [
        &next_eff.configured_data_root,
        &next_eff.cache_dir,
        &next_eff.packs_dir,
        &next_eff.torrent_dir,
    ] {
        if let Err(e) = storage_config::validate_writable_dir(dir) {
            return Json(json!({ "ok": false, "error": e }));
        }
    }

    let mut total_copied_files = 0usize;
    let mut total_copied_bytes = 0u64;
    let mut warnings: Vec<String> = Vec::new();
    if req.migrate {
        let old_cache = prev_eff.cache_dir.clone();
        let new_cache = next_eff.cache_dir.clone();
        let old_packs_enh = prev_eff.packs_dir.join("enhancer-pack");
        let new_packs_enh = next_eff.packs_dir.join("enhancer-pack");
        let old_packs_sh = prev_eff.packs_dir.join("shaders");
        let new_packs_sh = next_eff.packs_dir.join("shaders");
        let old_db = state.active_data_root.join("cinema.db");
        let new_db_dir = next_eff.configured_data_root.clone();
        let old_hub = state.active_data_root.join("biro_hub_config.json");
        let root_changed = next_eff.restart_required_for_db;

        let mig_res = tokio::task::spawn_blocking(move || {
            let mut files = 0usize;
            let mut bytes = 0u64;
            let mut warns = Vec::new();
            for (src, dst) in [
                (old_cache, new_cache),
                (old_packs_enh, new_packs_enh),
                (old_packs_sh, new_packs_sh),
            ] {
                match storage_config::migrate_dir_safe(&src, &dst) {
                    Ok(s) => {
                        files += s.copied_files;
                        bytes += s.copied_bytes;
                        warns.extend(s.warnings);
                    }
                    Err(e) => warns.push(e),
                }
            }
            if root_changed {
                if old_db.is_file() {
                    let dst_db = new_db_dir.join("cinema.db");
                    if !dst_db.is_file() {
                        if let Ok(n) = std::fs::copy(&old_db, &dst_db) {
                            files += 1;
                            bytes += n;
                        }
                    }
                }
                if old_hub.is_file() {
                    let dst_hub = new_db_dir.join("biro_hub_config.json");
                    if !dst_hub.is_file() {
                        if let Ok(n) = std::fs::copy(&old_hub, &dst_hub) {
                            files += 1;
                            bytes += n;
                        }
                    }
                }
            }
            (files, bytes, warns)
        })
        .await;
        if let Ok((f, b, w)) = mig_res {
            total_copied_files = f;
            total_copied_bytes = b;
            warnings = w;
        }
    }

    if let Err(e) = storage_config::save_storage_config(&next_cfg) {
        return Json(json!({ "ok": false, "error": e }));
    }

    if let Ok(mut g) = state.storage_cfg.write() {
        *g = next_cfg.clone();
    }
    state.packs.set_data_dir(next_eff.packs_dir.clone());
    if let Ok(mut c) = state.img_cache.lock() {
        if let Err(e) = c.set_root_dir(&next_eff.cache_dir) {
            warnings.push(format!("缓存热切换提示: {e}"));
        }
    }
    state.hub.set_torrent_cache_dir(next_eff.torrent_dir.clone());

    let mut payload = build_storage_paths_response(&state).await;
    if let Some(obj) = payload.as_object_mut() {
        obj.insert(
            "migration".into(),
            json!({
                "copied_files": total_copied_files,
                "copied_bytes": total_copied_bytes,
                "warnings": warnings,
            }),
        );
        obj.insert("packs".into(), json!(state.packs.list_status()));
        obj.insert("ai".into(), build_ai_status_value(&state));
    }
    Json(payload)
}

#[derive(Deserialize)]
struct PickFolderReq {
    #[serde(default)]
    title: Option<String>,
}

async fn api_storage_pick_folder(Json(req): Json<PickFolderReq>) -> Json<Value> {
    let title = req
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "选择 Biro 数据与插件保存目录".to_string());
    let res = tokio::task::spawn_blocking(move || storage_config::pick_folder_blocking(&title)).await;
    match res {
        Ok(Ok(Some(path))) => Json(json!({ "ok": true, "path": path, "cancelled": false })),
        Ok(Ok(None)) => Json(json!({ "ok": true, "path": null, "cancelled": true })),
        Ok(Err(e)) => Json(json!({ "ok": false, "error": e })),
        Err(e) => Json(json!({ "ok": false, "error": format!("目录选择任务异常: {e}") })),
    }
}

#[derive(Deserialize)]
struct OpenFolderReq {
    #[serde(default)]
    target: Option<String>,
}

async fn api_storage_open_folder(
    State(state): State<AppState>,
    Json(req): Json<OpenFolderReq>,
) -> Json<Value> {
    let cfg = state
        .storage_cfg
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let eff = storage_config::resolve_effective_paths(&state.active_data_root, &cfg);
    let path = match req.target.as_deref().unwrap_or("root") {
        "packs" => state.packs.enhancer_dir(),
        "cache" => eff.cache_dir,
        "torrent" => eff.torrent_dir,
        _ => eff.configured_data_root,
    };
    let path_str = path.to_string_lossy().to_string();
    let res = tokio::task::spawn_blocking(move || storage_config::open_folder_in_os(&path)).await;
    match res {
        Ok(Ok(())) => Json(json!({ "ok": true, "path": path_str })),
        Ok(Err(e)) => Json(json!({ "ok": false, "error": e })),
        Err(e) => Json(json!({ "ok": false, "error": format!("打开目录异常: {e}") })),
    }
}

async fn api_get_purify_profile(
    State(state): State<AppState>,
    Path(media_id): Path<String>,
) -> Json<Value> {
    let profile = state.core.get_purify_profile(&media_id).ok().flatten();
    Json(json!({ "ok": true, "profile": profile }))
}

async fn api_save_purify_profile(
    State(state): State<AppState>,
    Path(media_id): Path<String>,
    Json(cfg): Json<VideoPurifyConfig>,
) -> Json<Value> {
    match state.core.save_purify_profile(&media_id, &cfg) {
        Ok(()) => Json(json!({ "ok": true, "profile": cfg })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}


// Exact indexed-disk authority for the separate, explicitly owned visual-card
// workflow. A generic 'local' UI source or playback grant is not edit authority.
#[derive(Deserialize)]
struct OwnedCardAuthorityReq {
    stream_url:String,
    media_id:String,
    generation:u64,
    #[serde(default)] consent:bool,
    #[serde(default)] receipt:Option<String>,
}
#[derive(Deserialize)]
struct OwnedCardOcrReq {
    #[serde(flatten)] scope:OwnedCardAuthorityReq,
    image_b64:String,
}
#[derive(Clone)]
struct OwnedCardLease {identity:String,stream_url:String,media_id:String,generation:u64,expires:Instant}
const OWNED_CARD_LEASE_IDLE:Duration=Duration::from_secs(90);
fn owned_card_lease_match(lease:&OwnedCardLease,req:&OwnedCardAuthorityReq,identity:&str,now:Instant)->bool{
    lease.expires>now&&lease.identity==identity&&lease.stream_url==req.stream_url&&lease.media_id==req.media_id&&lease.generation==req.generation
}
fn owned_card_lease_current(state:&AppState,req:&OwnedCardAuthorityReq,identity:&str)->bool{
    let Some(receipt)=req.receipt.as_ref()else{return false;};
    let Ok(mut leases)=state.owned_card_grants.lock()else{return false;};
    let now=Instant::now();leases.retain(|_,l|l.expires>now);
    let Some(lease)=leases.get_mut(receipt)else{return false;};
    if !owned_card_lease_match(lease,req,identity,now){return false;}
    lease.expires=now+OWNED_CARD_LEASE_IDLE;true
}
fn owned_card_issue_lease(state:&AppState,req:&OwnedCardAuthorityReq,identity:String)->Option<String>{
    let mut leases=state.owned_card_grants.lock().ok()?;
    let now=Instant::now();leases.retain(|_,l|l.expires>now);
    // At most one fresh opt-in per exact source/generation; never silently
    // resurrect an old receipt after a user has disabled or restarted it.
    leases.retain(|_,l|!(l.stream_url==req.stream_url&&l.media_id==req.media_id&&l.generation==req.generation));
    if leases.len()>=32{return None;}
    let receipt=format!("{}{}",uuid::Uuid::new_v4().simple(),uuid::Uuid::new_v4().simple());
    leases.insert(receipt.clone(),OwnedCardLease{identity,stream_url:req.stream_url.clone(),media_id:req.media_id.clone(),generation:req.generation,expires:now+OWNED_CARD_LEASE_IDLE});
    Some(receipt)
}
fn owned_card_exact_token(s:&str)->Option<&str>{
    let t=s.strip_prefix("/api/media/")?;
    (t.len()==64&&t.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))).then_some(t)
}
#[cfg(target_os="windows")]
pub(crate) fn owned_card_fixed_drive_path(path:&str)->bool{
    // Canonical Windows paths often carry the verbatim drive prefix. Never
    // treat UNC, device namespace, mapped network drives, or remote mounts as
    // local editing authority.
    let p=path.strip_prefix(r"\\?\").unwrap_or(path);
    let b=p.as_bytes();
    if b.len()<4||!b[0].is_ascii_alphabetic()||b[1]!=b':'||!matches!(b[2],b'\\'|b'/'){return false;}
    let root=[b[0] as u16,b':' as u16,b'\\' as u16,0];
    #[link(name="kernel32")]
    unsafe extern "system"{fn GetDriveTypeW(root_path:*const u16)->u32;}
    unsafe {GetDriveTypeW(root.as_ptr())==3}
}
#[cfg(not(target_os="windows"))]
pub(crate) fn owned_card_fixed_drive_path(_path:&str)->bool{false}
fn owned_card_local_receipt(token:&str,media:&str,generation:u64,path:&str)->Option<String>{
    use sha2::{Digest,Sha256};
    if !owned_card_fixed_drive_path(path){return None;}
    let m=std::fs::metadata(path).ok()?;
    if !m.is_file(){return None;}
    let changed=m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let created=m.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    // Session authority receipt, not a content hash. It binds an already random
    // registered token and local file identity/metadata. Actual frame evidence
    // is still required for every proposed seek; the original file is never modified.
    let mut h=Sha256::new();
    for text in [token,media,path]{h.update((text.len() as u64).to_le_bytes());h.update(text.as_bytes());}
    h.update(generation.to_le_bytes());h.update(m.len().to_le_bytes());h.update(changed.to_le_bytes());h.update(created.to_le_bytes());
    Some(format!("{:x}",h.finalize()))
}
async fn owned_card_authority(state:&AppState,req:&OwnedCardAuthorityReq)->Option<String>{
    if !req.consent||req.media_id.is_empty()||req.media_id.len()>256||req.generation==0||req.generation>9_007_199_254_740_991{return None;}
    let token=owned_card_exact_token(&req.stream_url)?;
    let target=state.media_tokens.read().ok()?.get(token)?.clone();
    if target.local_media_id.as_deref()!=Some(req.media_id.as_str())||target.mount_grant.is_some()||target.hub_grant.is_some()||
        target.hls_hint||target.clean_authorized_markers||!target.catalog_sources.is_empty()||target.configured_origin_required||
        !media_token_authority_current(state,&target).await{return None;}
    owned_card_local_receipt(token,&req.media_id,req.generation,&target.url_or_path)
}
fn owned_card_same_origin_request(headers:&HeaderMap,port:u16)->bool{
    let host=format!("127.0.0.1:{port}");let origin=format!("http://{host}");
    headers.get(header::HOST).and_then(|v|v.to_str().ok())==Some(host.as_str())&&
        headers.get(header::ORIGIN).is_none_or(|v|v.to_str().ok()==Some(origin.as_str()))&&
        headers.get("Sec-Fetch-Site").is_none_or(|v|v.to_str().ok()==Some("same-origin")||v.to_str().ok()==Some("none"))
}
async fn api_owned_card_authorize(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<OwnedCardAuthorityReq>)->Json<Value>{
    if !owned_card_same_origin_request(&headers,state.server_port){return Json(json!({"ok":false,"code":"local_same_origin_required"}));}
    let Some(identity)=owned_card_authority(&state,&req).await else{return Json(json!({"ok":false,"code":"owned_local_authority_required"}));};
    let receipt=if req.receipt.is_some(){
        if owned_card_lease_current(&state,&req,&identity){req.receipt.clone()}else{None}
    }else{owned_card_issue_lease(&state,&req,identity.clone())};
    if let Some(receipt)=receipt{Json(json!({"ok":true,"receipt":receipt,"media_id":req.media_id,"generation":req.generation,"source_id":identity,"pack_generation":state.packs.ffmpeg_probe_generation()}))}
    else{Json(json!({"ok":false,"code":"owned_card_lease_expired_or_revoked"}))}
}
// Separate opt-in proof; ordinary track menus still use their existing ffmpeg
// metadata workflow and cannot turn an empty unverified list into silence.
async fn api_owned_card_video_only(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<OwnedCardAuthorityReq>)->Json<Value>{
    let denied=|code:&str|Json(json!({"ok":false,"verified_video_only_mp4":false,"code":code}));
    if !owned_card_same_origin_request(&headers,state.server_port){return denied("local_same_origin_required");}
    let Some(identity)=owned_card_authority(&state,&req).await else{return denied("owned_local_authority_required");};
    if !owned_card_lease_current(&state,&req,&identity){return denied("owned_card_lease_expired_or_revoked");}
    let Some(token)=owned_card_exact_token(&req.stream_url)else{return denied("owned_local_authority_required");};
    let Some(target)=state.media_tokens.read().ok().and_then(|m|m.get(token).cloned())else{return denied("owned_local_authority_required");};
    if !target.headers.is_empty()||!owned_card_video_proof::eligible_path(&target.url_or_path){return denied("video_only_mp4_not_verified");}
    let Some(generation)=state.packs.ffmpeg_probe_generation()else{return denied("ffprobe_unavailable");};
    // Share the existing verified tool worker budget; a cancelled HTTP request
    // retains its slot until the hash/owned child actually stops.
    let Some(permit)=state.track_probes.try_tool_permit()else{return denied("track_probe_busy");};
    let verify=state.clone();let expected_generation=generation.clone();let input=track_proxy_url(&state,token);
    let cancel=Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_on_drop=CancelSubtitleTool(cancel.clone());
    let worker=tokio::task::spawn_blocking(move||{
        let _permit=permit;
        let exe=find_verified_ffprobe_exe(&verify).ok_or("ffprobe_unavailable")?;
        if verify.packs.ffmpeg_probe_generation().as_deref()!=Some(expected_generation.as_str()){return Err("ffprobe_generation_changed");}
        let proof=owned_card_video_proof::probe_registered_video(&exe,&input,&cancel).map_err(|_|"video_only_frame_proof_unverified")?;
        // Never rely solely on a cheap generation identifier: verify the sealed
        // tool scope again and ensure the exact executable and generation remain.
        if cancel.load(std::sync::atomic::Ordering::Relaxed)||
            find_verified_ffprobe_exe(&verify).as_ref()!=Some(&exe)||
            verify.packs.ffmpeg_probe_generation().as_deref()!=Some(expected_generation.as_str()){return Err("ffprobe_generation_changed");}
        Ok::<_,&str>(proof)
    });
    let proof=match tokio::time::timeout(Duration::from_secs(30),worker).await{
        Ok(Ok(Ok(p)))=>p,
        Ok(Ok(Err(code)))=>return denied(code),
        _=>return denied("ffprobe_timeout_or_failed"),
    };
    if state.packs.ffmpeg_probe_generation().as_deref()!=Some(generation.as_str())||
        owned_card_authority(&state,&req).await.as_ref()!=Some(&identity)||
        !owned_card_lease_current(&state,&req,&identity){return denied("owned_local_authority_changed");}
    Json(json!({"ok":true,"verified_video_only_mp4":true,"stream_url":req.stream_url,"media_id":req.media_id,
        "generation":req.generation,"receipt":req.receipt,"source_id":identity,"pack_generation":generation,
        "time_basis":"ffprobe-video-frame-pts","duration_us":proof.duration_us,"frame_pts_us":proof.frame_pts_us,
        "width":proof.width,"height":proof.height}))
}
async fn api_owned_card_revoke(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<OwnedCardAuthorityReq>)->Json<Value>{
    if !owned_card_same_origin_request(&headers,state.server_port){return Json(json!({"ok":false,"code":"local_same_origin_required"}));}
    let Some(receipt)=req.receipt.as_ref()else{return Json(json!({"ok":false}));};
    let Ok(mut leases)=state.owned_card_grants.lock()else{return Json(json!({"ok":false}));};
    let matches=leases.get(receipt).is_some_and(|l|l.stream_url==req.stream_url&&l.media_id==req.media_id&&l.generation==req.generation);
    if matches{leases.remove(receipt);}
    Json(json!({"ok":matches}))
}
async fn api_owned_card_ocr(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<OwnedCardOcrReq>)->Json<Value>{
    if !owned_card_same_origin_request(&headers,state.server_port){return Json(json!({"ok":false,"code":"local_same_origin_required"}));}
    let Some(original)=req.scope.receipt.as_ref()else{return Json(json!({"ok":false,"code":"receipt_required"}));};
    let Some(identity)=owned_card_authority(&state,&req.scope).await else{return Json(json!({"ok":false,"code":"owned_local_authority_required"}));};
    if !owned_card_lease_current(&state,&req.scope,&identity){return Json(json!({"ok":false,"code":"owned_card_lease_expired_or_revoked"}));}
    let result=tokio::time::timeout(Duration::from_secs(4),ocr_purify::owned_card_ocr_lines(&req.image_b64)).await;
    if owned_card_authority(&state,&req.scope).await.as_ref()!=Some(&identity)||!owned_card_lease_current(&state,&req.scope,&identity){return Json(json!({"ok":false,"code":"owned_local_authority_changed"}));}
    match result{
        Ok(Ok((engine,lines)))=>Json(json!({"ok":true,"receipt":original,"generation":req.scope.generation,"engine":engine,"lines":lines})),
        _=>Json(json!({"ok":false,"code":"owned_card_ocr_unverified"})),
    }
}
#[cfg(test)]
#[test]
fn owned_card_rejects_unknown_remote_or_subresource_token(){
    let t="a".repeat(64);assert_eq!(owned_card_exact_token(&format!("/api/media/{t}")),Some(t.as_str()));
    for bad in [format!("/api/media/{t}/remux"),format!("/api/media/{t}?sub=x"),format!("http://127.0.0.1/api/media/{t}"),
        format!("/api/media/{}",t.to_ascii_uppercase()),"E:/owned.mp4".into(),"/api/media/xx".into()]{
        assert!(owned_card_exact_token(&bad).is_none());
    }
    assert!(!owned_card_fixed_drive_path(r"\\server\share\test.mp4"));
    assert!(!owned_card_fixed_drive_path(r"\\?\UNC\server\share\test.mp4"));
    assert!(!owned_card_fixed_drive_path("https://example.invalid/movie.mp4"));
    let mut headers=HeaderMap::new();headers.insert(header::HOST,HeaderValue::from_static("127.0.0.1:12345"));
    assert!(owned_card_same_origin_request(&headers,12345));headers.insert(header::ORIGIN,HeaderValue::from_static("http://example.invalid:12345"));
    assert!(!owned_card_same_origin_request(&headers,12345));headers.remove(header::ORIGIN);headers.insert(header::HOST,HeaderValue::from_static("example.invalid:12345"));
    assert!(!owned_card_same_origin_request(&headers,12345));
}

#[cfg(test)]
#[test]
fn owned_card_lease_requires_exact_scope_metadata_and_live_expiry(){
    let now=Instant::now();
    let req=OwnedCardAuthorityReq{stream_url:format!("/api/media/{}","a".repeat(64)),media_id:"owned-a".into(),generation:7,consent:true,receipt:Some("b".repeat(64))};
    let mut l=OwnedCardLease{identity:"current-identity".into(),stream_url:req.stream_url.clone(),media_id:req.media_id.clone(),generation:7,expires:now+Duration::from_secs(1)};
    assert!(owned_card_lease_match(&l,&req,"current-identity",now));
    assert!(!owned_card_lease_match(&l,&req,"changed",now));l.generation=8;assert!(!owned_card_lease_match(&l,&req,"current-identity",now));
    l.generation=7;l.expires=now;assert!(!owned_card_lease_match(&l,&req,"current-identity",now));
}

async fn api_purify_ocr_probe(
    Json(req): Json<ocr_purify::OcrProbeRequest>,
) -> Json<ocr_purify::OcrProbeResponse> {
    Json(ocr_purify::probe_base64_async(req).await)
}

async fn api_purify_classify_lines(
    Json(req): Json<ocr_purify::ClassifyLinesRequest>,
) -> Json<ocr_purify::OcrProbeResponse> {
    Json(ocr_purify::classify_external_lines(req))
}

async fn api_purify_alpha_solve(
    State(state): State<AppState>,
    Json(req): Json<alpha_deblend::AlphaSolveRequest>,
) -> Json<alpha_deblend::AlphaSolveResponse> {
    let data_dir = state.active_data_root.clone();
    let res = tokio::task::spawn_blocking(move || {
        alpha_deblend::solve_alpha_matte_blocking(&data_dir, &req)
    })
    .await;
    match res {
        Ok(resp) => Json(resp),
        Err(e) => Json(alpha_deblend::AlphaSolveResponse {
            ok: false,
            cache_key: String::new(),
            cached: false,
            roi: [0.0; 4],
            width: 0,
            height: 0,
            matte_b64: String::new(),
            stroke_mask_b64: String::new(),
            mean_alpha: 0.0,
            coverage_ratio: 0.0,
            confidence: 0.0,
            frames_used: 0,
            strategy: "empty".into(),
            elapsed_ms: 0,
            error: Some(format!("Alpha Matte 求解任务中断: {e}")),
        }),
    }
}

async fn api_purify_alpha_cache_get(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Json<Value> {
    match alpha_deblend::load_cached_matte(&state.active_data_root, &key) {
        Some(hit) => {
            let mut val = json!(hit);
            if let Some(summary) =
                alpha_deblend::load_cached_matte_shader_summary(&state.active_data_root, &key)
            {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("mean_w_rgb".into(), json!(summary.mean_w_rgb));
                    obj.insert("shader_summary".into(), json!(summary));
                }
            }
            Json(val)
        }
        None => Json(json!({ "ok": false, "cached": false })),
    }
}

async fn api_purify_alpha_cache_delete(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Json<Value> {
    let deleted = alpha_deblend::delete_cached_matte(&state.active_data_root, &key);
    Json(json!({ "ok": true, "deleted": deleted }))
}

async fn api_purify_export_clean(
    State(state): State<AppState>,
    Json(mut req): Json<alpha_deblend::PurifyExportRequest>,
) -> Json<Value> {
    let Some(ffmpeg_path) = find_ffmpeg_exe(&state) else {
        return Json(json!({
            "ok": false,
            "need_pack": "ffmpeg-core",
            "error": "离线无痕导出需要 FFmpeg 内核，请在扩展包中一键下载「全能解码与无损转封装包 (FFmpeg GPL)」",
        }));
    };
    if req.stream_url.starts_with('/') {
        let port = if state.server_port > 0 { state.server_port } else { 8789 };
        req.stream_url = format!("http://127.0.0.1:{port}{}", req.stream_url);
    }
    let hw_encoders = detect_ffmpeg_hw_encoders(&ffmpeg_path);
    let propainter_dir = state.packs.find_propainter_dir();
    match state.purify_export.start_export(
        state.active_data_root.clone(),
        ffmpeg_path,
        hw_encoders,
        propainter_dir,
        req,
    ) {
        Ok(st) => Json(json!({ "ok": true, "status": st })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

async fn api_purify_export_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "status": state.purify_export.get_status() }))
}

async fn api_purify_export_cancel(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "status": state.purify_export.cancel() }))
}

fn media_item_to_card(m: core_domain::MediaItem) -> WebMediaCard {
    let remote=mount_registry::remote_source_id(&m.source_id);let legacy=mount_registry::legacy_remote_source(&m.source_id);
    let kind = match m.kind {
        MediaKind::Movie => "movie",
        MediaKind::Series => "series",
        MediaKind::Anime => "anime",
        MediaKind::Variety => "variety",
        _ => "movie",
    };
    WebMediaCard {
        id: m.id,
        kind: kind.into(),
        sub_category: None,
        region: None,
        heat_score: 60.0,
        title: m.title,
        original_title: m.original_title,
        year: m.year.map(|y| y.to_string()),
        rating: m.rating,
        overview: m.overview.unwrap_or_else(|| if remote{if legacy{"旧挂载来源待核验".into()}else{"私有挂载目录；可播放状态须重新核验".into()}}else{format!("来源：{}",m.source_path)}),
        genres: m.genres,
        poster_url: if remote{None}else{m.artwork.poster_url},
        backdrop_url: if remote{None}else{m.artwork.backdrop_url},
        clear_logo_url: if remote{None}else{m.artwork.clear_logo_url},
        runtime: m.runtime_sec.map(|s| format!("{} min", s / 60)),
        cast: vec![],
        director: vec![],
        awards: None,
        badges: if remote{vec!["私有片库".into(),if legacy{"旧来源待核验".into()}else{"挂载身份隔离".into()}]}else{vec!["本地/NAS".into(), "原画直通".into()]},
        source_label: m.source_id,
        local_path: Some(if remote{"mounted-library".into()}else{m.source_path}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_m3u8_propagates_raw_bypass_to_child_playlists_only() {
        let base = Url::parse("https://cdn.example.com/hls/master.m3u8").unwrap();
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=3000000\n1080p/index.m3u8\n";
        let rw_raw = rewrite_m3u8_urls(&base, master, true);
        assert!(rw_raw.contains("1080p%2Findex.m3u8&raw=1"));

        let media = "#EXTM3U\n#EXTINF:4.0,\nseg01.ts\n";
        let rw_seg = rewrite_m3u8_urls(&base, media, true);
        assert!(rw_seg.contains("seg01.ts\n"));
        assert!(!rw_seg.contains("seg01.ts&raw=1"));
    }

    #[test]
    fn manifest_cache_isolates_cleaned_vs_raw_entries() {
        let mut cache: HashMap<(String, bool), CachedManifest> = HashMap::new();
        let url = "https://cdn.example.com/ep1.m3u8".to_string();
        cache.insert(
            (url.clone(), true),
            CachedManifest {
                ttl: Duration::from_secs(45),
                rewritten: "CLEANED".into(),
                stats: HlsCleanStats {
                    removed_segments: 3,
                    skipped_duration_sec: 12.0,
                    ..Default::default()
                },
                inserted_at: Instant::now(),
            },
        );
        assert!(cache.get(&(url.clone(), false)).is_none());
        assert_eq!(cache.get(&(url, true)).unwrap().stats.removed_segments, 3);
    }

    #[test]
    fn hls_manifest_response_exposes_custom_headers() {
        let stats = HlsCleanStats {
            removed_segments: 2,
            skipped_duration_sec: 8.5,
            circuit_broken: false,
            ..Default::default()
        };
        for cache_hit in [false, true] {
            let resp = build_hls_manifest_response("#EXTM3U\n".into(), &stats, cache_hit);
            let exposed = resp
                .headers()
                .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            assert_eq!(exposed, EXPOSED_CINEMA_HEADERS);
            assert_eq!(
                resp.headers()
                    .get("X-Cinema-Ads-Removed")
                    .and_then(|v| v.to_str().ok()),
                Some("2")
            );
            assert_eq!(
                resp.headers()
                    .get("X-Cinema-Manifest-Cache")
                    .and_then(|v| v.to_str().ok()),
                if cache_hit { Some("HIT") } else { None }
            );
        }
    }

    #[test]
    fn edited_manifest_receipt_binds_exact_body_not_only_timeline(){
        let mut stats=HlsCleanStats{removed_segments:1,skipped_duration_sec:4.0,safety_state:"edited".into(),..Default::default()};
        let a=build_hls_manifest_response("#EXTM3U\n#EXTINF:4,\nowned-a.ts\n#EXT-X-ENDLIST\n".into(),&stats,false);
        let b=build_hls_manifest_response("#EXTM3U\n#EXTINF:4,\nowned-b.ts\n#EXT-X-ENDLIST\n".into(),&stats,false);
        let ah=a.headers().get("X-Cinema-HLS-Plan-Identity").unwrap().to_str().unwrap();
        let bh=b.headers().get("X-Cinema-HLS-Plan-Identity").unwrap().to_str().unwrap();
        assert_eq!(ah.len(),64);assert_ne!(ah,bh);
        stats.safety_state="unchanged".into();
        assert!(build_hls_manifest_response("#EXTM3U".into(),&stats,false).headers().get("X-Cinema-HLS-Plan-Identity").is_none());
    }

    #[test]
    fn parses_dlna_device_xml_and_resolves_avtransport_control_url() {
        let xml = r#"
        <root><device>
          <friendlyName>客厅 Sony 4K 电视</friendlyName>
          <serviceList>
            <service>
              <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
              <controlURL>/upnp/control/AVTransport1</controlURL>
            </service>
          </serviceList>
        </device></root>"#;
        let (name, ctrl) = parse_dlna_device_xml("http://192.168.1.50:49152/description.xml", xml);
        assert_eq!(name, "客厅 Sony 4K 电视");
        assert_eq!(
            ctrl.as_deref(),
            Some("http://192.168.1.50:49152/upnp/control/AVTransport1")
        );
    }

    #[test]
    fn ipconfig_parser_skips_mihomo_tun_and_wsl_virtual_adapters() {
        let sample = r#"
Ethernet adapter vEthernet (WSL (Hyper-V firewall)):
   IPv4 Address. . . . . . . . . . . : 172.28.192.1(Preferred)

Unknown adapter Mihomo:
   IPv4 Address. . . . . . . . . . . : 198.18.0.1(Preferred)

Wireless LAN adapter WLAN:
   IPv4 Address. . . . . . . . . . . : 172.31.2.205(Preferred)
"#;
        assert_eq!(
            parse_ipconfig_preferred_lan_v4(sample).as_deref(),
            Some("172.31.2.205")
        );
    }

    #[test]
    fn merge_user_library_states_unions_favorites_and_keeps_newest_progress() {
        let base = json!({
            "favorites": [{ "id": "m1", "title": "A" }, { "id": "m2", "title": "B" }],
            "continueWatching": [
                { "id": "m1", "positionSec": 100, "updatedAt": 1000 },
                { "id": "m3", "positionSec": 50, "updatedAt": 500 }
            ]
        });
        let incoming = json!({
            "favorites": [{ "id": "m2", "title": "B" }, { "id": "m4", "title": "D" }],
            "continueWatching": [
                { "id": "m1", "positionSec": 240, "updatedAt": 2000 },
                { "id": "m3", "positionSec": 10, "updatedAt": 100 }
            ]
        });
        let merged = merge_user_library_states(&base, &incoming);
        let fav_ids: Vec<&str> = merged["favorites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect();
        assert_eq!(fav_ids.len(), 3);
        assert!(fav_ids.contains(&"m1") && fav_ids.contains(&"m2") && fav_ids.contains(&"m4"));

        let cw = merged["continueWatching"].as_array().unwrap();
        assert_eq!(cw.len(), 2);
        assert_eq!(cw[0]["id"], "m1");
        assert_eq!(cw[0]["positionSec"], 240);
        assert_eq!(cw[1]["id"], "m3");
        assert_eq!(cw[1]["positionSec"], 50);
    }

    #[test]
    fn initial_fragment_requires_complete_media_payload() {
        fn bx(name: &[u8;4], data: &[u8]) -> Vec<u8> {
            let mut buf = ((data.len()+8) as u32).to_be_bytes().to_vec();
            buf.extend_from_slice(name); buf.extend_from_slice(data); buf
        }
        let mut prefix = bx(b"ftyp", &[1,2,3,4]);
        prefix.extend(bx(b"moov", &[1,2]));
        assert!(!complete_first_media_fragment(&prefix));
        prefix.extend(bx(b"moof", &[1,2,3]));
        let media = bx(b"mdat", &[1, 2, 3, 4]);
        prefix.extend(&media[..media.len()-1]);
        assert!(!complete_first_media_fragment(&prefix));
        prefix.push(4);
        assert!(complete_first_media_fragment(&prefix));
    }

    #[tokio::test]
    async fn cast_push_unwraps_media_token_and_probes_direct_vs_fake_png_hls() {
        // 1. Direct clean HLS upstream -> probe_tv_direct_reachable returns true.
        let mut clean_ts = vec![0u8; 188 * 3];
        clean_ts[0] = 0x47;
        clean_ts[188] = 0x47;
        clean_ts[376] = 0x47;

        let mut fake_png_ts = Vec::with_capacity(64 + 188 * 3);
        fake_png_ts.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        fake_png_ts.resize(64, 0xCC);
        fake_png_ts.extend_from_slice(&clean_ts);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let clean_clone = clean_ts.clone();
        let fake_clone = fake_png_ts.clone();
        let app = Router::new()
            .route(
                "/clean/index.m3u8",
                get(|| async { "#EXTM3U\n#EXTINF:4.0,\nseg0.ts\n#EXT-X-ENDLIST\n" }),
            )
            .route(
                "/clean/seg0.ts",
                get(move || {
                    let b = clean_clone.clone();
                    async move { (StatusCode::OK, b) }
                }),
            )
            .route(
                "/disguised/index.m3u8",
                get(|| async { "#EXTM3U\n#EXTINF:4.0,\nseg0.png\n#EXT-X-ENDLIST\n" }),
            )
            .route(
                "/disguised/seg0.png",
                get(move || {
                    let b = fake_clone.clone();
                    async move { (StatusCode::OK, b) }
                }),
            );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert!(
            probe_tv_direct_reachable(&client, &format!("http://{addr}/clean/index.m3u8"), true).await,
            "clean open HLS stream must be recognized as TV direct-reachable"
        );
        assert!(
            !probe_tv_direct_reachable(&client, &format!("http://{addr}/disguised/index.m3u8"), true).await,
            "fake-PNG disguised HLS stream must fall back to LAN HLS proxy"
        );
    }

    #[test]
    fn cast_local_media_hop_preserves_cloud_and_openlist_redirects() {
        let base = ProxiedTarget {
            url_or_path: "https://dl-pc.drive.quark.cn/file.mp4".into(),
            headers: HashMap::new(),
            trusted_origin: false,
            public_scope: None,
            hls_hint: false,
            clean_authorized_markers: false,
            clean_vod_ads: false,
            catalog_sources: Vec::new(),
            configured_origin_required: false,
            hub_grant: None,
            mount_grant: None,
            allow_public_mount_redirect: false,
            redirect_header_domains: Vec::new(),
            local_media_id: None,
            mount_hls_children: Arc::default(),
            hls_children: Arc::default(),
            created_at: Instant::now(),
            last_accessed_ms: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        assert!(!should_cast_via_local_media_hop(&base));
        let mut cloud = base.clone();
        cloud.redirect_header_domains = vec!["quark.cn".into()];
        assert!(should_cast_via_local_media_hop(&cloud));
        let mut openlist = base;
        openlist.allow_public_mount_redirect = true;
        assert!(should_cast_via_local_media_hop(&openlist));
    }

    #[test]
    fn sec01_local_request_boundary_blocks_dns_rebinding_and_cross_site() {
        let mut ok = HeaderMap::new();
        ok.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18789"));
        assert!(local_request_headers_allowed(&ok, 18789));

        ok.insert(header::ORIGIN, HeaderValue::from_static("http://127.0.0.1:18789"));
        ok.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(local_request_headers_allowed(&ok, 18789));

        // DNS Rebinding via foreign Host must be rejected.
        let mut rebind = HeaderMap::new();
        rebind.insert(header::HOST, HeaderValue::from_static("evil.example:18789"));
        assert!(!local_request_headers_allowed(&rebind, 18789));

        // Wrong loopback port in Host must be rejected.
        let mut wrong_port = HeaderMap::new();
        wrong_port.insert(header::HOST, HeaderValue::from_static("127.0.0.1:9999"));
        assert!(!local_request_headers_allowed(&wrong_port, 18789));

        // Foreign Origin or null Origin must be rejected.
        let mut cross_origin = HeaderMap::new();
        cross_origin.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18789"));
        cross_origin.insert(header::ORIGIN, HeaderValue::from_static("https://evil.example"));
        assert!(!local_request_headers_allowed(&cross_origin, 18789));

        cross_origin.insert(header::ORIGIN, HeaderValue::from_static("null"));
        assert!(!local_request_headers_allowed(&cross_origin, 18789));

        // Browser cross-site GET/POST via Sec-Fetch-Site must be rejected.
        let mut cross_site = HeaderMap::new();
        cross_site.insert(header::HOST, HeaderValue::from_static("localhost:18789"));
        cross_site.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!local_request_headers_allowed(&cross_site, 18789));
    }

    struct AuditTempDir(PathBuf);
    impl AuditTempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "biro-audit-{tag}-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for AuditTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn sec02_serve_static_rejects_traversal_drive_prefix_and_unc() {
        let dir = AuditTempDir::new("static");
        let nested = dir.path().join("vendor");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("ok.js"), "console.log(1);").unwrap();

        assert!(resolve_safe_static_path(dir.path(), "vendor/ok.js").await.is_ok());
        assert_eq!(
            resolve_safe_static_path(dir.path(), "vendor/missing.js").await,
            Err(StatusCode::NOT_FOUND)
        );
        for bad in [
            "../Cargo.toml",
            "vendor/../../Cargo.toml",
            "C:/Windows/win.ini",
            r"C:\Windows\win.ini",
            r"\Windows\win.ini",
            r"\\127.0.0.1\c$\Windows\win.ini",
            "ok.js:stream",
            "/etc/passwd",
        ] {
            assert_eq!(
                resolve_safe_static_path(dir.path(), bad).await,
                Err(StatusCode::FORBIDDEN),
                "expected FORBIDDEN for static path {bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn sec01_sec02_live_embedded_server_enforces_host_origin_static_and_cors() {
        let data_dir = AuditTempDir::new("data");
        let web_dir = AuditTempDir::new("web");
        std::fs::write(web_dir.path().join("index.html"), "<!doctype html><title>ok</title>").unwrap();
        std::fs::write(web_dir.path().join("app.js"), "console.log('ok');").unwrap();

        let (addr, handle) = start_embedded_server(
            data_dir.path().to_path_buf(),
            web_dir.path().to_path_buf(),
            0,
            "audit-test-device",
        )
        .await
        .unwrap();

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://{addr}");

        // Valid loopback request succeeds and does not emit wildcard CORS.
        let health = client.get(format!("{base}/api/health")).send().await.unwrap();
        assert_eq!(health.status(), StatusCode::OK);
        assert!(health.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

        // Valid static asset succeeds and includes security headers (SEC-07).
        let index_resp = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(index_resp.status(), StatusCode::OK);
        assert_eq!(
            index_resp.headers().get("x-content-type-options").and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            index_resp.headers().get("x-frame-options").and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert!(index_resp.headers().get("content-security-policy").is_some());

        let asset = client.get(format!("{base}/assets/app.js")).send().await.unwrap();
        assert_eq!(asset.status(), StatusCode::OK);
        assert_eq!(
            asset.headers().get("x-content-type-options").and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );

        // SEC-06: api_cast_push must reject arbitrary public URL not owned by catalog/hub/configured source.
        let unauth_cast = client
            .post(format!("{base}/api/cast/push"))
            .json(&json!({
                "kind": "lan_url",
                "stream_url": "https://example.com/unregistered-video.mp4",
                "use_proxy": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_cast.status(), StatusCode::OK);
        let cast_body: Value = unauth_cast.json().await.unwrap();
        assert_eq!(cast_body["ok"], false);

        // DNS Rebinding Host spoof is rejected with 403.
        let rebind = client
            .get(format!("{base}/api/health"))
            .header(header::HOST, format!("evil.example:{}", addr.port()))
            .send()
            .await
            .unwrap();
        assert_eq!(rebind.status(), StatusCode::FORBIDDEN);

        // Foreign Origin is rejected with 403.
        let foreign_origin = client
            .post(format!("{base}/api/play/fastest"))
            .header(header::ORIGIN, "https://evil.example")
            .json(&json!({"candidates": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(foreign_origin.status(), StatusCode::FORBIDDEN);

        // Cross-site Sec-Fetch-Site is rejected with 403.
        let cross_site = client
            .get(format!("{base}/api/user-state/export"))
            .header("sec-fetch-site", "cross-site")
            .send()
            .await
            .unwrap();
        assert_eq!(cross_site.status(), StatusCode::FORBIDDEN);

        // Windows drive-prefix path traversal on /assets/{*path} is rejected with 403.
        let trav = client
            .get(format!("{base}/assets/C:/Windows/win.ini"))
            .send()
            .await
            .unwrap();
        assert_eq!(trav.status(), StatusCode::FORBIDDEN);

        handle.abort();
    }

    #[test]
    fn perf02_and_perf04_benchmark_img_ram_cache_and_dlna_ctor() {
        let ram = RwLock::new(HashMap::new());
        let payload = axum::body::Bytes::from(vec![0xABu8; 512 * 1024]); // 512 KiB HD poster
        for i in 0..200usize {
            insert_img_ram_cache(&ram, format!("img:1920:true:https://cdn.example/{i}.jpg"), "image/jpeg".into(), payload.clone());
        }
        let (entries, resident_bytes) = {
            let g = ram.read().unwrap();
            let bytes: usize = g.values().map(|(_, b, _)| b.len()).sum();
            (g.len(), bytes)
        };
        assert!(
            resident_bytes <= IMG_RAM_CACHE_MAX_BYTES,
            "img_ram_cache must stay within byte budget"
        );
        let keys: Vec<String> = ram.read().unwrap().keys().cloned().collect();
        let t0 = Instant::now();
        let mut checksum = 0usize;
        for i in 0..1000usize {
            let k = &keys[i % keys.len()];
            if let Ok(g) = ram.read() {
                if let Some((_ct, bytes, _ts)) = g.get(k) {
                    let cloned = bytes.clone();
                    checksum = checksum.wrapping_add(cloned.len());
                }
            }
        }
        let hit_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "PERF02_AFTER: 200x512KiB inserts -> entries={entries}, resident={:.2} MiB (cap {:.0} MiB); 1000 RAM hits = {hit_ms:.2} ms (checksum={checksum})",
            resident_bytes as f64 / (1024.0 * 1024.0),
            IMG_RAM_CACHE_MAX_BYTES as f64 / (1024.0 * 1024.0)
        );

        let shared = Arc::new(core_casting::dlna::DlnaController::new().unwrap());
        let t1 = Instant::now();
        for _ in 0..100 {
            let _ = Arc::clone(&shared);
        }
        let dlna_ms = t1.elapsed().as_secs_f64() * 1000.0;
        println!("PERF04_DLNA_CTOR_AFTER: 100x shared Arc<DlnaController> reuse = {dlna_ms:.4} ms");
    }

}
