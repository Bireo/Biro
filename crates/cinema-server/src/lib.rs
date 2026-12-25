//! Personal Cinema Full-Stack Rust Web Server (`cinema-server`):
//! Serves the Netflix × Apple TV Web UI + live auto-updating free catalogs (Cinemeta / Bangumi / TVMaze)
//! + WebP 500MB LRU image proxy + CORS-clean HTTP 206 Range & HLS streaming proxy
//! + real Rust core-hw DXGI 1.6 probe, SQLite watch progress, Local/SMB/WebDAV/Alist/Jellyfin/Stremio, and DLNA/Handoff.

mod catalog;
mod ocr_purify;
mod packs;
mod vod;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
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
}

#[derive(Clone)]
struct AppState {
    core: Arc<CinemaCore>,
    img_cache: Arc<Mutex<LruCacheManager>>,
    catalog: Arc<LiveCatalogCache>,
    http: Client,
    img_http: Client,
    stream_http: Client,
    web_root: PathBuf,
    /// Registered remote Stremio addon manifests persisted in memory/SQLite.
    addons: Arc<RwLock<Vec<Value>>>,
    /// Mounted user sources list for UI visibility.
    mounted_sources: Arc<RwLock<Vec<Value>>>,
    /// Map of token -> local/remote stream target for same-origin CORS-safe media proxy.
    media_tokens: Arc<RwLock<HashMap<String, ProxiedTarget>>>,
    /// Ultra-fast RAM poster cache (key -> (content_type, bytes, inserted_at)) — <0.2ms hit, zero Mutex stall!
    img_ram_cache: Arc<RwLock<HashMap<String, (String, Vec<u8>, Instant)>>>,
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
    /// Pre-fetched first-2 `.ts` segment RAM cache (segment_url -> (content_type, bytes, inserted_at)).
    hls_seg_cache: Arc<RwLock<HashMap<String, (String, Vec<u8>, Instant)>>>,
}

#[derive(Clone)]
struct ProxiedTarget {
    url_or_path: String,
    headers: HashMap<String, String>,
}

/// Starts the embedded Personal Cinema Axum server on `127.0.0.1:<port>` (pass `0` for ephemeral port)
/// and returns the bound address + background server task handle. Used by both standalone CLI and Windows Desktop App.
pub async fn start_embedded_server(
    data_dir: PathBuf,
    web_root: PathBuf,
    port: u16,
    device_id: &str,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), String> {
    let _ = std::fs::create_dir_all(&data_dir);

    let core = Arc::new(
        CinemaCore::init(&data_dir, device_id)
            .map_err(|e| format!("failed to init CinemaCore: {e}"))?,
    );
    let db = LocalDatabase::open(data_dir.join("cinema.db"))
        .map_err(|e| format!("failed to open cinema.db: {e}"))?;
    let img_cache = Arc::new(Mutex::new(
        LruCacheManager::new(data_dir.join("cache"), db, DEFAULT_CACHE_QUOTA_BYTES)
            .map_err(|e| format!("failed to open lru cache: {e}"))?,
    ));

    let http = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_millis(2500))
        .timeout(Duration::from_secs(12))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(32)
        .build()
        .expect("http client");

    let img_http = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_millis(1600))
        .timeout(Duration::from_millis(3400))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(48)
        .build()
        .expect("img http client");

    let stream_http = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_millis(2200))
        .timeout(Duration::from_secs(16))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(64)
        .build()
        .expect("stream http client");

    let saved_vod: Option<Vec<vod::VodSourceConfig>> = core
        .get_setting("vod_sources_v2")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok());

    let saved_packs_cfg: Option<packs::PackDownloadConfig> = core
        .get_setting("packs_config_v1")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok());
    let packs_mgr = packs::PackManager::new(data_dir.clone(), saved_packs_cfg);

    let state = AppState {
        core,
        img_cache,
        catalog: Arc::new(LiveCatalogCache::new(saved_vod)),
        http,
        img_http,
        stream_http,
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
        media_tokens: Arc::new(RwLock::new(HashMap::new())),
        img_ram_cache: Arc::new(RwLock::new(HashMap::new())),
        img_inflight: Arc::new(Mutex::new(HashMap::new())),
        packs: packs_mgr,
        img_neg_cache: Arc::new(RwLock::new(HashMap::new())),
        img_host_failures: Arc::new(RwLock::new(HashMap::new())),
        hls_manifest_cache: Arc::new(RwLock::new(HashMap::new())),
        hls_seg_cache: Arc::new(RwLock::new(HashMap::new())),
    };

    // Start LAN Handoff HTTP receiver automatically.
    let _ = state
        .core
        .start_lan_handoff_receiver(SocketAddr::from(([0, 0, 0, 0], 0)), "Personal Cinema Web Host")
        .await;

    // Warm up live catalog AND top hero/poster keys matching exact browser imgProxy parameters for instant RAM-HIT!
    let warm_state = state.clone();
    tokio::spawn(async move {
        let discover = warm_state.catalog.get_discover(false, true).await;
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
        // Static Web App
        .route("/", get(serve_index))
        .route("/assets/{*path}", get(serve_static))
        // Live Catalog, Faceted Full-Library Browse, Personalized Reco, Search, Calendar & Detail
        .route("/api/discover", get(api_discover))
        .route("/api/catalog", get(api_catalog))
        .route("/api/recommend", post(api_recommend))
        .route("/api/search", get(api_search))
        .route("/api/detail/{kind}/{id}", get(api_detail))
        // Multi-source MacCMS VOD Manager & ziyuanzhan Sync
        .route("/api/vod/sources", get(api_list_vod_sources))
        .route("/api/vod/sources/toggle", post(api_toggle_vod_source))
        .route("/api/vod/sources/add", post(api_add_vod_source))
        .route("/api/vod/sources/sync-ziyuanzhan", post(api_sync_ziyuanzhan))
        // Ultra-fast RAM + WebP 500MB LRU Image Proxy with auto multi-source fallback!
        .route("/api/img", get(api_image_proxy))
        // Same-origin CORS-safe Video/HLS 206 Range Proxy + Multi-line Fastest Racer + Segment Prefetch
        .route("/api/play/register", post(api_register_stream))
        .route("/api/play/fastest", post(api_fastest_stream))
        .route("/api/media/{token}", get(api_media_proxy).head(api_media_proxy))
        .route("/api/hls-proxy", get(api_hls_proxy))
        // Hardware DXGI, Player Plan, Hints, Watchdog & Watch Progress
        .route("/api/hardware", get(api_hardware))
        .route("/api/player/plan", post(api_player_plan))
        .route("/api/player/hint", post(api_player_hint))
        .route("/api/player/hint/dismiss", post(api_dismiss_hint))
        .route("/api/player/watchdog", post(api_watchdog))
        .route("/api/player/stage", post(api_configure_stage))
        .route("/api/progress", get(api_list_progress).post(api_save_progress))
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
        .route(
            "/api/purify/classify-lines",
            post(api_purify_classify_lines),
        )
        // Optional Modular Resource Packs & Multi-Mirror Developer Config
        .route("/api/packs", get(api_packs_list))
        .route("/api/packs/config", post(api_packs_save_config))
        .route("/api/packs/probe-mirrors", post(api_packs_probe_mirrors))
        .route("/api/packs/install", post(api_packs_install))
        .route("/api/packs/cancel", post(api_packs_cancel))
        .route("/api/packs/uninstall", post(api_packs_uninstall))
        .route("/api/packs/verify", post(api_packs_verify))
        // Persisted User Settings
        .route("/api/settings", get(api_get_settings).post(api_save_settings))
        // Library, Sources, Stremio Addons, Sync, Casting & Cache
        .route("/api/library", get(api_library))
        .route("/api/sources/scan-local", post(api_scan_local))
        .route("/api/sources/scan-remote", post(api_scan_remote))
        .route("/api/sources/stremio", post(api_install_stremio))
        .route("/api/sync/run", post(api_run_sync))
        .route("/api/cast/dlna", get(api_discover_dlna))
        .route("/api/cache", get(api_cache_usage))
        .route("/api/cache/quota", post(api_cache_quota))
        .route("/api/cache/clear", post(api_cache_clear))
        .with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr} failed: {e}"))?;
    let bound_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?;
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((bound_addr, handle))
}

// ======================== Static Files ========================

async fn serve_index(State(state): State<AppState>) -> Response {
    serve_file(state.web_root.join("index.html")).await
}

async fn serve_static(State(state): State<AppState>, Path(path): Path<String>) -> Response {
    if path.contains("..") {
        return StatusCode::FORBIDDEN.into_response();
    }
    serve_file(state.web_root.join(path)).await
}

async fn serve_file(path: PathBuf) -> Response {
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let ct = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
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
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, ct)
                .header(header::CACHE_CONTROL, "no-cache")
                .body(Body::from(bytes))
                .unwrap()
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
    Json(json!({ "ok": true, "catalog": page }))
}

async fn api_recommend(
    State(state): State<AppState>,
    Json(req): Json<catalog::TasteProfileReq>,
) -> Json<Value> {
    let rec = state.catalog.recommend_personalized(&req).await;
    Json(json!({ "ok": true, "recommend": rec }))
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
    let (mut results, stats) = state.catalog.search_all(&query, filter_lq).await;
    let q_lower = query.to_ascii_lowercase();
    if !q_lower.is_empty() {
        let local_matches: Vec<WebMediaCard> = state
            .core
            .list_library(None, 200)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.title.to_ascii_lowercase().contains(&q_lower))
            .map(media_item_to_card)
            .collect();
        for m in local_matches {
            results.insert(0, m);
        }
    }
    Json(json!({
        "ok": true,
        "query": query,
        "results": results,
        "stats": stats,
    }))
}

async fn api_detail(
    State(state): State<AppState>,
    Path((kind, id)): Path<(String, String)>,
) -> Response {
    // Check local mounted library first if ID matches.
    if let Ok(local) = state.core.list_library(None, 300) {
        if let Some(found) = local.into_iter().find(|m| m.id == id) {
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

    match state.catalog.get_detail(&kind, &id).await {
        Some(detail) => Json(json!({ "ok": true, "detail": detail })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Media not found" })),
        )
            .into_response(),
    }
}

// ======================== Multi-Source MacCMS VOD Manager ========================

async fn api_list_vod_sources(State(state): State<AppState>) -> Json<Value> {
    let sources = state.catalog.list_vod_sources().await;
    Json(json!({ "ok": true, "sources": sources }))
}

#[derive(Deserialize)]
struct ToggleVodReq {
    id: String,
    enabled: bool,
}

async fn api_toggle_vod_source(
    State(state): State<AppState>,
    Json(req): Json<ToggleVodReq>,
) -> Json<Value> {
    let mut sources = state.catalog.list_vod_sources().await;
    for s in sources.iter_mut() {
        if s.id == req.id {
            s.enabled = req.enabled;
        }
    }
    state.catalog.set_vod_sources(sources.clone()).await;
    let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
    Json(json!({ "ok": true, "sources": sources }))
}

#[derive(Deserialize)]
struct AddVodReq {
    name: String,
    api_url: String,
    #[serde(default)]
    ad_free: bool,
}

async fn api_add_vod_source(
    State(state): State<AppState>,
    Json(req): Json<AddVodReq>,
) -> Json<Value> {
    let url = req.api_url.trim().to_string();
    let name = req.name.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) || name.is_empty() {
        return Json(json!({ "ok": false, "error": "请填写有效的片源名称与 HTTP(S) 接口地址" }));
    }
    let mut sources = state.catalog.list_vod_sources().await;
    let id = format!("vod:custom:{}", uuid::Uuid::new_v4().simple());
    sources.push(vod::VodSourceConfig {
        id,
        name,
        api_url: url,
        enabled: true,
        ad_free: req.ad_free,
        priority: (sources.len() as u8).saturating_add(1),
        last_latency_ms: None,
        status: "自定义 · 在线".into(),
    });
    state.catalog.set_vod_sources(sources.clone()).await;
    let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
    Json(json!({ "ok": true, "sources": sources }))
}

async fn api_sync_ziyuanzhan(State(state): State<AppState>) -> Json<Value> {
    match state.catalog.sync_ziyuanzhan().await {
        Ok(added) => {
            let sources = state.catalog.list_vod_sources().await;
            let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
            Json(json!({
                "ok": true,
                "added_count": added.len(),
                "sources": sources,
            }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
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

fn is_host_cooled_down(state: &AppState, url_str: &str) -> bool {
    let Ok(parsed) = Url::parse(url_str) else { return false; };
    let Some(host) = parsed.host_str() else { return false; };
    if let Ok(map) = state.img_host_failures.read() {
        if let Some((fails, last)) = map.get(host) {
            if *fails >= 3 && last.elapsed() < Duration::from_secs(60) {
                return true;
            }
        }
    }
    false
}

fn record_host_result(state: &AppState, url_str: &str, ok: bool) {
    let Ok(parsed) = Url::parse(url_str) else { return; };
    let Some(host) = parsed.host_str() else { return; };
    if let Ok(mut map) = state.img_host_failures.write() {
        if ok {
            map.remove(host);
        } else {
            let entry = map.entry(host.to_string()).or_insert((0, Instant::now()));
            if entry.1.elapsed() > Duration::from_secs(90) {
                *entry = (1, Instant::now());
            } else {
                entry.0 = entry.0.saturating_add(1);
                entry.1 = Instant::now();
            }
        }
    }
}

async fn fetch_single_upstream_image(state: &AppState, url: &str) -> Option<(String, Vec<u8>)> {
    if !is_allowed_image_host(url) || is_host_cooled_down(state, url) {
        return None;
    }
    if let Ok(neg) = state.img_neg_cache.read() {
        if neg.get(url).is_some_and(|t| t.elapsed() < Duration::from_secs(180)) {
            return None;
        }
    }

    let mut req = state
        .img_http
        .get(url)
        .header(header::ACCEPT, "image/webp,image/avif,image/png,image/jpeg,image/*,*/*;q=0.8");
    if url.contains("bgm.tv") {
        req = req.header(header::REFERER, "https://bgm.tv/");
    } else if url.contains("douban") {
        req = req.header(header::REFERER, "https://movie.douban.com/");
    }

    let resp = match req.send().await {
        Ok(r) if r.status().is_success() => r,
        _ => {
            record_host_result(state, url, false);
            if let Ok(mut neg) = state.img_neg_cache.write() {
                if neg.len() > 1200 { neg.clear(); }
                neg.insert(url.to_string(), Instant::now());
            }
            return None;
        }
    };
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    if !ct.to_ascii_lowercase().starts_with("image/") && !ct.contains("octet-stream") {
        record_host_result(state, url, false);
        return None;
    }
    let bytes = match resp.bytes().await {
        Ok(b) if b.len() >= 128 => b.to_vec(),
        _ => {
            record_host_result(state, url, false);
            return None;
        }
    };
    record_host_result(state, url, true);
    Some((ct, bytes))
}

async fn fetch_and_cache_image(
    state: &AppState,
    primary_url: &str,
    max_w: u32,
    preserve_raw: bool,
) -> Option<(String, Vec<u8>, &'static str)> {
    let cache_key = format!("img:{max_w}:{preserve_raw}:{primary_url}");

    // 1. Instant lock-free RAM cache (<0.2ms, zero disk/SQLite Mutex lock!)
    if let Ok(ram) = state.img_ram_cache.read() {
        if let Some((ct, bytes, ts)) = ram.get(&cache_key) {
            if ts.elapsed() < Duration::from_secs(3600) {
                return Some((ct.clone(), bytes.clone(), "RAM-HIT"));
            }
        }
    }

    // 2. Non-blocking SQLite/disk LRU cache check on blocking thread pool!
    let cache_arc = state.img_cache.clone();
    let key_disk = cache_key.clone();
    let disk_hit = tokio::task::spawn_blocking(move || {
        let path = cache_arc.lock().ok()?.get(&key_disk).ok()??.path;
        let bytes = std::fs::read(&path).ok()?;
        let ct = match path.extension().and_then(|e| e.to_str()) {
            Some("png") => "image/png",
            Some("jpg") | Some("jpeg") => "image/jpeg",
            _ => "image/webp",
        }
        .to_string();
        Some((ct, bytes))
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
        let _ = tokio::time::timeout(Duration::from_secs(4), notify.notified()).await;
        if let Ok(ram) = state.img_ram_cache.read() {
            if let Some((ct, bytes, _)) = ram.get(&cache_key) {
                return Some((ct.clone(), bytes.clone(), "COALESCED-HIT"));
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
    if fetched.is_none() {
        let fallbacks = state.catalog.get_poster_fallbacks(primary_url).await;
        for fb in fallbacks {
            if let Some(hit) = fetch_single_upstream_image(state, &fb).await {
                fetched = Some(hit);
                break;
            }
        }
    }
    let (upstream_ct, raw_bytes) = fetched?;

    // Store compact images directly without CPU WebP stall; transcode only huge >550KB assets on blocking pool.
    let (final_ct, final_bytes, tag) =
        if preserve_raw || upstream_ct.contains("webp") || raw_bytes.len() <= 550 * 1024 {
            let ext = if upstream_ct.contains("png") {
                "png"
            } else if upstream_ct.contains("webp") {
                "webp"
            } else {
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

    insert_img_ram_cache(
        &state.img_ram_cache,
        cache_key,
        final_ct.clone(),
        final_bytes.clone(),
    );
    Some((final_ct, final_bytes, tag))
}

/// Partial oldest-25% eviction keeps hot posters permanently warm in RAM instead of clearing all 480 at once.
fn insert_img_ram_cache(
    ram_lock: &RwLock<HashMap<String, (String, Vec<u8>, Instant)>>,
    key: String,
    ct: String,
    bytes: Vec<u8>,
) {
    if let Ok(mut ram) = ram_lock.write() {
        if ram.len() >= 520 {
            let mut entries: Vec<(String, Instant)> = ram
                .iter()
                .map(|(k, (_, _, ts))| (k.clone(), *ts))
                .collect();
            entries.sort_by_key(|(_, ts)| *ts);
            for (old_k, _) in entries.into_iter().take(130) {
                ram.remove(&old_k);
            }
        }
        ram.insert(key, (ct, bytes, Instant::now()));
    }
}

fn is_safe_public_http_url(url_str: &str, allow_lan: bool) -> bool {
    let Ok(parsed) = Url::parse(url_str) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    if h.starts_with("169.254.") || h == "0.0.0.0" || h == "[::]" || h == "metadata.google.internal" {
        return false;
    }
    if !allow_lan && (h == "localhost" || h == "127.0.0.1" || h == "[::1]") {
        return false;
    }
    true
}

fn is_allowed_image_host(url_str: &str) -> bool {
    is_safe_public_http_url(url_str, true)
}

async fn api_image_proxy(State(state): State<AppState>, Query(q): Query<ImgQuery>) -> Response {
    if !is_allowed_image_host(&q.url) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let max_w = q.w.unwrap_or(640).clamp(160, 1920);
    let preserve_raw = parse_bool_flag(q.raw.as_deref()) || q.url.contains("/logo/");

    match fetch_and_cache_image(&state, &q.url, max_w, preserve_raw).await {
        Some((ct, bytes, cache_tag)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, ct)
            .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
            .header("X-Cinema-Cache", cache_tag)
            .body(Body::from(bytes))
            .unwrap(),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::CACHE_CONTROL, "public, max-age=120")
            .body(Body::empty())
            .unwrap(),
    }
}

// ======================== CORS-Clean Media & HLS Range Proxy ========================

#[derive(Deserialize)]
struct RegisterStreamReq {
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    raw: bool,
}

async fn api_register_stream(
    State(state): State<AppState>,
    Json(req): Json<RegisterStreamReq>,
) -> Json<Value> {
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let is_hls = req.url.to_ascii_lowercase().contains(".m3u8");
    if let Ok(mut map) = state.media_tokens.write() {
        if map.len() > 64 {
            map.clear();
        }
        map.insert(
            token.clone(),
            ProxiedTarget {
                url_or_path: req.url.clone(),
                headers: req.headers,
            },
        );
    }

    let proxy_url = if is_hls && (req.url.starts_with("http://") || req.url.starts_with("https://")) {
        let enc = url::form_urlencoded::byte_serialize(req.url.as_bytes()).collect::<String>();
        let raw_q = if req.raw { "&raw=1" } else { "" };
        format!("/api/hls-proxy?url={enc}{raw_q}")
    } else {
        format!("/api/media/{token}")
    };

    Json(json!({
        "ok": true,
        "token": token,
        "proxy_url": proxy_url,
        "is_hls": is_hls,
        "raw": req.raw,
    }))
}

/// Proxies local/NAS files or upstream MP4s with full HTTP 206 Range and same-origin headers
/// so WebGL 2.0 real-time Super-Res / Zhencai shaders work with zero CORS taint.
async fn api_media_proxy(
    State(state): State<AppState>,
    Path(token): Path<String>,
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

    if target.url_or_path.starts_with("http://") || target.url_or_path.starts_with("https://") {
        proxy_http_stream(&state.http, &target.url_or_path, &target.headers, &req_headers).await
    } else {
        proxy_local_file(&target.url_or_path, &req_headers).await
    }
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

/// Unified lossless M3U8 cleaner & URL rewriter used across all 3 HLS entry points
/// (`api_fastest_stream`, `spawn_hls_prefetch`, `api_hls_proxy`), enforcing SSRF checks on 4KB TS probes.
async fn clean_and_rewrite_m3u8(
    state: &AppState,
    final_url: &Url,
    playlist: &str,
    clean_enabled: bool,
    raw_bypass: bool,
) -> (String, String, HlsCleanStats) {
    let (cleaned, stats) = if clean_enabled && !raw_bypass && !playlist.contains("#EXT-X-STREAM-INF") {
        let client = state.stream_http.clone();
        let rep = clean_m3u8_playlist_with_probe(final_url, playlist, move |seg_url| {
            let http = client.clone();
            async move {
                if !is_allowed_hls_url(&seg_url) {
                    return None;
                }
                let resp = http
                    .get(&seg_url)
                    .header(header::RANGE, "bytes=0-4095")
                    .timeout(Duration::from_millis(150))
                    .send()
                    .await
                    .ok()?;
                if !resp.status().is_success() && resp.status() != StatusCode::PARTIAL_CONTENT {
                    return None;
                }
                let bytes = resp.bytes().await.ok()?;
                Some(bytes[..bytes.len().min(4096)].to_vec())
            }
        })
        .await;
        (rep.cleaned_playlist, rep.stats)
    } else {
        (playlist.to_string(), HlsCleanStats::default())
    };

    let rewritten = rewrite_m3u8_urls(final_url, &cleaned, raw_bypass);
    (cleaned, rewritten, stats)
}

#[derive(Deserialize)]
struct FastestStreamReq {
    candidates: Vec<String>,
    #[serde(default)]
    raw: bool,
}

/// Races up to 4 candidate M3U8 lines concurrently, caches the fastest winning manifest in RAM
/// keyed by `(url, clean_enabled)`, AND prefetches its post-clean first 2 `.ts` segments into RAM!
async fn api_fastest_stream(
    State(state): State<AppState>,
    Json(req): Json<FastestStreamReq>,
) -> Json<Value> {
    let candidates: Vec<(usize, String)> = req
        .candidates
        .into_iter()
        .enumerate()
        .take(4)
        .filter(|(_, u)| is_allowed_hls_url(u) && u.to_ascii_lowercase().contains(".m3u8"))
        .collect();

    if candidates.is_empty() {
        return Json(json!({ "ok": false }));
    }

    let raw_bypass = req.raw;
    let clean_enabled = !raw_bypass && pref_bool(&state, "scrubM3u8Ads", true);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(usize, String, Url, String)>(4);

    for (idx, raw_url) in candidates {
        let client = state.stream_http.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let Ok(resp) = client
                .get(&raw_url)
                .timeout(Duration::from_millis(2800))
                .send()
                .await
            else {
                return;
            };
            if !resp.status().is_success() {
                return;
            }
            let final_url = resp.url().clone();
            if let Ok(text) = resp.text().await {
                if text.contains("#EXTM3U") {
                    let _ = tx.send((idx, raw_url, final_url, text)).await;
                }
            }
        });
    }
    drop(tx);

    if let Some((win_idx, win_url, final_url, text)) = rx.recv().await {
        let (cleaned, rewritten, stats) =
            clean_and_rewrite_m3u8(&state, &final_url, &text, clean_enabled, raw_bypass).await;
        if let Ok(mut cache) = state.hls_manifest_cache.write() {
            if cache.len() > 64 {
                cache.clear();
            }
            cache.insert(
                (win_url.clone(), clean_enabled),
                CachedManifest {
                    rewritten,
                    stats: stats.clone(),
                    inserted_at: Instant::now(),
                },
            );
        }
        // Immediately prefetch post-clean first 2 segments (or child media playlist!) into RAM!
        spawn_hls_prefetch(state.clone(), final_url, cleaned, clean_enabled, raw_bypass);

        let enc: String = url::form_urlencoded::byte_serialize(win_url.as_bytes()).collect();
        let raw_q = if raw_bypass { "&raw=1" } else { "" };
        return Json(json!({
            "ok": true,
            "best_index": win_idx,
            "proxy_url": format!("/api/hls-proxy?url={enc}{raw_q}"),
            "is_hls": true,
            "clean_stats": stats,
        }));
    }

    Json(json!({ "ok": false }))
}

fn spawn_hls_prefetch(
    state: AppState,
    base_url: Url,
    playlist: String,
    clean_enabled: bool,
    raw_bypass: bool,
) {
    tokio::spawn(async move {
        let mut media_base = base_url;
        let mut media_text = playlist;
        if media_text.contains("#EXT-X-STREAM-INF") {
            let first_variant = media_text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#'))
                .and_then(|u| media_base.join(u).ok());
            if let Some(var_url) = first_variant {
                let var_str = var_url.to_string();
                if is_allowed_hls_url(&var_str) {
                    if let Ok(resp) = state
                        .stream_http
                        .get(&var_str)
                        .timeout(Duration::from_millis(3200))
                        .send()
                        .await
                    {
                        if resp.status().is_success() {
                            let f_url = resp.url().clone();
                            if let Ok(txt) = resp.text().await {
                                let (cl, rw, stats) = clean_and_rewrite_m3u8(
                                    &state,
                                    &f_url,
                                    &txt,
                                    clean_enabled,
                                    raw_bypass,
                                )
                                .await;
                                if let Ok(mut cache) = state.hls_manifest_cache.write() {
                                    if cache.len() > 64 {
                                        cache.clear();
                                    }
                                    cache.insert(
                                        (var_str, clean_enabled),
                                        CachedManifest {
                                            rewritten: rw,
                                            stats,
                                            inserted_at: Instant::now(),
                                        },
                                    );
                                }
                                media_base = f_url;
                                media_text = cl;
                            }
                        }
                    }
                }
            }
        }

        // Prefetch the post-clean real program opening 2 segments (never wasting bandwidth on removed ads!).
        let seg_urls: Vec<String> = media_text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| media_base.join(l).ok().map(|u| u.to_string()))
            .filter(|u| is_allowed_hls_url(u))
            .take(2)
            .collect();

        for seg_url in seg_urls {
            let st = state.clone();
            tokio::spawn(async move {
                if let Ok(resp) = st
                    .stream_http
                    .get(&seg_url)
                    .timeout(Duration::from_secs(6))
                    .send()
                    .await
                {
                    if resp.status().is_success() {
                        let ct = resp
                            .headers()
                            .get(header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("video/mp2t")
                            .to_string();
                        if let Ok(bytes) = resp.bytes().await {
                            if bytes.len() <= 8 * 1024 * 1024 {
                                if let Ok(mut cache) = st.hls_seg_cache.write() {
                                    if cache.len() >= 18 {
                                        cache.clear();
                                    }
                                    cache.insert(seg_url, (ct, bytes.to_vec(), Instant::now()));
                                }
                            }
                        }
                    }
                }
            });
        }
    });
}

const EXPOSED_CINEMA_HEADERS: &str =
    "X-Cinema-Ads-Removed, X-Cinema-Ads-Skipped-Sec, X-Cinema-Ads-Circuit-Broken, X-Cinema-Manifest-Cache";

fn build_hls_manifest_response(body: String, stats: &HlsCleanStats, cache_hit: bool) -> Response {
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
    if cache_hit {
        b = b.header("X-Cinema-Manifest-Cache", "HIT");
    }
    b.body(Body::from(body)).unwrap()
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

    let is_playlist = q.url.to_ascii_lowercase().contains(".m3u8");
    if !is_playlist {
        if req_headers.get(header::RANGE).is_none() {
            if let Ok(cache) = state.hls_seg_cache.read() {
                if let Some((ct, bytes, ts)) = cache.get(&q.url) {
                    if ts.elapsed() < Duration::from_secs(90) {
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, ct.clone())
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
                            .header("X-Cinema-Seg-Cache", "HIT")
                            .body(Body::from(bytes.clone()))
                            .unwrap();
                    }
                }
            }
        }
        return proxy_http_stream(&state.stream_http, &q.url, &HashMap::new(), &req_headers).await;
    }

    let raw_bypass = q.raw == Some(1);
    let clean_enabled = !raw_bypass && pref_bool(&state, "scrubM3u8Ads", true);

    // Instant RAM hit keyed by (raw_url, clean_enabled) -> ?raw=1 NEVER receives a scrubbed cache!
    if let Ok(cache) = state.hls_manifest_cache.read() {
        if let Some(entry) = cache.get(&(q.url.clone(), clean_enabled)) {
            if entry.inserted_at.elapsed() < Duration::from_secs(45) {
                return build_hls_manifest_response(entry.rewritten.clone(), &entry.stats, true);
            }
        }
    }

    let resp = match state
        .stream_http
        .get(&q.url)
        .timeout(Duration::from_secs(7))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        _ => return StatusCode::BAD_GATEWAY.into_response(),
    };
    let final_url = resp.url().clone();
    let Ok(text) = resp.text().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };

    let (cleaned, rewritten, stats) =
        clean_and_rewrite_m3u8(&state, &final_url, &text, clean_enabled, raw_bypass).await;
    if let Ok(mut cache) = state.hls_manifest_cache.write() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(
            (q.url.clone(), clean_enabled),
            CachedManifest {
                rewritten: rewritten.clone(),
                stats: stats.clone(),
                inserted_at: Instant::now(),
            },
        );
    }
    spawn_hls_prefetch(state.clone(), final_url, cleaned, clean_enabled, raw_bypass);
    build_hls_manifest_response(rewritten, &stats, false)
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

async fn proxy_http_stream(
    client: &Client,
    url: &str,
    extra_headers: &HashMap<String, String>,
    req_headers: &HeaderMap,
) -> Response {
    let mut req = client.get(url);
    for (k, v) in extra_headers {
        req = req.header(k, v);
    }
    if let Some(range) = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        req = req.header(header::RANGE, range);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(_) => return StatusCode::BAD_GATEWAY.into_response(),
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_CINEMA_HEADERS)
        .header(header::ACCEPT_RANGES, "bytes");
    for name in [header::CONTENT_TYPE, header::CONTENT_LENGTH, header::CONTENT_RANGE] {
        if let Some(val) = resp.headers().get(&name) {
            if let Ok(hv) = HeaderValue::from_bytes(val.as_bytes()) {
                builder = builder.header(HeaderName::from(name), hv);
            }
        }
    }
    builder
        .body(Body::from_stream(resp.bytes_stream()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn proxy_local_file(path_str: &str, req_headers: &HeaderMap) -> Response {
    let mut file = match tokio::fs::File::open(path_str).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let total_len = match file.metadata().await {
        Ok(m) => m.len(),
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
        let n = (rem as usize).min(64 * 1024);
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
        .map(PathBuf::from);
    match state.core.configure_player_stage(stage, pack) {
        Ok(()) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct SaveProgressReq {
    media_id: String,
    position_ms: u64,
    duration_ms: u64,
}

async fn api_save_progress(
    State(state): State<AppState>,
    Json(req): Json<SaveProgressReq>,
) -> Json<Value> {
    let completed = req.duration_ms > 0 && req.position_ms * 100 >= req.duration_ms * 92;
    let wp = WatchProgress {
        media_id: req.media_id,
        position_ms: req.position_ms,
        duration_ms: req.duration_ms,
        completed,
        selected_audio_track: None,
        selected_subtitle_track: None,
        updated_at: Utc::now(),
    };
    match state.core.record_watch_progress(wp) {
        Ok(()) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct ProgressQuery {
    media_id: Option<String>,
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

async fn api_library(State(state): State<AppState>) -> Json<Value> {
    let items: Vec<WebMediaCard> = state
        .core
        .list_library(None, 200)
        .unwrap_or_default()
        .into_iter()
        .map(media_item_to_card)
        .collect();
    let addons = state.addons.read().map(|g| g.clone()).unwrap_or_default();
    let sources = state
        .mounted_sources
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let cache = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    Json(json!({
        "ok": true,
        "items": items,
        "addons": addons,
        "sources": sources,
        "cache": cache
    }))
}

#[derive(Deserialize)]
struct ScanLocalReq {
    path: String,
    #[serde(default)]
    is_smb: bool,
}

async fn api_scan_local(
    State(state): State<AppState>,
    Json(req): Json<ScanLocalReq>,
) -> Json<Value> {
    let sid = if req.is_smb { "smb:nas" } else { "local:disk" };
    match state.core.scan_local_or_smb(sid, &req.path, req.is_smb).await {
        Ok(items) => {
            if let Ok(mut list) = state.mounted_sources.write() {
                list.push(json!({
                    "id": sid,
                    "kind": if req.is_smb { "smb" } else { "local" },
                    "label": format!("{} · {} ({} 部)", if req.is_smb { "NAS SMB" } else { "本地目录" }, req.path, items.len()),
                    "status": "已扫描"
                }));
            }
            Json(json!({ "ok": true, "count": items.len(), "items": items.into_iter().map(media_item_to_card).collect::<Vec<_>>() }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct ScanRemoteReq {
    kind: String,
    base_url: String,
    username: Option<String>,
    password: Option<String>,
    user_id: Option<String>,
    token: Option<String>,
    root_path: Option<String>,
}

async fn api_scan_remote(
    State(state): State<AppState>,
    Json(req): Json<ScanRemoteReq>,
) -> Json<Value> {
    let sid = format!("{}:remote", req.kind);
    let res = match req.kind.as_str() {
        "webdav" => {
            state
                .core
                .scan_webdav(&sid, &req.base_url, req.username, req.password)
                .await
        }
        "alist" => {
            state
                .core
                .scan_alist(
                    &sid,
                    &req.base_url,
                    req.root_path.as_deref().unwrap_or("/"),
                    req.token,
                )
                .await
        }
        "jellyfin" | "emby" => {
            state
                .core
                .scan_jellyfin_or_emby(
                    &sid,
                    req.kind == "emby",
                    &req.base_url,
                    req.user_id.as_deref().unwrap_or(""),
                    req.token.as_deref().unwrap_or(""),
                )
                .await
        }
        other => return Json(json!({ "ok": false, "error": format!("未知协议: {other}") })),
    };

    match res {
        Ok(items) => {
            if let Ok(mut list) = state.mounted_sources.write() {
                list.push(json!({
                    "id": sid,
                    "kind": req.kind,
                    "label": format!("{} · {} ({} 部)", req.kind.to_uppercase(), req.base_url, items.len()),
                    "status": "已连接"
                }));
            }
            Json(json!({ "ok": true, "count": items.len() }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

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
    match state
        .core
        .run_webdav_oplog_sync(
            &req.webdav_url,
            req.username,
            req.password,
            vec!["ios-primary".into(), "android-primary".into()],
            req.companion_url.filter(|s| !s.trim().is_empty()),
            None,
        )
        .await
    {
        Ok(report) => Json(json!({ "ok": true, "report": report })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn api_discover_dlna(State(state): State<AppState>) -> Json<Value> {
    let dlna = state.core.discover_dlna(1200).await.unwrap_or_default();
    let peers = state
        .core
        .discover_lan_handoff_peers(800)
        .await
        .unwrap_or_default();
    Json(json!({ "ok": true, "dlna": dlna, "lan_peers": peers }))
}

async fn api_packs_list(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "packs": state.packs.list_status(),
        "mirrors": state.packs.last_mirror_probes(),
        "config": state.packs.get_config(),
    }))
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
    match state.packs.verify_pack(&req.pack_id) {
        Ok(report) => Json(json!({ "ok": true, "report": report })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

async fn api_cache_usage(State(state): State<AppState>) -> Json<Value> {
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    Json(json!({ "ok": true, "cache": report }))
}

#[derive(Deserialize)]
struct QuotaReq {
    quota_mb: u64,
}

async fn api_cache_quota(State(state): State<AppState>, Json(req): Json<QuotaReq>) -> Json<Value> {
    let freed = state
        .img_cache
        .lock()
        .ok()
        .and_then(|mut c| c.set_quota_bytes(req.quota_mb.clamp(64, 8192) * 1024 * 1024).ok())
        .unwrap_or(0);
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    Json(json!({ "ok": true, "freed_bytes": freed, "cache": report }))
}

async fn api_cache_clear(State(state): State<AppState>) -> Json<Value> {
    let freed = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.clear_category(None).ok())
        .unwrap_or(0);
    let report = state
        .img_cache
        .lock()
        .ok()
        .and_then(|c| c.usage_report().ok());
    Json(json!({ "ok": true, "freed_bytes": freed, "cache": report }))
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

fn media_item_to_card(m: core_domain::MediaItem) -> WebMediaCard {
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
        overview: m.overview.unwrap_or_else(|| format!("来源：{}", m.source_path)),
        genres: m.genres,
        poster_url: m.artwork.poster_url,
        backdrop_url: m.artwork.backdrop_url,
        clear_logo_url: m.artwork.clear_logo_url,
        runtime: m.runtime_sec.map(|s| format!("{} min", s / 60)),
        cast: vec![],
        director: vec![],
        awards: None,
        badges: vec!["本地/NAS".into(), "原画直通".into()],
        source_label: m.source_id,
        local_path: Some(m.source_path),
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
}
