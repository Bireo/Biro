//! Flutter C-ABI unified facade exposing all Phase 1–4 Cinema Core capabilities:
//! - Hardware DXGI probing & adaptive tier clamping + watchdog degradation
//! - Local / NAS SMB / WebDAV / Alist / Jellyfin / Emby live scanning & progress sync
//! - Live TMDB / Bangumi / Fanart.tv discover & ClearLogo metadata fetching
//! - 100% Stremio-compatible + xCinema superset live HTTP addon fetching
//! - Offline-first SQLite + WebDAV oplog / optional NAS Companion incremental sync
//! - Local HTTP 206 Range casting proxy, DLNA SSDP/SOAP, and LAN multi-device handoff
//! - Stage 1 (media_kit) -> Stage 2 (libmpv 0.42+ & libplacebo + Windows AI pack) switch

pub mod ffi;

use chrono::Utc;
use core_casting::dlna::{
    discover_ssdp_locations, discover_ssdp_with_hints, DlnaController, SsdpDiscoveryReport,
};
use core_casting::handoff::{
    discover_lan_peers, send_lan_handoff, CastTarget, HandoffPayload, LanHandoffServer,
    LanPeerAnnouncement,
};
use core_casting::proxy::LocalCastProxy;
use core_domain::{
    EnhancementConfig, EnhancementHint, HardwareProfile, HlcTimestamp, MediaItem, MediaKind,
    MediaSpecs, OplogEntry, PlaybackTelemetry, StreamCandidate, VideoPurifyConfig, WatchProgress,
};
use core_hw::{
    compute_capabilities, probe_local_hardware, AdaptiveWatchdog, DegradeDecision,
    HardwareCapabilities, OneShotHintAdvisor,
};
use core_metadata::clients::{BangumiCalendarDay, BangumiClient, FanartClient, TmdbClient};
use core_player::mpv_profile::{
    build_mpv_plan, MpvBackendStage, PlayerAssetPaths, ResolvedMpvPlan,
};
use core_player::orchestrator::verify_pack_sha256;
use core_sources::jellyfin_emby::{JellyfinEmbySource, MediaServerFlavor};
use core_sources::local_smb::LocalOrSmbSource;
use core_sources::stremio::{
    parse_manifest_json, parse_streams_json, StremioAddonClient, StremioManifest,
};
use core_sources::webdav_alist::{AlistSource, WebDavSource};
use core_sources::{MediaSource, ScanPolicy, ScanReport};
use core_storage::cache::{CacheUsageReport, LruCacheManager, DEFAULT_CACHE_QUOTA_BYTES};
use core_storage::db::LocalDatabase;
use core_storage::sync::{
    run_sync_cycle, CompanionWithFallbackSync, SyncReport, WebDavSyncBackend,
};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("Storage error: {0}")]
    Storage(#[from] core_storage::StorageError),
    #[error("Metadata error: {0}")]
    Metadata(#[from] core_metadata::MetadataError),
    #[error("Source error: {0}")]
    Source(#[from] core_sources::SourceError),
    #[error("Player error: {0}")]
    Player(#[from] core_player::PlayerError),
    #[error("Casting error: {0}")]
    Casting(#[from] core_casting::CastError),
    #[error("State mutex poisoned")]
    LockPoisoned,
}

/// Top-level singleton runtime held by the Flutter UI shell (or CLI).
pub struct CinemaCore {
    device_id: String,
    db: LocalDatabase,
    cache: Arc<Mutex<LruCacheManager>>,
    hardware: Arc<Mutex<HardwareProfile>>,
    watchdog: Arc<Mutex<AdaptiveWatchdog>>,
    hint_advisor: Arc<Mutex<OneShotHintAdvisor>>,
    last_hlc: Arc<Mutex<Option<HlcTimestamp>>>,
    assets: Arc<Mutex<PlayerAssetPaths>>,
    stage: Arc<Mutex<MpvBackendStage>>,
    cast_proxy: Arc<Mutex<Option<LocalCastProxy>>>,
    handoff_server: Arc<Mutex<Option<LanHandoffServer>>>,
}

impl CinemaCore {
    pub fn init(data_dir: impl AsRef<Path>, device_id: impl Into<String>) -> Result<Self, BridgeError> {
        let data_dir = data_dir.as_ref();
        let db = LocalDatabase::open(data_dir.join("cinema.db"))?;
        let cache = LruCacheManager::new(
            data_dir.join("cache"),
            db.clone(),
            DEFAULT_CACHE_QUOTA_BYTES,
        )?;
        let dismissed = db.list_dismissed_hints()?;
        let hardware = probe_local_hardware();

        Ok(Self {
            device_id: device_id.into(),
            db,
            cache: Arc::new(Mutex::new(cache)),
            hardware: Arc::new(Mutex::new(hardware)),
            watchdog: Arc::new(Mutex::new(AdaptiveWatchdog::new())),
            hint_advisor: Arc::new(Mutex::new(OneShotHintAdvisor::from_dismissed(dismissed))),
            last_hlc: Arc::new(Mutex::new(None)),
            assets: Arc::new(Mutex::new(PlayerAssetPaths {
                shaders_dir: data_dir.join("assets").join("shaders"),
                luts_dir: data_dir.join("assets").join("luts"),
                sofa_file: Some(data_dir.join("assets").join("sofa").join("cinema.sofa")),
                windows_enhancer_pack_dir: None,
            })),
            stage: Arc::new(Mutex::new(MpvBackendStage::Stage1MediaKit)),
            cast_proxy: Arc::new(Mutex::new(None)),
            handoff_server: Arc::new(Mutex::new(None)),
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn hardware_profile(&self) -> Result<HardwareProfile, BridgeError> {
        Ok(self.hardware.lock().map_err(|_| BridgeError::LockPoisoned)?.clone())
    }

    pub fn update_hardware_profile(
        &self,
        profile: HardwareProfile,
    ) -> Result<HardwareCapabilities, BridgeError> {
        let caps = compute_capabilities(&profile);
        *self.hardware.lock().map_err(|_| BridgeError::LockPoisoned)? = profile;
        Ok(caps)
    }

    pub fn hardware_capabilities(&self) -> Result<HardwareCapabilities, BridgeError> {
        let profile = self.hardware_profile()?;
        Ok(compute_capabilities(&profile))
    }

    /// Switches between Stage 1 (media_kit) and Stage 2 (custom libmpv 0.42+ & libplacebo)
    /// and optionally attaches a verified Windows VapourSynth + vs-mlrt (RIFE) enhancer pack directory.
    pub fn configure_player_stage(
        &self,
        stage: MpvBackendStage,
        windows_enhancer_pack_dir: Option<PathBuf>,
    ) -> Result<(), BridgeError> {
        *self.stage.lock().map_err(|_| BridgeError::LockPoisoned)? = stage;
        self.assets
            .lock()
            .map_err(|_| BridgeError::LockPoisoned)?
            .windows_enhancer_pack_dir = windows_enhancer_pack_dir;
        Ok(())
    }

    pub fn verify_windows_enhancer_pack(
        &self,
        file_path: impl AsRef<Path>,
        expected_sha256: &str,
    ) -> Result<bool, BridgeError> {
        Ok(verify_pack_sha256(file_path, expected_sha256)?)
    }

    // ======================== Media Source Scanning ========================

    pub async fn scan_local_or_smb(
        &self,
        source_id: &str,
        dir_path: impl Into<PathBuf>,
        is_smb: bool,
    ) -> Result<Vec<MediaItem>, BridgeError> {
        Ok(self.scan_local_or_smb_report(source_id, dir_path, is_smb, ScanPolicy::local_default()).await?.into_legacy()?)
    }

    pub async fn scan_local_or_smb_report(
        &self,
        source_id: &str,
        dir_path: impl Into<PathBuf>,
        is_smb: bool,
        policy: ScanPolicy,
    ) -> Result<ScanReport, BridgeError> {
        let source = if is_smb {
            LocalOrSmbSource::smb_share(source_id, dir_path)
        } else {
            LocalOrSmbSource::local(source_id, dir_path)
        };
        let report = source.scan_library_report(policy).await?;
        // Upsert only: an incomplete or empty scan never deletes earlier valid records.
        self.persist_items(&report.items)?;
        Ok(report)
    }

    pub async fn scan_webdav(
        &self,
        source_id: &str,
        base_url: &str,
        username: Option<String>,
        password: Option<String>,
    ) -> Result<Vec<MediaItem>, BridgeError> {
        Ok(self.scan_webdav_report(source_id, base_url, username, password, ScanPolicy::default()).await?.into_legacy()?)
    }

    pub async fn scan_webdav_report(
        &self,
        source_id: &str,
        base_url: &str,
        username: Option<String>,
        password: Option<String>,
        policy: ScanPolicy,
    ) -> Result<ScanReport, BridgeError> {
        let src = WebDavSource::new(source_id, base_url, username, password)?;
        let report = src.scan_library_report(policy).await?;
        // Upsert only: an incomplete or empty scan never deletes earlier valid records.
        self.persist_items(&report.items)?;
        Ok(report)
    }

    pub async fn scan_alist(
        &self,
        source_id: &str,
        base_url: &str,
        root_path: &str,
        token: Option<String>,
    ) -> Result<Vec<MediaItem>, BridgeError> {
        Ok(self.scan_alist_report(source_id, base_url, root_path, token, ScanPolicy::default()).await?.into_legacy()?)
    }

    pub async fn scan_alist_report(
        &self,
        source_id: &str,
        base_url: &str,
        root_path: &str,
        token: Option<String>,
        policy: ScanPolicy,
    ) -> Result<ScanReport, BridgeError> {
        let src = AlistSource::new(source_id, base_url, root_path, token)?;
        let report = src.scan_library_report(policy).await?;
        // Upsert only: an incomplete or empty scan never deletes earlier valid records.
        self.persist_items(&report.items)?;
        Ok(report)
    }

    pub async fn scan_jellyfin_or_emby(
        &self,
        source_id: &str,
        is_emby: bool,
        base_url: &str,
        user_id: &str,
        api_token: &str,
    ) -> Result<Vec<MediaItem>, BridgeError> {
        Ok(self.scan_jellyfin_or_emby_report(source_id, is_emby, base_url, user_id, api_token, ScanPolicy::default()).await?.into_legacy()?)
    }

    pub async fn scan_jellyfin_or_emby_report(
        &self,
        source_id: &str,
        is_emby: bool,
        base_url: &str,
        user_id: &str,
        api_token: &str,
        policy: ScanPolicy,
    ) -> Result<ScanReport, BridgeError> {
        let flavor = if is_emby {
            MediaServerFlavor::Emby
        } else {
            MediaServerFlavor::Jellyfin
        };
        let src = JellyfinEmbySource::new(source_id, flavor, base_url, user_id, api_token)?;
        let report = src.scan_library_report(policy).await?;
        // Upsert only: an incomplete or empty scan never deletes earlier valid records.
        self.persist_items(&report.items)?;
        Ok(report)
    }

    pub async fn report_jellyfin_progress(
        &self,
        is_emby: bool,
        base_url: &str,
        user_id: &str,
        api_token: &str,
        item_id: &str,
        progress: &WatchProgress,
        is_paused: bool,
    ) -> Result<(), BridgeError> {
        let flavor = if is_emby {
            MediaServerFlavor::Emby
        } else {
            MediaServerFlavor::Jellyfin
        };
        let src = JellyfinEmbySource::new("sync", flavor, base_url, user_id, api_token)?;
        src.report_progress(item_id, progress, is_paused).await?;
        Ok(())
    }

    // ======================== Live Free Metadata & Stremio ========================

    pub async fn fetch_bangumi_calendar(&self) -> Result<Vec<BangumiCalendarDay>, BridgeError> {
        let client = BangumiClient::new(None)?;
        Ok(client.fetch_calendar().await?)
    }

    pub async fn fetch_tmdb_trending(
        &self,
        api_key: &str,
        media_type: &str,
        window: &str,
        fanart_key: Option<&str>,
    ) -> Result<Vec<MediaItem>, BridgeError> {
        let tmdb = TmdbClient::new(api_key, "zh-CN")?;
        let mut items = tmdb.trending(media_type, window).await?;
        if let Some(fk) = fanart_key.filter(|s| !s.trim().is_empty()) {
            if let Ok(fanart) = FanartClient::new(fk) {
                for item in items.iter_mut().take(5) {
                    if let Some(tid) = item.external_ids.tmdb_id {
                        if let Ok(logo) = fanart.fetch_movie_clear_logo(tid).await {
                            item.artwork.clear_logo_url = logo;
                        }
                    }
                }
            }
        }
        Ok(items)
    }

    pub async fn fetch_stremio_manifest_url(&self, url: &str) -> Result<StremioManifest, BridgeError> {
        let client = StremioAddonClient::from_manifest_url(url)?;
        Ok(client.fetch_manifest().await?)
    }

    pub async fn fetch_stremio_streams_url(
        &self,
        manifest_url: &str,
        addon_id: &str,
        media_type: &str,
        item_id: &str,
    ) -> Result<Vec<StreamCandidate>, BridgeError> {
        let client = StremioAddonClient::from_manifest_url(manifest_url)?;
        Ok(client.fetch_streams(addon_id, media_type, item_id).await?)
    }

    // ======================== Sync, Persistence & Cache ========================

    fn persist_items(&self, items: &[MediaItem]) -> Result<(), BridgeError> {
        for item in items {
            self.db.upsert_media_item(item)?;
        }
        Ok(())
    }

    pub fn get_media_item(&self,id:&str)->Result<Option<MediaItem>,BridgeError>{Ok(self.db.get_media_item(id)?)}
    pub fn find_media_by_source_path(&self, source_path: &str) -> Result<Vec<MediaItem>, BridgeError> {
        Ok(self.db.find_media_items_by_source_path(source_path)?)
    }
    /// Caller holds the mount registry generation gate, after the scan completes.
    pub fn persist_scoped_mount_items(&self,source_id:&str,items:&[MediaItem])->Result<(),BridgeError>{
        if items.iter().any(|m|m.source_id!=source_id||!m.id.starts_with(&format!("{}:",source_id))){
            return Err(core_sources::SourceError::Config("mount item identity mismatch".into()).into());
        }
        self.persist_items(items)
    }

    pub fn list_library(
        &self,
        kind: Option<MediaKind>,
        limit: usize,
    ) -> Result<Vec<MediaItem>, BridgeError> {
        Ok(self.db.list_media_items(kind, limit)?)
    }

    pub fn record_watch_progress(&self, progress: WatchProgress) -> Result<(), BridgeError> {
        self.db.upsert_watch_progress(&progress)?;
        self.append_watch_position_oplog(&progress)
    }

    pub fn record_legacy_watch_progress(&self, progress: WatchProgress) -> Result<(), BridgeError> {
        self.db.upsert_legacy_watch_position(&progress)?;
        self.append_watch_position_oplog(&progress)
    }

    fn append_watch_position_oplog(&self, progress: &WatchProgress) -> Result<(), BridgeError> {
        let hlc = {
            let mut last = self.last_hlc.lock().map_err(|_| BridgeError::LockPoisoned)?;
            let next = HlcTimestamp::now(&self.device_id, last.as_ref());
            *last = Some(next.clone());
            next
        };
        let entry = OplogEntry {
            op_id: uuid::Uuid::new_v4().to_string(),
            entity_type: "watch_progress".into(),
            entity_id: progress.media_id.clone(),
            field: "position_ms".into(),
            value: serde_json::json!(progress.position_ms),
            hlc,
            deleted: false,
        };
        self.db.apply_oplog_entry(&entry, false)?;
        Ok(())
    }

    pub fn get_watch_progress(&self, media_id: &str) -> Result<Option<WatchProgress>, BridgeError> {
        Ok(self.db.get_watch_progress(media_id)?)
    }

    pub fn record_episode_progress(&self, input: core_storage::episode_progress::EpisodeProgressInput)
        -> Result<core_storage::episode_progress::EpisodeProgressRecord, BridgeError> {
        let install_id = self.db.episode_progress_install_id()?;
        Ok(self.db.save_episode_progress(input, &install_id)?)
    }

    pub fn get_episode_progress(&self, media_id: &str, episode_id: &str)
        -> Result<Option<core_storage::episode_progress::EpisodeProgressRecord>, BridgeError> {
        Ok(self.db.get_episode_progress(media_id, episode_id)?)
    }

    pub fn list_episode_progress(&self, media_id: Option<&str>)
        -> Result<Vec<core_storage::episode_progress::EpisodeProgressRecord>, BridgeError> {
        Ok(self.db.list_episode_progress(media_id)?)
    }

    pub fn merge_episode_progress_records(&self, records: Vec<core_storage::episode_progress::EpisodeProgressRecord>)
        -> Result<usize, BridgeError> {
        Ok(self.db.merge_episode_progress_records(records)?)
    }

    pub async fn run_webdav_oplog_sync(
        &self,
        webdav_url: &str,
        username: Option<String>,
        password: Option<String>,
        peer_devices: Vec<String>,
        companion_url: Option<String>,
        companion_token: Option<String>,
    ) -> Result<SyncReport, BridgeError> {
        let webdav = WebDavSyncBackend::new(webdav_url, username, password, peer_devices)?;
        let backend =
            CompanionWithFallbackSync::new(companion_url, companion_token, Box::new(webdav))?;
        Ok(run_sync_cycle(&self.db, &backend, &self.device_id).await?)
    }

    pub fn set_setting(&self, key: &str, val: &serde_json::Value) -> Result<(), BridgeError> {
        Ok(self.db.set_setting(key, val)?)
    }

    pub fn import_parallel_migration(&self, package: &[u8], replace_preferences: bool) -> Result<core_storage::migration_core::Plan, BridgeError> {
        Ok(self.db.import_parallel_migration(package, replace_preferences)?)
    }

    pub fn rollback_parallel_migration(&self, digest: &str) -> Result<(), BridgeError> {
        Ok(self.db.rollback_parallel_migration(digest)?)
    }

    pub fn list_parallel_migration_receipts(&self) -> Result<Vec<serde_json::Value>, BridgeError> {
        Ok(self.db.list_parallel_migration_receipts()?)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>, BridgeError> {
        Ok(self.db.get_setting(key)?)
    }

    pub fn get_purify_profile(&self, media_id: &str) -> Result<Option<VideoPurifyConfig>, BridgeError> {
        let key = format!("purify_profile:{media_id}");
        match self.db.get_setting(&key)? {
            Some(val) => Ok(serde_json::from_value(val).ok()),
            None => Ok(None),
        }
    }

    pub fn save_purify_profile(
        &self,
        media_id: &str,
        cfg: &VideoPurifyConfig,
    ) -> Result<(), BridgeError> {
        let key = format!("purify_profile:{media_id}");
        let mut sanitized = cfg.clone();
        sanitized.fallback_rois.truncate(2);
        for r in &mut sanitized.fallback_rois {
            *r = r.clamped();
        }
        let val = serde_json::to_value(&sanitized).unwrap_or_else(|_| serde_json::json!({}));
        Ok(self.db.set_setting(&key, &val)?)
    }

    pub fn resolve_mpv_plan(
        &self,
        requested: &EnhancementConfig,
        specs: &MediaSpecs,
    ) -> Result<ResolvedMpvPlan, BridgeError> {
        let profile = self.hardware_profile()?;
        let stage = *self.stage.lock().map_err(|_| BridgeError::LockPoisoned)?;
        let assets = self.assets.lock().map_err(|_| BridgeError::LockPoisoned)?.clone();
        Ok(build_mpv_plan(stage, requested, &profile, specs, &assets))
    }

    pub fn evaluate_oneshot_hint(
        &self,
        kind: MediaKind,
        specs: &MediaSpecs,
        current: &EnhancementConfig,
    ) -> Result<Option<EnhancementHint>, BridgeError> {
        let profile = self.hardware_profile()?;
        let mut advisor = self
            .hint_advisor
            .lock()
            .map_err(|_| BridgeError::LockPoisoned)?;
        Ok(advisor.suggest(&profile, kind, specs, current))
    }

    pub fn dismiss_hint(&self, hint_key: &str) -> Result<(), BridgeError> {
        self.db.record_dismissed_hint(hint_key)?;
        self.hint_advisor
            .lock()
            .map_err(|_| BridgeError::LockPoisoned)?
            .mark_dismissed(hint_key);
        Ok(())
    }

    pub fn evaluate_watchdog(
        &self,
        current: &EnhancementConfig,
        telemetry: &PlaybackTelemetry,
    ) -> Result<DegradeDecision, BridgeError> {
        let profile = self.hardware_profile()?;
        let mut wd = self.watchdog.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(wd.evaluate(current, telemetry, &profile))
    }

    pub fn cache_usage(&self) -> Result<CacheUsageReport, BridgeError> {
        let cache = self.cache.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(cache.usage_report()?)
    }

    pub fn set_cache_quota_mb(&self, quota_mb: u64) -> Result<u64, BridgeError> {
        let mut cache = self.cache.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(cache.set_quota_bytes(quota_mb.saturating_mul(1024 * 1024))?)
    }

    pub fn clear_cache(&self, category: Option<&str>) -> Result<u64, BridgeError> {
        let cache = self.cache.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(cache.clear_category(category)?)
    }

    pub fn parse_stremio_manifest_raw(&self, json: &str) -> Result<StremioManifest, BridgeError> {
        Ok(parse_manifest_json(json)?)
    }

    pub fn parse_stremio_streams_raw(
        &self,
        addon_id: &str,
        json: &str,
    ) -> Result<Vec<StreamCandidate>, BridgeError> {
        Ok(parse_streams_json(addon_id, json)?)
    }

    // ======================== Live Casting & LAN Handoff ========================

    pub async fn ensure_cast_proxy(
        &self,
        bind: SocketAddr,
        advertise_host: &str,
        candidate: StreamCandidate,
    ) -> Result<(String, String), BridgeError> {
        self.ensure_cast_proxy_inner(bind, advertise_host, candidate, false, false)
            .await
    }

    pub async fn ensure_cast_hls_proxy(
        &self,
        bind: SocketAddr,
        advertise_host: &str,
        candidate: StreamCandidate,
        raw_bypass: bool,
    ) -> Result<(String, String), BridgeError> {
        self.ensure_cast_proxy_inner(bind, advertise_host, candidate, true, raw_bypass)
            .await
    }

    async fn ensure_cast_proxy_inner(
        &self,
        bind: SocketAddr,
        advertise_host: &str,
        candidate: StreamCandidate,
        is_hls: bool,
        raw_bypass: bool,
    ) -> Result<(String, String), BridgeError> {
        let already_started = {
            let slot = self.cast_proxy.lock().map_err(|_| BridgeError::LockPoisoned)?;
            slot.is_some()
        };
        if !already_started {
            let started = LocalCastProxy::start(bind).await?;
            let mut slot = self.cast_proxy.lock().map_err(|_| BridgeError::LockPoisoned)?;
            if slot.is_none() {
                *slot = Some(started);
            }
        }
        let slot = self.cast_proxy.lock().map_err(|_| BridgeError::LockPoisoned)?;
        let proxy = slot.as_ref().expect("proxy initialized");
        if is_hls {
            Ok(proxy.register_hls_session(advertise_host, candidate, raw_bypass))
        } else {
            Ok(proxy.register_session(advertise_host, candidate))
        }
    }

    pub async fn discover_dlna(&self, timeout_ms: u64) -> Result<Vec<(String, String)>, BridgeError> {
        Ok(discover_ssdp_locations(Duration::from_millis(timeout_ms.clamp(300, 6000))).await?)
    }

    pub async fn discover_dlna_with_diagnostics(
        &self,
        timeout_ms: u64,
        hint_ips: &[std::net::Ipv4Addr],
    ) -> Result<SsdpDiscoveryReport, BridgeError> {
        Ok(discover_ssdp_with_hints(Duration::from_millis(timeout_ms.clamp(300, 6000)), hint_ips).await?)
    }

    pub async fn cast_to_dlna(
        &self,
        control_url: &str,
        media_url: &str,
        title: &str,
    ) -> Result<(), BridgeError> {
        let ctrl = DlnaController::new()?;
        ctrl.cast_media(control_url, media_url, title).await?;
        Ok(())
    }

    pub async fn start_lan_handoff_receiver(
        &self,
        bind: SocketAddr,
        display_name: &str,
    ) -> Result<u16, BridgeError> {
        let hw = self.hardware_profile()?;
        let caps = compute_capabilities(&hw);
        let server = LanHandoffServer::start(
            bind,
            LanPeerAnnouncement {
                device_id: self.device_id.clone(),
                name: display_name.to_string(),
                os: hw.os,
                http_port: 0,
                supports_full_rtx_rife: caps.allow_rtx_vsr,
            },
        )
        .await?;
        let port = server.local_addr().port();
        *self
            .handoff_server
            .lock()
            .map_err(|_| BridgeError::LockPoisoned)? = Some(server);
        Ok(port)
    }

    pub fn poll_incoming_handoff(&self) -> Result<Option<HandoffPayload>, BridgeError> {
        let slot = self
            .handoff_server
            .lock()
            .map_err(|_| BridgeError::LockPoisoned)?;
        Ok(slot.as_ref().and_then(|s| s.pop_incoming()))
    }

    pub fn peek_incoming_handoff(&self) -> Result<Option<HandoffPayload>, BridgeError> {
        let slot = self.handoff_server.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(slot.as_ref().and_then(|s| s.peek_incoming()))
    }

    pub fn acknowledge_incoming_handoff(&self, handoff_id: &str) -> Result<bool, BridgeError> {
        let slot = self.handoff_server.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(slot.as_ref().is_some_and(|s| s.acknowledge_incoming(handoff_id)))
    }

    pub async fn discover_lan_handoff_peers(
        &self,
        timeout_ms: u64,
    ) -> Result<Vec<CastTarget>, BridgeError> {
        Ok(discover_lan_peers(Duration::from_millis(timeout_ms.clamp(300, 5000))).await?)
    }

    pub async fn send_handoff(&self, endpoint: &str, payload: &HandoffPayload) -> Result<(), BridgeError> {
        Ok(send_lan_handoff(endpoint, payload).await?)
    }

    pub fn touch_timestamp() -> String {
        Utc::now().to_rfc3339()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn end_to_end_facade_scans_persists_hints_and_resolves_plan() {
        let data_dir = tempfile::tempdir().unwrap();
        let media_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            media_dir
                .path()
                .join("[VCB-Studio] Frieren [01][Ma10p_1080p][x265_flac_chs_ass].mkv"),
            b"fake-anime",
        )
        .unwrap();

        let core = CinemaCore::init(data_dir.path(), "win-test").unwrap();
        let scanned = core
            .scan_local_or_smb("local:anime", media_dir.path(), false)
            .await
            .unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].kind, MediaKind::Anime);

        let stored = core.list_library(Some(MediaKind::Anime), 20).unwrap();
        assert_eq!(stored.len(), 1);

        core.record_watch_progress(WatchProgress {
            media_id: scanned[0].id.clone(),
            position_ms: 42_000,
            duration_ms: 1_440_000,
            completed: false,
            selected_audio_track: Some("jpn".into()),
            selected_subtitle_track: Some("chs".into()),
            updated_at: Utc::now(),
        })
        .unwrap();
        assert_eq!(
            core.get_watch_progress(&scanned[0].id)
                .unwrap()
                .unwrap()
                .position_ms,
            42_000
        );

        let plan = core
            .resolve_mpv_plan(&EnhancementConfig::default(), &MediaSpecs::default())
            .unwrap();
        assert!(plan.properties.contains_key("hwdec"));
    }
}
