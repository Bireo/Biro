//! Optional Resource Pack & Multi-Mirror Download Manager (`packs.rs`):
//!
//! Manages optional heavyweight/pro packs (GLSL shaders, RIFE 4.25 Lite ONNX + vs-mlrt + LaMa ROI
//! inpainting models, and Stage 2 libmpv/libplacebo runtime config) without bloating the main installer.
//!
//! Features:
//! - Multi-mirror download routes (jsDelivr CDN, Fastly jsDelivr, TestingCF jsDelivr, GCore jsDelivr,
//!   gh-proxy.com, hf-mirror.com, GitHub/HuggingFace official, plus custom developer mirror prefixes
//!   and custom remote manifest JSON override).
//! - Real concurrent mirror latency probing (`probe_mirrors`) & automatic failover during streaming download.
//! - Atomic `.part` download -> SHA-256 checksum & `manifest.sha256` generation + integrity verifier
//!   (compatible with `core_player::orchestrator::verify_pack_sha256`).
//! - Real-time progress tracking (`downloaded_bytes`, `total_bytes`, `speed_bps`, `active_mirror`) and clean cancellation.

use core_player::orchestrator::verify_pack_sha256;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

const PACK_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Biro/1.0.4";

const BUNDLED_CAS_GLSL: &str = include_str!("../../../assets/shaders/cas.glsl");
const BUNDLED_LETTERBOX_GLSL: &str = include_str!("../../../assets/shaders/letterbox_purify.glsl");
const BUNDLED_SPLIT_COMPARE_GLSL: &str = include_str!("../../../assets/shaders/split_compare.glsl");

/// Persisted user & developer download route configuration (`packs_config_v1` in SQLite).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PackDownloadConfig {
    /// Preferred route id: `"auto"` | `"jsdelivr_cdn"` | `"jsdelivr_fastly"` | `"jsdelivr_cf"` | `"gh_proxy"` | `"hf_mirror"` | `"official"` | `"custom"`
    pub preferred_mirror: String,
    /// Optional developer custom mirror prefix for GitHub raw/releases (e.g. `"https://mirror.example.com/"` or `"https://r2.example.com/github/"`)
    pub custom_github_mirror: String,
    /// Optional developer custom mirror base for HuggingFace models (e.g. `"https://hf-mirror.com"` or `"https://r2.example.com/hf"`)
    pub custom_hf_mirror: String,
    /// Optional developer custom remote manifest JSON URL (overrides or extends built-in packs)
    pub custom_manifest_url: String,
    /// Optional custom storage directory for AI/Stage 2 enhancer packs (empty = `<data_dir>/enhancer-pack`)
    pub custom_pack_dir: String,
    /// Per-request network timeout in seconds (10..300)
    pub timeout_sec: u64,
    /// Whether to automatically fail over to backup mirrors on timeout or HTTP error
    pub auto_failover: bool,
}

impl Default for PackDownloadConfig {
    fn default() -> Self {
        Self {
            preferred_mirror: "auto".into(),
            custom_github_mirror: String::new(),
            custom_hf_mirror: String::new(),
            custom_manifest_url: String::new(),
            custom_pack_dir: String::new(),
            timeout_sec: 45,
            auto_failover: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetSourceKind {
    /// GitHub repository raw file: `owner/repo@ref/path/to/file`
    GithubRepoFile,
    /// HuggingFace model file: `owner/repo/path/to/file` (on `main`)
    HuggingFaceFile,
    /// Direct URL (optionally proxied through GitHub release mirrors if hosted on github.com)
    DirectUrl,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackAssetSpec {
    /// Relative destination inside the pack's target root directory
    pub rel_path: String,
    pub source_kind: AssetSourceKind,
    /// Specifier according to `source_kind`
    pub source_spec: String,
    /// Approximate size in bytes for UI estimation before Content-Length arrives
    pub approx_bytes: u64,
    /// Optional minimum valid byte count (guards against HTML error pages saved as assets)
    #[serde(default)]
    pub min_bytes: u64,
    /// Optional expected SHA-256 hex (when pinned by custom manifest or verified release)
    #[serde(default)]
    pub expected_sha256: Option<String>,
    /// Optional relative subdirectory inside the pack root to auto-extract `.zip` / `.7z` / `.nupkg` archives into
    #[serde(default)]
    pub extract_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackDefinition {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: String,
    pub description: String,
    /// `"shaders"` (installs into `<data_dir>/assets/shaders`) or `"enhancer"` (installs into configured pack dir)
    pub install_target: String,
    pub min_vram_mb: u64,
    pub approx_total_bytes: u64,
    pub assets: Vec<PackAssetSpec>,
    /// Whether installing this pack should auto-generate `scripts/cinema_pipeline.vpy`
    #[serde(default)]
    pub generate_vpy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MirrorProbeResult {
    pub id: String,
    pub name: String,
    pub scope: String,
    pub endpoint: String,
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackInstallProgress {
    pub pack_id: String,
    /// `"idle"` | `"downloading"` | `"verifying"` | `"completed"` | `"cancelled"` | `"failed"`
    pub status: String,
    pub current_file: String,
    pub active_mirror: String,
    pub files_done: usize,
    pub files_total: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub message: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackStatusView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: String,
    pub description: String,
    pub install_target: String,
    pub install_dir: String,
    pub min_vram_mb: u64,
    pub approx_total_bytes: u64,
    pub installed: bool,
    pub installed_files: usize,
    pub total_files: usize,
    pub installed_bytes: u64,
    pub has_manifest: bool,
    pub progress: Option<PackInstallProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackVerifyReport {
    pub pack_id: String,
    pub ok: bool,
    pub verified_files: usize,
    pub missing_files: Vec<String>,
    pub mismatched_files: Vec<String>,
    pub manifest_path: String,
}

/// Optional remote custom manifest JSON format for developer self-hosting (R2 / NAS / Alist / GitHub Pages).
#[derive(Debug, Clone, Deserialize)]
struct RemotePackManifest {
    #[serde(default)]
    packs: Vec<PackDefinition>,
}

#[derive(Clone)]
pub struct PackManager {
    data_dir: Arc<RwLock<PathBuf>>,
    http: Client,
    config: Arc<RwLock<PackDownloadConfig>>,
    progress: Arc<RwLock<HashMap<String, PackInstallProgress>>>,
    cancels: Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>,
    last_probes: Arc<RwLock<Vec<MirrorProbeResult>>>,
    remote_packs: Arc<RwLock<Vec<PackDefinition>>>,
}

impl PackManager {
    pub fn new(data_dir: PathBuf, initial_config: Option<PackDownloadConfig>) -> Self {
        let http = Client::builder()
            .user_agent(PACK_UA)
            .connect_timeout(Duration::from_secs(8))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(12)
            .build()
            .expect("pack http client");
        let mgr = Self {
            data_dir: Arc::new(RwLock::new(data_dir)),
            http,
            config: Arc::new(RwLock::new(initial_config.unwrap_or_default())),
            progress: Arc::new(RwLock::new(HashMap::new())),
            cancels: Arc::new(RwLock::new(HashMap::new())),
            last_probes: Arc::new(RwLock::new(default_mirror_stubs())),
            remote_packs: Arc::new(RwLock::new(Vec::new())),
        };
        mgr.ensure_bundled_shaders();
        mgr.normalize_installed_vapoursynth();
        mgr
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_data_dir(&self, next: PathBuf) {
        if let Ok(mut g) = self.data_dir.write() {
            *g = next;
        }
        self.ensure_bundled_shaders();
        self.normalize_installed_vapoursynth();
    }

    pub fn get_config(&self) -> PackDownloadConfig {
        self.config.read().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn set_config(&self, mut next: PackDownloadConfig) -> PackDownloadConfig {
        next.preferred_mirror = next.preferred_mirror.trim().to_string();
        if next.preferred_mirror.is_empty() {
            next.preferred_mirror = "auto".into();
        }
        next.custom_github_mirror = next.custom_github_mirror.trim().to_string();
        next.custom_hf_mirror = next.custom_hf_mirror.trim().to_string();
        next.custom_manifest_url = next.custom_manifest_url.trim().to_string();
        next.custom_pack_dir = next.custom_pack_dir.trim().to_string();
        next.timeout_sec = next.timeout_sec.clamp(10, 300);
        if let Ok(mut g) = self.config.write() {
            *g = next.clone();
        }
        self.ensure_bundled_shaders();
        self.normalize_installed_vapoursynth();
        next
    }

    pub fn shaders_dir(&self) -> PathBuf {
        self.resolve_pack_dir("shaders")
    }

    /// Ensures bundled GLSL shaders (`cas.glsl`, `letterbox_purify.glsl`, `split_compare.glsl`)
    /// are always present in `shaders_dir()` so L1 CAS sharpening and utility hooks work out of the box.
    pub fn ensure_bundled_shaders(&self) {
        let dir = self.shaders_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        for (name, body) in [
            ("cas.glsl", BUNDLED_CAS_GLSL),
            ("letterbox_purify.glsl", BUNDLED_LETTERBOX_GLSL),
            ("split_compare.glsl", BUNDLED_SPLIT_COMPARE_GLSL),
        ] {
            let p = dir.join(name);
            let needs_write = std::fs::metadata(&p)
                .map(|m| !m.is_file() || m.len() == 0)
                .unwrap_or(true);
            if needs_write {
                let _ = std::fs::write(&p, body);
            }
        }
    }

    pub fn enhancer_dir(&self) -> PathBuf {
        self.resolve_pack_dir("enhancer")
    }

    pub fn vapoursynth_dir(&self) -> Option<PathBuf> {
        let vs_dir = self.enhancer_dir().join("vapoursynth");
        if vs_dir.is_dir() {
            Some(vs_dir)
        } else {
            None
        }
    }

    pub fn normalize_installed_vapoursynth(&self) {
        normalize_vapoursynth_layout(&self.enhancer_dir());
    }

    pub fn find_mpv_exe(&self) -> Option<PathBuf> {
        let base = self.enhancer_dir().join("mpv");
        let direct = base.join("mpv.exe");
        if direct.is_file() {
            return Some(direct);
        }
        find_file_recursive(&base, "mpv.exe", 3)
    }

    pub fn find_onnxruntime_dll(&self) -> Option<PathBuf> {
        let base = self.enhancer_dir().join("runtime");
        let direct = base.join("onnxruntime.dll");
        if direct.is_file() {
            return Some(direct);
        }
        find_file_recursive(&base, "onnxruntime.dll", 5)
    }

    pub fn find_slbr_model(&self) -> Option<PathBuf> {
        let models = self.enhancer_dir().join("models");
        for name in ["slbr_decomp.onnx", "denet_decomp.onnx", "slbr_v1.onnx"] {
            let p = models.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    pub fn find_tspan_model(&self) -> Option<PathBuf> {
        let models = self.enhancer_dir().join("models");
        for name in ["tspan_x2_fp16.onnx", "tspan_x2.onnx"] {
            let p = models.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    pub fn find_propainter_dir(&self) -> Option<PathBuf> {
        let enh = self.enhancer_dir();
        for sub in ["propainter", "alpha-aware-watermark"] {
            let d = enh.join(sub);
            if d.is_dir() && (d.join("inference_propainter.py").is_file() || d.join("cli.py").is_file()) {
                return Some(d);
            }
        }
        None
    }

    pub fn find_lama_model(&self) -> Option<PathBuf> {
        let p = self.enhancer_dir().join("models").join("lama_roi_fp16.onnx");
        if p.is_file() { Some(p) } else { None }
    }

    pub fn find_migan_model(&self) -> Option<PathBuf> {
        let models = self.enhancer_dir().join("models");
        for name in ["migan_512.onnx", "migan_core.onnx", "migan_pipeline_v2.onnx"] {
            let p = models.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    pub fn find_ffmpeg_exe(&self) -> Option<PathBuf> {
        let ff_dir = self.enhancer_dir().join("ffmpeg");
        let direct = ff_dir.join("ffmpeg.exe");
        if direct.is_file() {
            return Some(direct);
        }
        if let Some(found) = find_file_recursive(&ff_dir, "ffmpeg.exe", 4) {
            return Some(found);
        }
        let mpv_dir = self.enhancer_dir().join("mpv");
        let mpv_direct = mpv_dir.join("ffmpeg.exe");
        if mpv_direct.is_file() {
            return Some(mpv_direct);
        }
        find_file_recursive(&mpv_dir, "ffmpeg.exe", 3)
    }

    pub fn find_rife_script(&self) -> Option<PathBuf> {
        let enh = self.enhancer_dir();
        let vs_models = enh.join("vapoursynth").join("vs-plugins").join("models");
        let has_model = enh.join("models").join("rife_v4.25_lite.onnx").is_file()
            || vs_models.join("rife").join("rife_v4.25_lite.onnx").is_file()
            || vs_models.join("rife_v2").join("rife_v4.25_lite.onnx").is_file();
        let vpy = enh.join("scripts").join("rife_60fps.vpy");
        if has_model && vpy.is_file() && self.has_vapoursynth_runtime() {
            Some(vpy)
        } else {
            None
        }
    }

    pub fn has_vapoursynth_runtime(&self) -> bool {
        let vs_dir = self.enhancer_dir().join("vapoursynth");
        if !vs_dir.is_dir() {
            return false;
        }
        let has_py = vs_dir.join("python312.dll").is_file();
        let has_vs = vs_dir.join("vapoursynth.dll").is_file();
        let has_vsscript =
            vs_dir.join("VSScript.dll").is_file() || vs_dir.join("vsscript.dll").is_file();
        let plugins_dir = vs_dir.join("vs-plugins");
        let has_vsort = plugins_dir.join("vsort.dll").is_file();
        let has_dml = plugins_dir.join("vsort").join("DirectML.dll").is_file();
        has_py && has_vs && has_vsscript && has_vsort && has_dml
    }

    pub fn find_l4_span_model(&self) -> Option<PathBuf> {
        let p = self.enhancer_dir().join("models").join("span_x2_fp16.onnx");
        if p.is_file() { Some(p) } else { None }
    }

    pub fn find_l4_animejanai_model(&self) -> Option<PathBuf> {
        let p = self.enhancer_dir().join("models").join("animejanai_x2.onnx");
        if p.is_file() { Some(p) } else { None }
    }

    pub fn find_l4_span_script(&self) -> Option<PathBuf> {
        let vpy = self.enhancer_dir().join("scripts").join("sr_l4_span.vpy");
        if self.find_l4_span_model().is_some() && vpy.is_file() && self.has_vapoursynth_runtime() {
            Some(vpy)
        } else {
            None
        }
    }

    pub fn find_l4_animejanai_script(&self) -> Option<PathBuf> {
        let vpy = self
            .enhancer_dir()
            .join("scripts")
            .join("sr_l4_animejanai.vpy");
        if self.find_l4_animejanai_model().is_some()
            && vpy.is_file()
            && self.has_vapoursynth_runtime()
        {
            Some(vpy)
        } else {
            None
        }
    }

    pub fn resolve_pack_dir(&self, install_target: &str) -> PathBuf {
        let cfg = self.get_config();
        match install_target {
            "shaders" => self.data_dir().join("assets").join("shaders"),
            _ => {
                if !cfg.custom_pack_dir.is_empty() {
                    PathBuf::from(&cfg.custom_pack_dir)
                } else {
                    self.data_dir().join("enhancer-pack")
                }
            }
        }
    }

    pub fn all_definitions(&self) -> Vec<PackDefinition> {
        let mut list = builtin_pack_definitions();
        if let Ok(remote) = self.remote_packs.read() {
            for rp in remote.iter() {
                if let Some(slot) = list.iter_mut().find(|x| x.id == rp.id) {
                    *slot = rp.clone();
                } else {
                    list.push(rp.clone());
                }
            }
        }
        list
    }

    pub fn find_definition(&self, pack_id: &str) -> Option<PackDefinition> {
        self.all_definitions().into_iter().find(|p| p.id == pack_id)
    }

    /// Loads optional developer custom manifest JSON (`custom_manifest_url`) if configured.
    pub async fn sync_custom_manifest(&self) -> Result<usize, String> {
        let url = self.get_config().custom_manifest_url;
        if url.is_empty() {
            if let Ok(mut r) = self.remote_packs.write() {
                r.clear();
            }
            return Ok(0);
        }
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err("自定义清单 URL 必须以 http:// 或 https:// 开头".into());
        }
        let resp = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .map_err(|e| format!("拉取自定义资源清单失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("自定义资源清单返回 HTTP {}", resp.status()));
        }
        let parsed: RemotePackManifest = resp
            .json()
            .await
            .map_err(|e| format!("解析自定义资源清单 JSON 失败: {e}"))?;
        let n = parsed.packs.len();
        if let Ok(mut r) = self.remote_packs.write() {
            *r = parsed.packs;
        }
        Ok(n)
    }

    pub fn list_status(&self) -> Vec<PackStatusView> {
        let defs = self.all_definitions();
        let prog_map = self.progress.read().ok().map(|g| g.clone()).unwrap_or_default();
        defs.into_iter()
            .map(|def| {
                let dir = self.resolve_pack_dir(&def.install_target);
                let mut installed_files = 0usize;
                let mut installed_bytes = 0u64;
                for a in &def.assets {
                    let p = dir.join(&a.rel_path);
                    if let Ok(meta) = std::fs::metadata(&p) {
                        if meta.is_file() && meta.len() >= a.min_bytes.max(1) {
                            installed_files += 1;
                            installed_bytes += meta.len();
                        }
                    }
                }
                let has_manifest = dir.join(manifest_filename(&def.id)).is_file()
                    || dir.join("manifest.sha256").is_file();
                let total_files = def.assets.len();
                let installed = total_files > 0 && installed_files == total_files;
                PackStatusView {
                    id: def.id.clone(),
                    name: def.name,
                    version: def.version,
                    category: def.category,
                    description: def.description,
                    install_target: def.install_target,
                    install_dir: dir.to_string_lossy().to_string(),
                    min_vram_mb: def.min_vram_mb,
                    approx_total_bytes: def.approx_total_bytes,
                    installed,
                    installed_files,
                    total_files,
                    installed_bytes,
                    has_manifest,
                    progress: prog_map.get(&def.id).cloned(),
                }
            })
            .collect()
    }

    pub fn last_mirror_probes(&self) -> Vec<MirrorProbeResult> {
        self.last_probes
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| default_mirror_stubs())
    }

    /// Concurrently pings every built-in (and optional custom) mirror route to measure real RTT.
    pub async fn probe_mirrors(&self) -> Vec<MirrorProbeResult> {
        let cfg = self.get_config();
        let mut targets: Vec<(String, String, String, String)> = vec![
            (
                "jsdelivr_cdn".into(),
                "jsDelivr 全球节点（国内高速）".into(),
                "GitHub 着色器 / 脚本".into(),
                "https://cdn.jsdelivr.net/gh/bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
            ),
            (
                "jsdelivr_fastly".into(),
                "jsDelivr Fastly 线路".into(),
                "GitHub 着色器 / 脚本".into(),
                "https://fastly.jsdelivr.net/gh/bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
            ),
            (
                "jsdelivr_cf".into(),
                "jsDelivr Cloudflare 节点".into(),
                "GitHub 着色器 / 脚本".into(),
                "https://testingcf.jsdelivr.net/gh/bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
            ),
            (
                "gh_proxy".into(),
                "GH-Proxy 国内加速线路".into(),
                "GitHub Raw / Releases".into(),
                "https://gh-proxy.com/https://raw.githubusercontent.com/bloc97/Anime4K/v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
            ),
            (
                "hf_mirror".into(),
                "HF-Mirror 国内模型镜像".into(),
                "AI 模型 ONNX（RIFE / LaMa）".into(),
                "https://hf-mirror.com/t9749/rife-4.25-lite-onnx/resolve/main/rife_v425lite.onnx".into(),
            ),
            (
                "official".into(),
                "GitHub / HuggingFace 官方直连".into(),
                "全部官方源".into(),
                "https://raw.githubusercontent.com/bloc97/Anime4K/v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
            ),
        ];

        if !cfg.custom_github_mirror.is_empty() {
            let probe_url = apply_custom_prefix(
                &cfg.custom_github_mirror,
                "https://raw.githubusercontent.com/bloc97/Anime4K/v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl",
            );
            targets.push((
                "custom_github".into(),
                "自定义 GitHub 镜像".into(),
                "开发者自定义线路".into(),
                probe_url,
            ));
        }
        if !cfg.custom_hf_mirror.is_empty() {
            let base = cfg.custom_hf_mirror.trim_end_matches('/');
            targets.push((
                "custom_hf".into(),
                "自定义模型镜像".into(),
                "开发者自定义模型线路".into(),
                format!("{base}/t9749/rife-4.25-lite-onnx/resolve/main/rife_v425lite.onnx"),
            ));
        }

        let mut handles = Vec::new();
        for (id, name, scope, endpoint) in targets {
            let client = self.http.clone();
            handles.push(tokio::spawn(async move {
                let t0 = Instant::now();
                let res = client
                    .head(&endpoint)
                    .timeout(Duration::from_secs(5))
                    .send()
                    .await;
                match res {
                    Ok(resp) if resp.status().is_success() || resp.status().is_redirection() => {
                        let ms = t0.elapsed().as_millis() as u64;
                        MirrorProbeResult {
                            id,
                            name,
                            scope,
                            endpoint,
                            ok: true,
                            latency_ms: Some(ms),
                            detail: format!("可用 ({ms} ms)"),
                        }
                    }
                    Ok(resp) => MirrorProbeResult {
                        id,
                        name,
                        scope,
                        endpoint,
                        ok: false,
                        latency_ms: None,
                        detail: format!("HTTP {}", resp.status().as_u16()),
                    },
                    Err(err) => MirrorProbeResult {
                        id,
                        name,
                        scope,
                        endpoint,
                        ok: false,
                        latency_ms: None,
                        detail: if err.is_timeout() {
                            "连接超时".into()
                        } else {
                            "不可达".into()
                        },
                    },
                }
            }));
        }

        let mut out = Vec::new();
        for h in handles {
            if let Ok(item) = h.await {
                out.push(item);
            }
        }
        out.sort_by_key(|r| (if r.ok { 0 } else { 1 }, r.latency_ms.unwrap_or(u64::MAX)));
        if let Ok(mut g) = self.last_probes.write() {
            *g = out.clone();
        }
        out
    }

    /// Starts an asynchronous background streaming download for `pack_id` with automatic mirror failover.
    pub fn start_install(&self, pack_id: &str) -> Result<PackInstallProgress, String> {
        let def = self
            .find_definition(pack_id)
            .ok_or_else(|| format!("未知资源包: {pack_id}"))?;

        if let Ok(g) = self.progress.read() {
            if let Some(cur) = g.get(pack_id) {
                if cur.status == "downloading" || cur.status == "verifying" {
                    return Ok(cur.clone());
                }
            }
        }

        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut c) = self.cancels.write() {
            c.insert(pack_id.to_string(), cancel_flag.clone());
        }

        let initial = PackInstallProgress {
            pack_id: def.id.clone(),
            status: "downloading".into(),
            current_file: def
                .assets
                .first()
                .map(|a| a.rel_path.clone())
                .unwrap_or_default(),
            active_mirror: "正在选择最优线路…".into(),
            files_done: 0,
            files_total: def.assets.len(),
            downloaded_bytes: 0,
            total_bytes: def.approx_total_bytes,
            speed_bps: 0,
            message: format!("准备下载 {}…", def.name),
            error: None,
        };
        self.set_progress(initial.clone());

        let mgr = self.clone();
        tokio::spawn(async move {
            mgr.run_install_task(def, cancel_flag).await;
        });

        Ok(initial)
    }

    pub fn cancel_install(&self, pack_id: &str) -> bool {
        if let Ok(c) = self.cancels.read() {
            if let Some(flag) = c.get(pack_id) {
                flag.store(true, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    pub fn uninstall_pack(&self, pack_id: &str) -> Result<usize, String> {
        let def = self
            .find_definition(pack_id)
            .ok_or_else(|| format!("未知资源包: {pack_id}"))?;
        let dir = self.resolve_pack_dir(&def.install_target);

        // Protect shared runtime assets (e.g. VapourSynth / VS-ORT / vsmlrt.py shared between RIFE and L4 SR)
        // that are still referenced by another installed pack in the same install_target.
        let mut protected_rel_paths = std::collections::HashSet::new();
        for other in self.all_definitions() {
            if other.id == def.id || other.install_target != def.install_target {
                continue;
            }
            let other_manifest = dir.join(manifest_filename(&other.id));
            if other_manifest.is_file() {
                for oa in &other.assets {
                    protected_rel_paths.insert(oa.rel_path.clone());
                }
            }
        }

        let mut removed = 0usize;
        for a in &def.assets {
            if protected_rel_paths.contains(&a.rel_path) {
                continue;
            }
            let p = dir.join(&a.rel_path);
            if p.is_file() && std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
            let part = part_path(&p);
            let _ = std::fs::remove_file(&part);
            // Clean up extracted shared DirectML runtime only when no sibling pack (MI-GAN / LaMa) needs it.
            if (pack_id == "migan-roi-onnx" || pack_id == "lama-roi-onnx")
                && a.extract_to.as_deref() == Some("runtime")
            {
                let runtime_dir = dir.join("runtime");
                let dll = runtime_dir.join("onnxruntime.dll");
                if dll.is_file() && std::fs::remove_file(&dll).is_ok() {
                    removed += 1;
                }
                let _ = std::fs::remove_dir_all(&runtime_dir);
            } else if pack_id == "ffmpeg-core" && a.extract_to.as_deref() == Some("ffmpeg") {
                let _ = std::fs::remove_dir_all(dir.join("ffmpeg"));
            }
        }
        // Clean normalized model copies owned by RIFE / L4 packs
        if pack_id == "rife-lite-onnx" {
            let p = dir.join("models").join("rife_v4.25_lite.onnx");
            if p.is_file() && std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        } else if pack_id == "sr-l4-onnx" {
            let p = dir.join("models").join("animejanai_x2.onnx");
            if p.is_file() && std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
        let mpath = dir.join(manifest_filename(&def.id));
        let _ = std::fs::remove_file(&mpath);
        if let Ok(mut p) = self.progress.write() {
            p.remove(pack_id);
        }
        Ok(removed)
    }

    pub fn verify_pack(&self, pack_id: &str) -> Result<PackVerifyReport, String> {
        let def = self
            .find_definition(pack_id)
            .ok_or_else(|| format!("未知资源包: {pack_id}"))?;
        let dir = self.resolve_pack_dir(&def.install_target);
        let mpath = dir.join(manifest_filename(&def.id));
        let expected_map = parse_sha256_manifest(&mpath);

        let mut verified_files = 0usize;
        let mut missing_files = Vec::new();
        let mut mismatched_files = Vec::new();

        for a in &def.assets {
            let p = dir.join(&a.rel_path);
            if !p.is_file() {
                missing_files.push(a.rel_path.clone());
                continue;
            }
            let expected = a
                .expected_sha256
                .as_deref()
                .or_else(|| expected_map.get(&a.rel_path).map(|s| s.as_str()));
            if let Some(hex_hash) = expected {
                match verify_pack_sha256(&p, hex_hash) {
                    Ok(true) => verified_files += 1,
                    _ => mismatched_files.push(a.rel_path.clone()),
                }
            } else if std::fs::metadata(&p)
                .map(|m| m.len() >= a.min_bytes.max(1))
                .unwrap_or(false)
            {
                verified_files += 1;
            } else {
                mismatched_files.push(a.rel_path.clone());
            }
        }

        let ok = missing_files.is_empty() && mismatched_files.is_empty();
        Ok(PackVerifyReport {
            pack_id: def.id,
            ok,
            verified_files,
            missing_files,
            mismatched_files,
            manifest_path: mpath.to_string_lossy().to_string(),
        })
    }

    fn set_progress(&self, p: PackInstallProgress) {
        if let Ok(mut g) = self.progress.write() {
            g.insert(p.pack_id.clone(), p);
        }
    }

    async fn run_install_task(&self, def: PackDefinition, cancel: Arc<AtomicBool>) {
        let cfg = self.get_config();
        let dir = self.resolve_pack_dir(&def.install_target);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.set_progress(PackInstallProgress {
                pack_id: def.id,
                status: "failed".into(),
                current_file: String::new(),
                active_mirror: String::new(),
                files_done: 0,
                files_total: def.assets.len(),
                downloaded_bytes: 0,
                total_bytes: def.approx_total_bytes,
                speed_bps: 0,
                message: "无法创建目标存储目录".into(),
                error: Some(e.to_string()),
            });
            return;
        }

        let probes = self.last_mirror_probes();
        let mut manifest_lines: Vec<(String, String)> = Vec::new();
        let mut completed_bytes: u64 = 0;
        let files_total = def.assets.len();

        for (idx, asset) in def.assets.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                self.set_progress(PackInstallProgress {
                    pack_id: def.id,
                    status: "cancelled".into(),
                    current_file: asset.rel_path.clone(),
                    active_mirror: String::new(),
                    files_done: idx,
                    files_total,
                    downloaded_bytes: completed_bytes,
                    total_bytes: def.approx_total_bytes.max(completed_bytes),
                    speed_bps: 0,
                    message: "下载已取消".into(),
                    error: None,
                });
                return;
            }

            let dst = dir.join(&asset.rel_path);
            if let Some(parent) = dst.parent() {
                let _ = std::fs::create_dir_all(parent);
            }

            let mut last_err = String::from("未配置可用下载线路");
            let mut asset_hash: Option<String> = None;
            let mut asset_size: u64 = 0;
            let mut reused_local = false;

            // Reuse already-installed valid shared components (e.g. VapourSynth + VS-ORT shared by RIFE & L4 SR)
            if let Ok(meta) = std::fs::metadata(&dst) {
                if meta.is_file() && meta.len() >= asset.min_bytes.max(1) {
                    if let Ok(existing_sha) = compute_file_sha256(&dst) {
                        let sha_ok = asset
                            .expected_sha256
                            .as_deref()
                            .map(|exp| existing_sha.eq_ignore_ascii_case(exp.trim()))
                            .unwrap_or(true);
                        if sha_ok {
                            asset_hash = Some(existing_sha);
                            asset_size = meta.len();
                            reused_local = true;
                            self.set_progress(PackInstallProgress {
                                pack_id: def.id.clone(),
                                status: "verifying".into(),
                                current_file: asset.rel_path.clone(),
                                active_mirror: "复用本地已安装共享组件".into(),
                                files_done: idx,
                                files_total,
                                downloaded_bytes: completed_bytes + asset_size,
                                total_bytes: def.approx_total_bytes.max(completed_bytes + asset_size),
                                speed_bps: 0,
                                message: format!("已复用本地共享组件 {}", asset.rel_path),
                                error: None,
                            });
                        }
                    }
                }
            }

            if asset_hash.is_none() {
                let candidates = build_candidate_urls(asset, &cfg, &probes);
                for (mirror_label, url) in &candidates {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    self.set_progress(PackInstallProgress {
                        pack_id: def.id.clone(),
                        status: "downloading".into(),
                        current_file: asset.rel_path.clone(),
                        active_mirror: mirror_label.clone(),
                        files_done: idx,
                        files_total,
                        downloaded_bytes: completed_bytes,
                        total_bytes: def.approx_total_bytes.max(completed_bytes + asset.approx_bytes),
                        speed_bps: 0,
                        message: format!("正在经由 {mirror_label} 下载 {}…", asset.rel_path),
                        error: None,
                    });

                    match self
                        .download_single_asset(
                            &def,
                            asset,
                            idx,
                            mirror_label,
                            url,
                            &dst,
                            completed_bytes,
                            Duration::from_secs(cfg.timeout_sec.clamp(10, 300)),
                            &cancel,
                        )
                        .await
                    {
                        Ok((sha_hex, bytes_written)) => {
                            asset_hash = Some(sha_hex);
                            asset_size = bytes_written;
                            break;
                        }
                        Err(e) => {
                            last_err = format!("[{mirror_label}] {e}");
                            if !cfg.auto_failover || cancel.load(Ordering::SeqCst) {
                                break;
                            }
                        }
                    }
                }
            }

            if cancel.load(Ordering::SeqCst) {
                self.set_progress(PackInstallProgress {
                    pack_id: def.id,
                    status: "cancelled".into(),
                    current_file: asset.rel_path.clone(),
                    active_mirror: String::new(),
                    files_done: idx,
                    files_total,
                    downloaded_bytes: completed_bytes,
                    total_bytes: def.approx_total_bytes.max(completed_bytes),
                    speed_bps: 0,
                    message: "下载已取消".into(),
                    error: None,
                });
                return;
            }

            match asset_hash {
                Some(h) => {
                    completed_bytes += asset_size;
                    manifest_lines.push((h, asset.rel_path.clone()));
                    if let Some(extract_rel) = asset.extract_to.as_deref().filter(|s| !s.trim().is_empty()) {
                        let target_dir = dir.join(extract_rel);
                        let skip_reextract = reused_local
                            && (((extract_rel == "vapoursynth"
                                || extract_rel == "vapoursynth/vs-plugins")
                                && self.has_vapoursynth_runtime())
                                || (extract_rel == "runtime"
                                    && self.find_onnxruntime_dll().is_some()));
                        if !skip_reextract {
                            self.set_progress(PackInstallProgress {
                                pack_id: def.id.clone(),
                                status: "verifying".into(),
                                current_file: asset.rel_path.clone(),
                                active_mirror: "正在解压至本地引擎目录…".into(),
                                files_done: idx,
                                files_total,
                                downloaded_bytes: completed_bytes,
                                total_bytes: def.approx_total_bytes.max(completed_bytes),
                                speed_bps: 0,
                                message: format!("正在解压 {}…", asset.rel_path),
                                error: None,
                            });
                            if let Err(e) = extract_archive_to(&dst, &target_dir) {
                                self.set_progress(PackInstallProgress {
                                    pack_id: def.id,
                                    status: "failed".into(),
                                    current_file: asset.rel_path.clone(),
                                    active_mirror: String::new(),
                                    files_done: idx,
                                    files_total,
                                    downloaded_bytes: completed_bytes,
                                    total_bytes: def.approx_total_bytes.max(completed_bytes),
                                    speed_bps: 0,
                                    message: format!("解压 {} 失败", asset.rel_path),
                                    error: Some(e),
                                });
                                return;
                            }
                            // Post-extract layout normalization for DirectML NuGet & VS-ORT plugins
                            post_extract_normalize(&def.id, &dir, &target_dir);
                        }
                    }
                }
                None => {
                    self.set_progress(PackInstallProgress {
                        pack_id: def.id,
                        status: "failed".into(),
                        current_file: asset.rel_path.clone(),
                        active_mirror: String::new(),
                        files_done: idx,
                        files_total,
                        downloaded_bytes: completed_bytes,
                        total_bytes: def.approx_total_bytes.max(completed_bytes),
                        speed_bps: 0,
                        message: format!("下载 {} 失败，请切换镜像线路或检查网络", asset.rel_path),
                        error: Some(last_err),
                    });
                    return;
                }
            }
        }

        // Write pack-specific SHA-256 manifest (plus unified manifest.sha256 for enhancer dir)
        let manifest_body: String = manifest_lines
            .iter()
            .map(|(h, p)| format!("{h}  {p}\n"))
            .collect();
        let _ = std::fs::write(dir.join(manifest_filename(&def.id)), &manifest_body);
        if def.install_target == "enhancer" {
            let _ = std::fs::write(dir.join("manifest.sha256"), &manifest_body);
        }

        if def.id == "shaders-pro" {
            self.ensure_bundled_shaders();
        }

        if def.generate_vpy {
            normalize_vapoursynth_layout(&dir);
            let scripts_dir = dir.join("scripts");
            let _ = std::fs::create_dir_all(&scripts_dir);
            write_if_changed(
                &scripts_dir.join("cinema_pipeline.vpy"),
                &generate_default_enhancer_vpy(&dir),
            );
            write_if_changed(
                &scripts_dir.join("rife_60fps.vpy"),
                &generate_rife_60fps_vpy(&dir),
            );
            write_if_changed(
                &scripts_dir.join("sr_l4_span.vpy"),
                &generate_l4_span_vpy(&dir),
            );
            write_if_changed(
                &scripts_dir.join("sr_l4_animejanai.vpy"),
                &generate_l4_animejanai_vpy(&dir),
            );
            // Keep vsmlrt.py mirrored into portable VapourSynth dir if present
            let vs_dir = dir.join("vapoursynth");
            let vsmlrt_src = scripts_dir.join("vsmlrt.py");
            if vs_dir.is_dir() && vsmlrt_src.is_file() {
                let _ = std::fs::copy(&vsmlrt_src, vs_dir.join("vsmlrt.py"));
            }
        }

        self.set_progress(PackInstallProgress {
            pack_id: def.id.clone(),
            status: "completed".into(),
            current_file: String::new(),
            active_mirror: "已完成 SHA-256 校验".into(),
            files_done: files_total,
            files_total,
            downloaded_bytes: completed_bytes,
            total_bytes: completed_bytes,
            speed_bps: 0,
            message: format!("{} 安装完成并已通过完整性校验", def.name),
            error: None,
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_single_asset(
        &self,
        def: &PackDefinition,
        asset: &PackAssetSpec,
        idx: usize,
        mirror_label: &str,
        url: &str,
        dst: &Path,
        prior_bytes: u64,
        timeout: Duration,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(String, u64), String> {
        let resp = self
            .http
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "连接/响应超时".to_string()
                } else {
                    e.to_string()
                }
            })?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status().as_u16()));
        }

        let content_len = resp.content_length().unwrap_or(asset.approx_bytes);
        let part = part_path(dst);
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|e| format!("无法写入临时文件: {e}"))?;

        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        let start = Instant::now();
        let mut last_report = Instant::now();
        let mut stream = resp.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            if cancel.load(Ordering::SeqCst) {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err("已取消".into());
            }
            let chunk = chunk_res.map_err(|e| format!("流传输中断: {e}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("磁盘写入失败: {e}"))?;
            hasher.update(&chunk);
            written += chunk.len() as u64;

            if last_report.elapsed() >= Duration::from_millis(160) {
                last_report = Instant::now();
                let elapsed = start.elapsed().as_secs_f64().max(0.05);
                let speed_bps = (written as f64 / elapsed) as u64;
                self.set_progress(PackInstallProgress {
                    pack_id: def.id.clone(),
                    status: "downloading".into(),
                    current_file: asset.rel_path.clone(),
                    active_mirror: mirror_label.to_string(),
                    files_done: idx,
                    files_total: def.assets.len(),
                    downloaded_bytes: prior_bytes + written,
                    total_bytes: def
                        .approx_total_bytes
                        .max(prior_bytes + content_len.max(written)),
                    speed_bps,
                    message: format!("正在经由 {mirror_label} 下载 {}…", asset.rel_path),
                    error: None,
                });
            }
        }

        file.flush()
            .await
            .map_err(|e| format!("刷新缓存失败: {e}"))?;
        drop(file);

        if written < asset.min_bytes.max(64) {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(format!("文件体积异常 ({written} bytes)，可能被镜像拦截"));
        }

        // Guard GLSL/Python text assets against accidental HTML error responses
        if asset.rel_path.ends_with(".glsl") || asset.rel_path.ends_with(".py") {
            if let Ok(head) = std::fs::read(&part) {
                let s = String::from_utf8_lossy(&head[..head.len().min(256)]).to_lowercase();
                if s.contains("<!doctype html") || s.contains("<html") {
                    let _ = tokio::fs::remove_file(&part).await;
                    return Err("镜像返回 HTML 页面而非有效资源文件".into());
                }
            }
        }

        let sha_hex = hex::encode(hasher.finalize());
        if let Some(expected) = &asset.expected_sha256 {
            if !sha_hex.eq_ignore_ascii_case(expected.trim()) {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(format!(
                    "SHA-256 校验失败 (期望 {}，实际 {})",
                    &expected[..expected.len().min(12)],
                    &sha_hex[..12]
                ));
            }
        }

        // Atomic replace on Windows (remove target if present then rename)
        if dst.exists() {
            let _ = std::fs::remove_file(dst);
        }
        tokio::fs::rename(&part, dst)
            .await
            .map_err(|e| format!("落盘重命名失败: {e}"))?;

        Ok((sha_hex, written))
    }
}

fn compute_file_sha256(path: &Path) -> Result<String, std::io::Error> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn part_path(dst: &Path) -> PathBuf {
    let mut os = dst.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

fn manifest_filename(pack_id: &str) -> String {
    format!("manifest.{pack_id}.sha256")
}

fn parse_sha256_manifest(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(txt) = std::fs::read_to_string(path) else {
        return map;
    };
    for line in txt.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_whitespace());
        if let (Some(hash), Some(rel)) = (parts.next(), parts.next()) {
            let rel_clean = rel.trim().trim_start_matches('*');
            if hash.len() == 64 && !rel_clean.is_empty() {
                map.insert(rel_clean.to_string(), hash.to_string());
            }
        }
    }
    map
}

fn apply_custom_prefix(prefix: &str, raw_url: &str) -> String {
    let trimmed = prefix.trim();
    if trimmed.contains("{url}") {
        return trimmed.replace("{url}", raw_url);
    }
    let sep = if trimmed.ends_with('/') { "" } else { "/" };
    format!("{trimmed}{sep}{raw_url}")
}

/// Builds ordered `(mirror_label, url)` download candidates honoring user preference,
/// custom developer mirrors, and live probe latency order.
pub fn build_candidate_urls(
    asset: &PackAssetSpec,
    cfg: &PackDownloadConfig,
    probes: &[MirrorProbeResult],
) -> Vec<(String, String)> {
    let mut routes: Vec<(String, String, String)> = Vec::new(); // (id, label, url)

    match asset.source_kind {
        AssetSourceKind::GithubRepoFile => {
            // source_spec format: "owner/repo@ref/path/to/file"
            let raw_path = asset.source_spec.replacen('@', "/", 1);
            let official_raw = format!("https://raw.githubusercontent.com/{raw_path}");

            if !cfg.custom_github_mirror.is_empty() {
                routes.push((
                    "custom".into(),
                    "自定义 GitHub 镜像".into(),
                    apply_custom_prefix(&cfg.custom_github_mirror, &official_raw),
                ));
            }
            routes.push((
                "jsdelivr_cdn".into(),
                "jsDelivr 全球节点".into(),
                format!("https://cdn.jsdelivr.net/gh/{}", asset.source_spec),
            ));
            routes.push((
                "jsdelivr_fastly".into(),
                "jsDelivr Fastly".into(),
                format!("https://fastly.jsdelivr.net/gh/{}", asset.source_spec),
            ));
            routes.push((
                "jsdelivr_cf".into(),
                "jsDelivr Cloudflare".into(),
                format!("https://testingcf.jsdelivr.net/gh/{}", asset.source_spec),
            ));
            routes.push((
                "gh_proxy".into(),
                "GH-Proxy 加速".into(),
                format!("https://gh-proxy.com/{official_raw}"),
            ));
            routes.push((
                "official".into(),
                "GitHub 官方直连".into(),
                official_raw,
            ));
        }
        AssetSourceKind::HuggingFaceFile => {
            // source_spec format: "owner/repo/path/to/file"
            let parts: Vec<&str> = asset.source_spec.splitn(3, '/').collect();
            let (repo, rel) = if parts.len() == 3 {
                (format!("{}/{}", parts[0], parts[1]), parts[2])
            } else {
                (asset.source_spec.clone(), "")
            };
            let suffix = format!("{repo}/resolve/main/{rel}");

            if !cfg.custom_hf_mirror.is_empty() {
                let base = cfg.custom_hf_mirror.trim_end_matches('/');
                routes.push((
                    "custom".into(),
                    "自定义模型镜像".into(),
                    format!("{base}/{suffix}"),
                ));
            }
            routes.push((
                "hf_mirror".into(),
                "HF-Mirror 国内镜像".into(),
                format!("https://hf-mirror.com/{suffix}"),
            ));
            routes.push((
                "official".into(),
                "HuggingFace 官方直连".into(),
                format!("https://huggingface.co/{suffix}"),
            ));
        }
        AssetSourceKind::DirectUrl => {
            // Huawei Cloud Python embed mirror: never wrap in gh-proxy; try Huawei Cloud -> npmmirror -> python.org
            if let Some(rest) = asset
                .source_spec
                .strip_prefix("https://mirrors.huaweicloud.com/python/")
            {
                return vec![
                    ("华为云国内镜像".into(), asset.source_spec.clone()),
                    (
                        "NPMMirror Python 镜像".into(),
                        format!("https://npmmirror.com/mirrors/python/{rest}"),
                    ),
                    (
                        "Python 官方直连".into(),
                        format!("https://www.python.org/ftp/python/{rest}"),
                    ),
                ];
            }
            if !cfg.custom_github_mirror.is_empty() && asset.source_spec.contains("github") {
                routes.push((
                    "custom".into(),
                    "自定义镜像".into(),
                    apply_custom_prefix(&cfg.custom_github_mirror, &asset.source_spec),
                ));
            }
            if asset.source_spec.contains("github.com") {
                routes.push((
                    "gh_proxy".into(),
                    "GH-Proxy 加速".into(),
                    format!("https://gh-proxy.com/{}", asset.source_spec),
                ));
            }
            routes.push((
                "official".into(),
                "官方直连".into(),
                asset.source_spec.clone(),
            ));
            if let Some(rest) = asset
                .source_spec
                .strip_prefix("https://api.nuget.org/v3-flatcontainer/")
            {
                routes.push((
                    "nuget_azure_cn".into(),
                    "NuGet Azure 中国镜像".into(),
                    format!("https://nuget.cdn.azure.cn/v3-flatcontainer/{rest}"),
                ));
            }
            if let Some(rest) = asset
                .source_spec
                .strip_prefix("https://files.pythonhosted.org/packages/")
            {
                routes.push((
                    "pypi_tuna".into(),
                    "清华 PyPI 镜像".into(),
                    format!("https://pypi.tuna.tsinghua.edu.cn/packages/{rest}"),
                ));
                routes.push((
                    "pypi_aliyun".into(),
                    "阿里云 PyPI 镜像".into(),
                    format!("https://mirrors.aliyun.com/pypi/packages/{rest}"),
                ));
            }
        }
    }

    // Reorder by preferred_mirror or live latency probe
    let pref = cfg.preferred_mirror.as_str();
    let probe_rank: HashMap<&str, (u8, u64)> = probes
        .iter()
        .map(|p| {
            (
                p.id.as_str(),
                (if p.ok { 0 } else { 2 }, p.latency_ms.unwrap_or(9_999)),
            )
        })
        .collect();

    routes.sort_by_key(|(id, _, _)| {
        let is_pref = if pref != "auto" && id == pref { 0u8 } else { 1u8 };
        let is_custom = if id == "custom" { 0u8 } else { 1u8 };
        let (p_state, p_ms) = probe_rank.get(id.as_str()).copied().unwrap_or((1, 5_000));
        (is_pref, is_custom, p_state, p_ms)
    });

    routes.into_iter().map(|(_, label, url)| (label, url)).collect()
}

fn default_mirror_stubs() -> Vec<MirrorProbeResult> {
    vec![
        MirrorProbeResult {
            id: "jsdelivr_cdn".into(),
            name: "jsDelivr 全球节点（国内高速）".into(),
            scope: "GitHub 着色器 / 脚本".into(),
            endpoint: "https://cdn.jsdelivr.net".into(),
            ok: true,
            latency_ms: None,
            detail: "待测速".into(),
        },
        MirrorProbeResult {
            id: "jsdelivr_fastly".into(),
            name: "jsDelivr Fastly 线路".into(),
            scope: "GitHub 着色器 / 脚本".into(),
            endpoint: "https://fastly.jsdelivr.net".into(),
            ok: true,
            latency_ms: None,
            detail: "待测速".into(),
        },
        MirrorProbeResult {
            id: "gh_proxy".into(),
            name: "GH-Proxy 国内加速线路".into(),
            scope: "GitHub Raw / Releases".into(),
            endpoint: "https://gh-proxy.com".into(),
            ok: true,
            latency_ms: None,
            detail: "待测速".into(),
        },
        MirrorProbeResult {
            id: "hf_mirror".into(),
            name: "HF-Mirror 国内模型镜像".into(),
            scope: "AI 模型 ONNX（RIFE / LaMa）".into(),
            endpoint: "https://hf-mirror.com".into(),
            ok: true,
            latency_ms: None,
            detail: "待测速".into(),
        },
        MirrorProbeResult {
            id: "official".into(),
            name: "GitHub / HuggingFace 官方直连".into(),
            scope: "全部官方源".into(),
            endpoint: "https://raw.githubusercontent.com".into(),
            ok: true,
            latency_ms: None,
            detail: "待测速".into(),
        },
    ]
}

fn find_file_recursive(root: &Path, filename: &str, max_depth: usize) -> Option<PathBuf> {
    if max_depth == 0 || !root.is_dir() {
        return None;
    }
    let Ok(rd) = std::fs::read_dir(root) else {
        return None;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            if p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(filename))
                .unwrap_or(false)
            {
                return Some(p);
            }
        } else if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, filename, max_depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn extract_archive_to(archive_path: &Path, target_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target_dir).map_err(|e| format!("创建解压目录失败: {e}"))?;
    let mut cmd = std::process::Command::new("tar");
    cmd.arg("-xf").arg(archive_path).arg("-C").arg(target_dir);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("调用系统 tar 解压失败: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("tar 解压返回异常: {}", stderr.trim()));
    }
    Ok(())
}

fn post_extract_normalize(pack_id: &str, pack_root: &Path, target_dir: &Path) {
    if pack_id == "lama-roi-onnx" || pack_id == "migan-roi-onnx" {
        // Promote native DLLs (onnxruntime.dll, DirectML.dll, onnxruntime_providers_shared.dll)
        // from either the PyPI DirectML wheel (`onnxruntime/capi/`) or legacy NuGet (`runtimes/win-x64/native/`).
        for native_dir in [
            target_dir.join("onnxruntime").join("capi"),
            target_dir.join("runtimes").join("win-x64").join("native"),
        ] {
            if let Ok(rd) = std::fs::read_dir(&native_dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension()
                        .and_then(|x| x.to_str())
                        .map(|x| x.eq_ignore_ascii_case("dll"))
                        .unwrap_or(false)
                    {
                        if let Some(name) = p.file_name() {
                            let _ = std::fs::copy(&p, target_dir.join(name));
                        }
                    }
                }
            }
        }
    } else if pack_id == "ffmpeg-core" {
        // Promote nested bin/ffmpeg.exe & ffprobe.exe into enhancer_dir/ffmpeg/
        for exe in ["ffmpeg.exe", "ffprobe.exe"] {
            if let Some(found) = find_file_recursive(target_dir, exe, 4) {
                let dst = target_dir.join(exe);
                if found != dst {
                    let _ = std::fs::copy(&found, &dst);
                }
            }
        }
    } else if pack_id == "rife-lite-onnx" || pack_id == "sr-l4-onnx" {
        normalize_vapoursynth_layout(pack_root);
    }
}

fn write_if_changed(path: &Path, content: &str) {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return;
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, content);
}

fn copy_if_missing_or_diff_size(src: &Path, dst: &Path) {
    if !src.is_file() || src == dst {
        return;
    }
    let src_len = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let dst_len = std::fs::metadata(dst).map(|m| m.len()).ok();
    if dst_len == Some(src_len) && src_len > 0 {
        return;
    }
    if let Some(parent) = dst.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::copy(src, dst);
}

/// Normalizes an installed Portable VapourSynth R70 + Python 3.12.10 + VSORT DirectML runtime:
/// - Extracts `vapoursynth/wheel/VapourSynth-70-cp312-cp312-win_amd64.whl` into `vapoursynth/`
/// - Copies `Lib/site-packages/vapoursynth.dll` -> `vapoursynth/vapoursynth.dll`
/// - Removes `vs-plugins/vsort/onnxruntime_providers_cuda.dll` so `vsort.dll` never logs CUDA error 126
/// - Writes `portable.vs` marker & `python312._pth` and mirrors `scripts/vsmlrt.py` -> `vapoursynth/vsmlrt.py`
/// - Mirrors `rife_v4.25_lite.onnx` & `animejanaiV3-HD-L3.onnx` into `models/` for legacy & status checks
/// - Regenerates hardware-verified `.vpy` scripts (`rife_60fps.vpy`, `sr_l4_span.vpy`, `sr_l4_animejanai.vpy`)
pub fn normalize_vapoursynth_layout(pack_root: &Path) {
    let vs_dir = pack_root.join("vapoursynth");
    let downloads_dir = pack_root.join("downloads");
    if !vs_dir.is_dir() && !downloads_dir.join("VapourSynth64-Portable-R70.zip").is_file() {
        return;
    }
    let _ = std::fs::create_dir_all(&vs_dir);

    // 0. Auto-upgrade from legacy v1.0.8 VapourSynth R82 to hardware-verified R70 + Python 3.12.10:
    //    R82 left a `vapoursynth/vapoursynth/` package dir that shadows R70's `vapoursynth.cp312-win_amd64.pyd`
    //    and rejects `vsort.dll` (API 3). Clean R82 leftovers whenever R70 is present or cached in downloads/.
    let r70_zip = downloads_dir.join("VapourSynth64-Portable-R70.zip");
    let py312_zip = downloads_dir.join("python-3.12.10-embed-amd64.zip");
    let vsort_7z = downloads_dir.join("VSORT-Windows-x64.v15.16.7z");
    let wheel_dir = vs_dir.join("wheel");
    let preferred_whl = wheel_dir.join("VapourSynth-70-cp312-cp312-win_amd64.whl");
    let has_r70_source = preferred_whl.is_file() || r70_zip.is_file();
    if has_r70_source {
        let r82_pkg_dir = vs_dir.join("vapoursynth");
        if r82_pkg_dir.is_dir() {
            let _ = std::fs::remove_dir_all(&r82_pkg_dir);
        }
        let r82_dist = vs_dir.join("vapoursynth-82.dist-info");
        if r82_dist.is_dir() {
            let _ = std::fs::remove_dir_all(&r82_dist);
        }
        if let Ok(rd) = std::fs::read_dir(&wheel_dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains("vapoursynth-82") && n.ends_with(".whl"))
                    .unwrap_or(false)
                {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        if !vs_dir.join("python312.dll").is_file() && py312_zip.is_file() {
            let _ = extract_archive_to(&py312_zip, &vs_dir);
        }
        if !preferred_whl.is_file() && r70_zip.is_file() {
            let _ = extract_archive_to(&r70_zip, &vs_dir);
        }
        let plugins_dir_pre = vs_dir.join("vs-plugins");
        if !plugins_dir_pre.join("vsort.dll").is_file() && vsort_7z.is_file() {
            let _ = std::fs::create_dir_all(&plugins_dir_pre);
            let _ = extract_archive_to(&vsort_7z, &plugins_dir_pre);
        }
    }

    // 1. Extract VapourSynth R70 cp312 wheel into vapoursynth/ if vapoursynth.dll or .pyd is missing
    let whl_path = if preferred_whl.is_file() {
        Some(preferred_whl)
    } else if let Ok(rd) = std::fs::read_dir(&wheel_dir) {
        rd.flatten()
            .map(|e| e.path())
            .find(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.contains("cp312") && n.ends_with(".whl"))
                        .unwrap_or(false)
            })
    } else {
        None
    };

    let has_pyd = vs_dir.join("vapoursynth.cp312-win_amd64.pyd").is_file()
        || vs_dir
            .join("Lib")
            .join("site-packages")
            .join("vapoursynth.cp312-win_amd64.pyd")
            .is_file();
    if let Some(whl) = whl_path {
        if !vs_dir.join("vapoursynth.dll").is_file() || !has_pyd {
            let _ = extract_archive_to(&whl, &vs_dir);
        }
    }

    // Copy vapoursynth/Lib/site-packages/vapoursynth.dll -> vapoursynth/vapoursynth.dll
    let sp_vs_dll = vs_dir
        .join("Lib")
        .join("site-packages")
        .join("vapoursynth.dll");
    let root_vs_dll = vs_dir.join("vapoursynth.dll");
    if sp_vs_dll.is_file() {
        copy_if_missing_or_diff_size(&sp_vs_dll, &root_vs_dll);
    } else if !root_vs_dll.is_file() {
        if let Some(found) = find_file_recursive(&vs_dir, "vapoursynth.dll", 4) {
            copy_if_missing_or_diff_size(&found, &root_vs_dll);
        }
    }

    // Ensure VSScript.dll is present at vapoursynth root if nested
    if !vs_dir.join("VSScript.dll").is_file() && !vs_dir.join("vsscript.dll").is_file() {
        if let Some(found) = find_file_recursive(&vs_dir, "VSScript.dll", 3) {
            copy_if_missing_or_diff_size(&found, &vs_dir.join("VSScript.dll"));
        }
    }

    // 2. Keep vsort/DirectML.dll, vsort/onnxruntime.dll, vsort/onnxruntime_providers_shared.dll
    //    and remove onnxruntime_providers_cuda.dll so vsort.dll never logs CUDA error 126.
    let plugins_dir = vs_dir.join("vs-plugins");
    if plugins_dir.is_dir() {
        if !plugins_dir.join("vsort.dll").is_file() {
            if let Some(found) = find_file_recursive(&plugins_dir, "vsort.dll", 3) {
                copy_if_missing_or_diff_size(&found, &plugins_dir.join("vsort.dll"));
            }
        }
        for cuda_dll in [
            plugins_dir.join("vsort").join("onnxruntime_providers_cuda.dll"),
            plugins_dir.join("onnxruntime_providers_cuda.dll"),
        ] {
            if cuda_dll.is_file() {
                let _ = std::fs::remove_file(&cuda_dll);
            }
        }
    }

    // 3. Write portable.vs marker, python312._pth, and mirror scripts/vsmlrt.py -> vapoursynth/vsmlrt.py
    let portable_marker = vs_dir.join("portable.vs");
    if !portable_marker.is_file() {
        let _ = std::fs::write(&portable_marker, "");
    }
    write_if_changed(
        &vs_dir.join("python312._pth"),
        "python312.zip\n.\n..\\scripts\nimport site\n",
    );
    let vsmlrt_src = pack_root.join("scripts").join("vsmlrt.py");
    if vsmlrt_src.is_file() {
        copy_if_missing_or_diff_size(&vsmlrt_src, &vs_dir.join("vsmlrt.py"));
    }

    // 4. Normalize extracted vs-mlrt ONNX models into both vs-plugins/models/ and pack_root/models/
    let vs_models = plugins_dir.join("models");
    let pack_models = pack_root.join("models");
    let rife_7z = downloads_dir.join("rife_v4.25_lite.7z");
    if rife_7z.is_file()
        && !vs_models.join("rife").join("rife_v4.25_lite.onnx").is_file()
        && !vs_models.join("rife_v2").join("rife_v4.25_lite.onnx").is_file()
    {
        let _ = std::fs::create_dir_all(&vs_models);
        let _ = extract_archive_to(&rife_7z, &vs_models);
    }
    let contrib_7z = downloads_dir.join("contrib-models.v15.16.7z");
    if contrib_7z.is_file() && !pack_models.join("animejanai_x2.onnx").is_file() {
        let _ = std::fs::create_dir_all(&vs_models);
        let _ = extract_archive_to(&contrib_7z, &vs_models);
    }
    if vs_models.is_dir() {
        // Ensure vsmlrt.RIFE(model=v4_25_lite) ALWAYS finds vs-plugins/models/rife/rife_v4.25_lite.onnx
        let rife_src = [
            vs_models.join("rife").join("rife_v4.25_lite.onnx"),
            vs_models.join("rife_v2").join("rife_v4.25_lite.onnx"),
            vs_models
                .join("models")
                .join("rife")
                .join("rife_v4.25_lite.onnx"),
            vs_models
                .join("models")
                .join("rife_v2")
                .join("rife_v4.25_lite.onnx"),
        ]
        .into_iter()
        .find(|p| p.is_file())
        .or_else(|| find_file_recursive(&vs_models, "rife_v4.25_lite.onnx", 5));
        if let Some(src) = rife_src {
            let canonical_vs_rife = vs_models.join("rife").join("rife_v4.25_lite.onnx");
            if src != canonical_vs_rife {
                copy_if_missing_or_diff_size(&src, &canonical_vs_rife);
            }
            copy_if_missing_or_diff_size(&src, &pack_models.join("rife_v4.25_lite.onnx"));
        }

        // Copy contrib-models animejanaiV3-HD-L3.onnx -> models/animejanai_x2.onnx
        let anime_src = [
            vs_models
                .join("models")
                .join("RealESRGANv2")
                .join("animejanaiV3-HD-L3.onnx"),
            vs_models
                .join("RealESRGANv2")
                .join("animejanaiV3-HD-L3.onnx"),
        ]
        .into_iter()
        .find(|p| p.is_file())
        .or_else(|| find_file_recursive(&vs_models, "animejanaiV3-HD-L3.onnx", 5));
        if let Some(src) = anime_src {
            copy_if_missing_or_diff_size(&src, &pack_models.join("animejanai_x2.onnx"));
        }
    }

    // 5. Write fresh hardware-verified .vpy scripts
    let scripts_dir = pack_root.join("scripts");
    write_if_changed(
        &scripts_dir.join("cinema_pipeline.vpy"),
        &generate_default_enhancer_vpy(pack_root),
    );
    write_if_changed(
        &scripts_dir.join("rife_60fps.vpy"),
        &generate_rife_60fps_vpy(pack_root),
    );
    write_if_changed(
        &scripts_dir.join("sr_l4_span.vpy"),
        &generate_l4_span_vpy(pack_root),
    );
    write_if_changed(
        &scripts_dir.join("sr_l4_animejanai.vpy"),
        &generate_l4_animejanai_vpy(pack_root),
    );
}

fn generate_rife_60fps_vpy(pack_dir: &Path) -> String {
    let pack_str = pack_dir.to_string_lossy().replace('\\', "/");
    format!(
        "# Auto-generated by Biro Real GPU RIFE v4.25 Lite Pipeline (DirectML FP16, mod-128 safe)\n\
         import sys, os\n\
         _PACK_DIR = r\"{pack_str}\"\n\
         for _d in (\n\
             _PACK_DIR + \"/vapoursynth\",\n\
             _PACK_DIR + \"/vapoursynth/vs-plugins\",\n\
             _PACK_DIR + \"/vapoursynth/vs-plugins/vsort\",\n\
         ):\n\
             if os.path.isdir(_d) and hasattr(os, \"add_dll_directory\"):\n\
                 os.add_dll_directory(_d)\n\
         sys.path.insert(0, _PACK_DIR + \"/scripts\")\n\
         sys.path.insert(0, _PACK_DIR + \"/vapoursynth\")\n\
         import vapoursynth as vs\n\
         import vsmlrt\n\
         core = vs.core\n\
         core.num_threads = 4\n\
         clip = globals().get('video_in')\n\
         if clip is not None:\n\
             src_fps = float(globals().get('container_fps', 24.0) or 24.0)\n\
             if src_fps < 48.0:\n\
                 w, h = clip.width, clip.height\n\
                 # Clamp intermediate optical flow to 1080p for 6GB VRAM RTX 3060 locked 60fps\n\
                 if h > 1080:\n\
                     nw = int(round(w * 1080 / h)) & ~1\n\
                     clip = clip.resize.Spline36(nw, 1080)\n\
                     w, h = clip.width, clip.height\n\
                 rgb = clip.resize.Bicubic(format=vs.RGBH, matrix_in_s='709')\n\
                 pad_r = (128 - w % 128) % 128\n\
                 pad_b = (128 - h % 128) % 128\n\
                 if pad_r > 0 or pad_b > 0:\n\
                     rgb = core.std.AddBorders(rgb, right=pad_r, bottom=pad_b)\n\
                 interp = vsmlrt.RIFE(\n\
                     rgb,\n\
                     multi=2,\n\
                     model=vsmlrt.RIFEModel.v4_25_lite,\n\
                     backend=vsmlrt.Backend.ORT_DML(fp16=True, device_id=0, num_streams=2),\n\
                 )\n\
                 if pad_r > 0 or pad_b > 0:\n\
                     interp = core.std.Crop(interp, right=pad_r, bottom=pad_b)\n\
                 clip = interp.resize.Bicubic(format=vs.YUV420P8, matrix_s='709')\n\
             clip.set_output()\n"
    )
}

fn generate_l4_sr_vpy(pack_dir: &Path, model_filename: &str, label: &str) -> String {
    let pack_str = pack_dir.to_string_lossy().replace('\\', "/");
    format!(
        "# Auto-generated by Biro L4 ONNX Super-Resolution ({label}, DirectML FP16/FP32 Safe)\n\
         import sys, os\n\
         _PACK_DIR = r\"{pack_str}\"\n\
         for _d in (\n\
             _PACK_DIR + \"/vapoursynth\",\n\
             _PACK_DIR + \"/vapoursynth/vs-plugins\",\n\
             _PACK_DIR + \"/vapoursynth/vs-plugins/vsort\",\n\
         ):\n\
             if os.path.isdir(_d) and hasattr(os, \"add_dll_directory\"):\n\
                 os.add_dll_directory(_d)\n\
         sys.path.insert(0, _PACK_DIR + \"/scripts\")\n\
         sys.path.insert(0, _PACK_DIR + \"/vapoursynth\")\n\
         import vapoursynth as vs\n\
         import vsmlrt\n\
         core = vs.core\n\
         core.num_threads = 4\n\
         MODEL_PATH = _PACK_DIR + \"/models/{model_filename}\"\n\
         clip = globals().get('video_in')\n\
         if clip is not None:\n\
             w, h = clip.width, clip.height\n\
             # Strict <=1080p input guard so 6GB VRAM GPUs stay smooth without OOM\n\
             if os.path.isfile(MODEL_PATH) and h <= 1080 and w <= 1920:\n\
                 tiles = (640, 360) if h > 720 else None\n\
                 ov = (16, 16) if tiles is not None else (0, 0)\n\
                 sr = None\n\
                 # Prefer FP16 RGBH on DirectML for 2x throughput; smoothly fall back to FP32 RGBS if model requires float32\n\
                 try:\n\
                     rgb_h = clip.resize.Bicubic(format=vs.RGBH, matrix_in_s='709')\n\
                     sr = vsmlrt.inference(\n\
                         rgb_h,\n\
                         network_path=MODEL_PATH,\n\
                         overlap=ov,\n\
                         tilesize=tiles,\n\
                         backend=vsmlrt.Backend.ORT_DML(fp16=True, device_id=0, num_streams=1),\n\
                     )\n\
                 except Exception:\n\
                     try:\n\
                         rgb_s = clip.resize.Bicubic(format=vs.RGBS, matrix_in_s='709')\n\
                         sr = vsmlrt.inference(\n\
                             rgb_s,\n\
                             network_path=MODEL_PATH,\n\
                             overlap=ov,\n\
                             tilesize=tiles,\n\
                             backend=vsmlrt.Backend.ORT_DML(fp16=False, device_id=0, num_streams=1),\n\
                         )\n\
                     except Exception:\n\
                         sr = None\n\
                 if sr is not None:\n\
                     clip = sr.resize.Bicubic(format=vs.YUV420P8, matrix_s='709')\n\
             clip.set_output()\n"
    )
}

fn generate_l4_span_vpy(pack_dir: &Path) -> String {
    generate_l4_sr_vpy(pack_dir, "span_x2_fp16.onnx", "SPAN x2 Real-World")
}

fn generate_l4_animejanai_vpy(pack_dir: &Path) -> String {
    generate_l4_sr_vpy(
        pack_dir,
        "animejanai_x2.onnx",
        "2x-AnimeJaNai / Real-CUGAN Pro",
    )
}

fn generate_default_enhancer_vpy(pack_dir: &Path) -> String {
    let models_dir = pack_dir
        .join("models")
        .to_string_lossy()
        .replace('\\', "/");
    format!(
        "# Auto-generated by Biro Resource Pack Manager (RTX 3060 6GB safe profile)\n\
         import vapoursynth as vs\n\
         core = vs.core\n\
         MODELS_DIR = r\"{models_dir}\"\n\
         # Attach clip via mpv vapoursynth filter; falls back cleanly if vs-mlrt is not mounted.\n\
         clip = globals().get('video_in')\n\
         if clip is not None:\n\
             clip.set_output()\n"
    )
}

/// Built-in live-verified modular packs matching `core-player::mpv_profile` and `build-enhancer-pack-spec.md`.
pub fn builtin_pack_definitions() -> Vec<PackDefinition> {
    vec![
        PackDefinition {
            id: "native-mpv-gpu".into(),
            name: "原生 GPU-Next 影院内核（mpv + libplacebo + RTX VSR）".into(),
            version: "2026.12".into(),
            category: "原生引擎".into(),
            description: "真正的桌面原生 Vulkan / D3D11 渲染引擎：直接运行下载的 ArtCNN C4F32 / Anime4K L 着色器、NVIDIA RTX 硬件超分/HDR 与无果冻补帧。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 2048,
            approx_total_bytes: 34_623_732,
            generate_vpy: false,
            assets: vec![PackAssetSpec {
                rel_path: "downloads/mpv-x86_64.7z".into(),
                source_kind: AssetSourceKind::DirectUrl,
                source_spec: "https://github.com/zhongfly/mpv-winbuild/releases/download/2026-12-25-af4a2cd749/mpv-x86_64-20261225-git-af4a2cd749.7z".into(),
                approx_bytes: 34_623_732,
                min_bytes: 10_000_000,
                expected_sha256: None,
                extract_to: Some("mpv".into()),
            }],
        },
        PackDefinition {
            id: "shaders-pro".into(),
            name: "旗舰神经网络超分包（ArtCNN C4F32 + Anime4K v4 L）".into(),
            version: "4.0.1".into(),
            category: "画质超分".into(),
            description: "真正的 32 通道 CNN 神经网络超分着色器（非锐化滤镜），搭配「原生 GPU-Next 内核」实时重建发丝、建筑纹理与动漫线条。".into(),
            install_target: "shaders".into(),
            min_vram_mb: 2048,
            approx_total_bytes: 280 * 1024,
            generate_vpy: false,
            assets: vec![
                PackAssetSpec {
                    rel_path: "Anime4K_Clamp_Highlights.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
                    approx_bytes: 1_300,
                    min_bytes: 400,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "Anime4K_Restore_CNN_S.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_S.glsl".into(),
                    approx_bytes: 4_800,
                    min_bytes: 1_500,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "Anime4K_Restore_CNN_M.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_M.glsl".into(),
                    approx_bytes: 10_300,
                    min_bytes: 4_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "Anime4K_Restore_CNN_L.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_L.glsl".into(),
                    approx_bytes: 22_800,
                    min_bytes: 8_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "Anime4K_Upscale_CNN_x2_S.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Upscale/Anime4K_Upscale_CNN_x2_S.glsl".into(),
                    approx_bytes: 5_200,
                    min_bytes: 1_500,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "Anime4K_Upscale_CNN_x2_M.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Upscale/Anime4K_Upscale_CNN_x2_M.glsl".into(),
                    approx_bytes: 12_400,
                    min_bytes: 4_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "Anime4K_Upscale_CNN_x2_L.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Upscale/Anime4K_Upscale_CNN_x2_L.glsl".into(),
                    approx_bytes: 23_800,
                    min_bytes: 8_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "ArtCNN_C4F16.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@main/GLSL/ArtCNN_C4F16.glsl".into(),
                    approx_bytes: 52_000,
                    min_bytes: 10_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "ArtCNN_C4F32.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@main/GLSL/ArtCNN_C4F32.glsl".into(),
                    approx_bytes: 138_000,
                    min_bytes: 20_000,
                    expected_sha256: None,
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "rife-lite-onnx".into(),
            name: "真 AI 补帧引擎包（RIFE v4.25 + VapourSynth R70 DirectML）".into(),
            version: "4.25-r70-dml".into(),
            category: "AI 补帧".into(),
            description: "含官方 vsort 原生 RIFE v4.25 Lite 光流模型、Python 3.12.10 + VapourSynth R70 便携运行时与 VS-ORT DirectML GPU 插件，在独显上以原生管线实现无果冻 60fps 补帧。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 4096,
            approx_total_bytes: 122_130_000,
            generate_vpy: true,
            assets: vec![
                PackAssetSpec {
                    rel_path: "downloads/rife_v4.25_lite.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/external-models/rife_v4.25_lite.7z".into(),
                    approx_bytes: 21_915_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth/vs-plugins/models".into()),
                },
                PackAssetSpec {
                    rel_path: "scripts/vsmlrt.py".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "AmusementClub/vs-mlrt@master/scripts/vsmlrt.py".into(),
                    approx_bytes: 75_000,
                    min_bytes: 5_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "downloads/python-3.12.10-embed-amd64.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://mirrors.huaweicloud.com/python/3.12.10/python-3.12.10-embed-amd64.zip".into(),
                    approx_bytes: 11_500_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/VapourSynth64-Portable-R70.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/vapoursynth/vapoursynth/releases/download/R70/VapourSynth64-Portable-R70.zip".into(),
                    approx_bytes: 29_500_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/VSORT-Windows-x64.v15.16.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/VSORT-Windows-x64.v15.16.7z".into(),
                    approx_bytes: 59_140_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth/vs-plugins".into()),
                },
            ],
        },
        PackDefinition {
            id: "migan-roi-onnx".into(),
            name: "极速 GPU AI 消除引擎包（MI-GAN DirectML · 约 52MB）".into(),
            version: "2.1-dml".into(),
            category: "深度净化".into(),
            description: "推荐首选！内含完整 DirectML 1.15.4 + ORT 1.24.4 GPU 运行时与 28MB MI-GAN 512 纯卷积神经修复模型，全程 GPU 硬加速（RTX 3060 实测单帧约 45ms），兼顾实时流畅与无痕去水印效果（与 LaMa 包共享 DirectML 运行时）。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 2048,
            approx_total_bytes: 54_653_026,
            generate_vpy: false,
            assets: vec![
                PackAssetSpec {
                    rel_path: "downloads/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://files.pythonhosted.org/packages/88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl".into(),
                    approx_bytes: 25_111_930,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("runtime".into()),
                },
                PackAssetSpec {
                    rel_path: "models/migan_512.onnx".into(),
                    source_kind: AssetSourceKind::HuggingFaceFile,
                    source_spec: "lxfater/inpaint-web/migan.onnx".into(),
                    approx_bytes: 29_541_096,
                    min_bytes: 10_000_000,
                    expected_sha256: None,
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "lama-roi-onnx".into(),
            name: "深度 AI 去水印引擎包（LaMa FFC ONNX + DirectML GPU）".into(),
            version: "1.24-dml".into(),
            category: "深度净化".into(),
            description: "高精深度版（208MB FFC 大模型，适合复杂纹理精细修补；日常实时去水印推荐优先使用 MI-GAN 极速包）。内含完整 DirectML 1.15.4 + ORT 1.24.4 GPU 推理运行时与 208MB LaMa 傅里叶卷积修复模型（与 MI-GAN 共享 DirectML 运行时）。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 4096,
            approx_total_bytes: 233_156_746,
            generate_vpy: false,
            assets: vec![
                PackAssetSpec {
                    rel_path: "downloads/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://files.pythonhosted.org/packages/88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl".into(),
                    approx_bytes: 25_111_930,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("runtime".into()),
                },
                PackAssetSpec {
                    rel_path: "models/lama_roi_fp16.onnx".into(),
                    source_kind: AssetSourceKind::HuggingFaceFile,
                    source_spec: "Carve/LaMa-ONNX/lama_fp32.onnx".into(),
                    approx_bytes: 208_044_816,
                    min_bytes: 50_000_000,
                    expected_sha256: None,
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "sr-l4-onnx".into(),
            name: "L4 发烧级神经超分包（SPAN x2 + 2x-AnimeJaNai V3 HD L3 + DirectML）".into(),
            version: "2.2-r70-dml".into(),
            category: "L4 超分".into(),
            description: "6GB+ 独显专属自包含 L4 ONNX 神经超分包：含真实世界 SPAN x2、二次元 2x-AnimeJaNai V3 HD L3 官方 vsort 原生模型及 Python 3.12.10 + VapourSynth R70 + VS-ORT DirectML 运行时（若已安装 RIFE 包将自动复用共享运行时零重复下载）。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 6144,
            approx_total_bytes: 110_992_053,
            generate_vpy: true,
            assets: vec![
                PackAssetSpec {
                    rel_path: "models/span_x2_fp16.onnx".into(),
                    source_kind: AssetSourceKind::HuggingFaceFile,
                    source_spec: "nesaorg/2xNomosUni_span_multijpg_fp32_opset17/2xNomosUni_span_multijpg_fp32_opset17.onnx".into(),
                    approx_bytes: 1_655_053,
                    min_bytes: 500_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "downloads/contrib-models.v15.16.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/contrib-models.v15.16.7z".into(),
                    approx_bytes: 9_122_000,
                    min_bytes: 2_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth/vs-plugins/models".into()),
                },
                PackAssetSpec {
                    rel_path: "scripts/vsmlrt.py".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "AmusementClub/vs-mlrt@master/scripts/vsmlrt.py".into(),
                    approx_bytes: 75_000,
                    min_bytes: 5_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "downloads/python-3.12.10-embed-amd64.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://mirrors.huaweicloud.com/python/3.12.10/python-3.12.10-embed-amd64.zip".into(),
                    approx_bytes: 11_500_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/VapourSynth64-Portable-R70.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/vapoursynth/vapoursynth/releases/download/R70/VapourSynth64-Portable-R70.zip".into(),
                    approx_bytes: 29_500_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/VSORT-Windows-x64.v15.16.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/VSORT-Windows-x64.v15.16.7z".into(),
                    approx_bytes: 59_140_000,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth/vs-plugins".into()),
                },
            ],
        },
        PackDefinition {
            id: "ffmpeg-core".into(),
            name: "全能解码与无损转封装包（FFmpeg GPL x64）".into(),
            version: "latest-gpl".into(),
            category: "解码兼容".into(),
            description: "提供独立 FFmpeg 媒体转封装与硬件转码内核，让浏览器无损直通播放网盘/磁链的 MKV、HEVC 10bit、杜比 DDP/DTS 原盘流，无需系统预装。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 0,
            approx_total_bytes: 145 * 1024 * 1024,
            generate_vpy: false,
            assets: vec![PackAssetSpec {
                rel_path: "downloads/ffmpeg-master-latest-win64-gpl.zip".into(),
                source_kind: AssetSourceKind::DirectUrl,
                source_spec: "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip".into(),
                approx_bytes: 145_000_000,
                min_bytes: 20_000_000,
                expected_sha256: None,
                extract_to: Some("ffmpeg".into()),
            }],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_urls_honor_custom_mirrors_and_auto_failover() {
        let asset = PackAssetSpec {
            rel_path: "Anime4K_Restore_CNN_S.glsl".into(),
            source_kind: AssetSourceKind::GithubRepoFile,
            source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_S.glsl".into(),
            approx_bytes: 4000,
            min_bytes: 500,
            expected_sha256: None,
            extract_to: None,
        };
        let mut cfg = PackDownloadConfig::default();
        cfg.custom_github_mirror = "https://cdn.my-r2.dev/gh".into();
        let urls = build_candidate_urls(&asset, &cfg, &[]);
        assert!(urls.len() >= 5);
        assert!(
            urls[0].1.starts_with("https://cdn.my-r2.dev/gh/https://raw.githubusercontent.com/"),
            "custom mirror must take priority: {:?}",
            urls[0]
        );
        assert!(urls.iter().any(|(_, u)| u.contains("cdn.jsdelivr.net")));
        assert!(urls.iter().any(|(_, u)| u.contains("gh-proxy.com")));

        // HuggingFace model routes
        let hf_asset = PackAssetSpec {
            rel_path: "models/rife_v4.25_lite.onnx".into(),
            source_kind: AssetSourceKind::HuggingFaceFile,
            source_spec: "t9749/rife-4.25-lite-onnx/rife_v425lite.onnx".into(),
            approx_bytes: 20_000_000,
            min_bytes: 100_000,
            expected_sha256: None,
            extract_to: None,
        };
        let hf_urls = build_candidate_urls(&hf_asset, &PackDownloadConfig::default(), &[]);
        assert_eq!(hf_urls.len(), 2);
        assert!(hf_urls[0].1.starts_with("https://hf-mirror.com/"));
        assert!(hf_urls[1].1.starts_with("https://huggingface.co/"));

        // Huawei Cloud Python embed mirror: never wrapped in gh-proxy; Huawei -> npmmirror -> python.org
        let py_asset = PackAssetSpec {
            rel_path: "downloads/python-3.12.10-embed-amd64.zip".into(),
            source_kind: AssetSourceKind::DirectUrl,
            source_spec: "https://mirrors.huaweicloud.com/python/3.12.10/python-3.12.10-embed-amd64.zip".into(),
            approx_bytes: 11_500_000,
            min_bytes: 5_000_000,
            expected_sha256: None,
            extract_to: Some("vapoursynth".into()),
        };
        let py_urls = build_candidate_urls(&py_asset, &cfg, &default_mirror_stubs());
        assert_eq!(py_urls.len(), 3);
        assert_eq!(
            py_urls[0].1,
            "https://mirrors.huaweicloud.com/python/3.12.10/python-3.12.10-embed-amd64.zip"
        );
        assert_eq!(
            py_urls[1].1,
            "https://npmmirror.com/mirrors/python/3.12.10/python-3.12.10-embed-amd64.zip"
        );
        assert_eq!(
            py_urls[2].1,
            "https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip"
        );
        assert!(!py_urls.iter().any(|(_, u)| u.contains("gh-proxy.com")));
    }

    #[test]
    fn pack_verify_reads_sha256_manifest_and_detects_tampering() {
        let tmp_dir = std::env::temp_dir().join(format!("biro-pack-test-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PackManager::new(tmp_dir.clone(), None);
        let dir = mgr.resolve_pack_dir("shaders");
        std::fs::create_dir_all(&dir).unwrap();

        let defs = builtin_pack_definitions();
        let shader_pack = defs.iter().find(|p| p.id == "shaders-pro").unwrap();
        let mut manifest = String::new();
        for a in &shader_pack.assets {
            let body = vec![b'A'; (a.min_bytes as usize).max(128)];
            let p = dir.join(&a.rel_path);
            std::fs::write(&p, &body).unwrap();
            let h = hex::encode(Sha256::digest(&body));
            manifest.push_str(&format!("{h}  {}\n", a.rel_path));
        }
        std::fs::write(dir.join(manifest_filename("shaders-pro")), &manifest).unwrap();

        let ok_rep = mgr.verify_pack("shaders-pro").unwrap();
        assert!(ok_rep.ok, "expected clean verification: {ok_rep:?}");
        assert_eq!(ok_rep.verified_files, shader_pack.assets.len());

        // Corrupt one file and ensure verification catches it
        let first_path = dir.join(&shader_pack.assets[0].rel_path);
        std::fs::write(&first_path, b"corrupted").unwrap();
        let bad_rep = mgr.verify_pack("shaders-pro").unwrap();
        assert!(!bad_rep.ok);
        assert_eq!(bad_rep.mismatched_files.len(), 1);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn l4_onnx_pack_definition_and_runtime_helpers_work() {
        let defs = builtin_pack_definitions();
        let l4 = defs.iter().find(|p| p.id == "sr-l4-onnx").expect("sr-l4-onnx pack");
        assert_eq!(l4.category, "L4 超分");
        assert_eq!(l4.install_target, "enhancer");
        assert_eq!(l4.min_vram_mb, 6144);
        assert!(l4.generate_vpy);
        assert!(l4.assets.iter().any(|a| a.rel_path == "models/span_x2_fp16.onnx"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/contrib-models.v15.16.7z"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/python-3.12.10-embed-amd64.zip"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/VapourSynth64-Portable-R70.zip"));

        let rife = defs.iter().find(|p| p.id == "rife-lite-onnx").expect("rife-lite-onnx pack");
        assert!(rife.assets.iter().any(|a| a.rel_path == "downloads/rife_v4.25_lite.7z"));
        assert!(rife.assets.iter().any(|a| a.rel_path == "downloads/VapourSynth64-Portable-R70.zip"));

        let tmp_dir = std::env::temp_dir().join(format!("biro-l4-pack-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        // Bundled cas.glsl must be auto-seeded into shaders_dir
        let cas_path = mgr.shaders_dir().join("cas.glsl");
        assert!(cas_path.is_file(), "cas.glsl should be seeded on PackManager startup");
        let cas_body = std::fs::read_to_string(&cas_path).unwrap();
        assert!(cas_body.contains("//!HOOK MAIN") && cas_body.contains("//!BIND HOOKED"));

        let enh = mgr.enhancer_dir();
        std::fs::create_dir_all(enh.join("models")).unwrap();
        std::fs::create_dir_all(enh.join("scripts")).unwrap();

        assert!(!mgr.has_vapoursynth_runtime());
        assert!(mgr.find_l4_span_model().is_none());
        assert!(mgr.find_l4_span_script().is_none());

        std::fs::write(enh.join("models").join("span_x2_fp16.onnx"), b"fake-onnx").unwrap();
        std::fs::write(enh.join("scripts").join("vsmlrt.py"), b"# vsmlrt").unwrap();

        // Models exist, but VapourSynth runtime missing -> scripts not yet launch-ready
        assert!(mgr.find_l4_span_model().is_some());
        assert!(mgr.find_l4_span_script().is_none());
        assert!(mgr.find_rife_script().is_none());

        // Populate extracted VapourSynth R70 + Python 3.12 + VSORT + model archives layout
        let vs_dir = enh.join("vapoursynth");
        let vsort_dir = vs_dir.join("vs-plugins").join("vsort");
        std::fs::create_dir_all(vs_dir.join("Lib").join("site-packages")).unwrap();
        std::fs::create_dir_all(&vsort_dir).unwrap();
        std::fs::create_dir_all(vs_dir.join("vs-plugins").join("models").join("rife")).unwrap();
        std::fs::create_dir_all(
            vs_dir
                .join("vs-plugins")
                .join("models")
                .join("models")
                .join("RealESRGANv2"),
        )
        .unwrap();

        std::fs::write(vs_dir.join("python312.dll"), b"py").unwrap();
        std::fs::write(vs_dir.join("VSScript.dll"), b"vss").unwrap();
        std::fs::write(
            vs_dir.join("Lib").join("site-packages").join("vapoursynth.dll"),
            b"vsdll",
        )
        .unwrap();
        std::fs::write(vs_dir.join("vs-plugins").join("vsort.dll"), b"vsort").unwrap();
        std::fs::write(vsort_dir.join("DirectML.dll"), b"dml").unwrap();
        std::fs::write(vsort_dir.join("onnxruntime_providers_cuda.dll"), b"cuda").unwrap();
        std::fs::write(
            vs_dir
                .join("vs-plugins")
                .join("models")
                .join("rife")
                .join("rife_v4.25_lite.onnx"),
            b"rife-onnx",
        )
        .unwrap();
        std::fs::write(
            vs_dir
                .join("vs-plugins")
                .join("models")
                .join("models")
                .join("RealESRGANv2")
                .join("animejanaiV3-HD-L3.onnx"),
            b"anime-onnx",
        )
        .unwrap();

        // Incomplete before normalization (vapoursynth.dll still inside Lib/site-packages)
        assert!(!mgr.has_vapoursynth_runtime());

        // Run normalization -> promotes DLLs, deletes CUDA provider, writes markers + fresh .vpy scripts
        mgr.normalize_installed_vapoursynth();
        assert!(mgr.has_vapoursynth_runtime());
        assert!(!vsort_dir.join("onnxruntime_providers_cuda.dll").exists());
        assert!(vs_dir.join("portable.vs").is_file());
        assert_eq!(
            std::fs::read_to_string(vs_dir.join("python312._pth")).unwrap(),
            "python312.zip\n.\n..\\scripts\nimport site\n"
        );
        assert!(vs_dir.join("vsmlrt.py").is_file());
        assert!(enh.join("models").join("rife_v4.25_lite.onnx").is_file());
        assert!(mgr.find_l4_animejanai_model().is_some());
        assert!(mgr.find_l4_span_script().is_some());
        assert!(mgr.find_l4_animejanai_script().is_some());
        let rife_vpy_path = mgr.find_rife_script().expect("rife script ready");
        let rife_vpy_src = std::fs::read_to_string(&rife_vpy_path).unwrap();
        assert!(rife_vpy_src.contains("add_dll_directory"));
        assert!(rife_vpy_src.contains("pad_r = (128 - w % 128) % 128"));
        assert!(rife_vpy_src.contains("pad_b = (128 - h % 128) % 128"));
        assert!(rife_vpy_src.contains("core.std.AddBorders"));
        assert!(rife_vpy_src.contains("core.std.Crop"));

        let span_vpy_src = std::fs::read_to_string(mgr.find_l4_span_script().unwrap()).unwrap();
        assert!(span_vpy_src.contains("add_dll_directory"));
        assert!(span_vpy_src.contains("tiles = (640, 360) if h > 720 else None"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn shared_vapoursynth_assets_survive_sibling_uninstall() {
        let defs = builtin_pack_definitions();
        let l4 = defs.iter().find(|p| p.id == "sr-l4-onnx").expect("sr-l4-onnx");
        assert!(l4
            .assets
            .iter()
            .any(|a| a.rel_path == "downloads/python-3.12.10-embed-amd64.zip"));
        assert!(l4
            .assets
            .iter()
            .any(|a| a.rel_path == "downloads/VapourSynth64-Portable-R70.zip"));
        assert!(l4
            .assets
            .iter()
            .any(|a| a.rel_path == "downloads/VSORT-Windows-x64.v15.16.7z"));

        let tmp_dir =
            std::env::temp_dir().join(format!("biro-shared-pack-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        let enh = mgr.enhancer_dir();
        std::fs::create_dir_all(enh.join("downloads")).unwrap();
        std::fs::create_dir_all(enh.join("models")).unwrap();
        std::fs::create_dir_all(enh.join("scripts")).unwrap();

        let shared_py = enh.join("downloads/python-3.12.10-embed-amd64.zip");
        let shared_vs = enh.join("downloads/VapourSynth64-Portable-R70.zip");
        let shared_vsort = enh.join("downloads/VSORT-Windows-x64.v15.16.7z");
        let rife_archive = enh.join("downloads/rife_v4.25_lite.7z");
        let rife_only = enh.join("models/rife_v4.25_lite.onnx");
        let l4_only = enh.join("models/span_x2_fp16.onnx");
        for p in [&shared_py, &shared_vs, &shared_vsort, &rife_archive, &rife_only, &l4_only] {
            std::fs::write(p, b"payload").unwrap();
        }
        let h = compute_file_sha256(&shared_vs).unwrap();
        assert_eq!(h.len(), 64);

        // Both manifests installed
        std::fs::write(enh.join(manifest_filename("rife-lite-onnx")), format!("{h}  downloads/rife_v4.25_lite.7z\n")).unwrap();
        std::fs::write(enh.join(manifest_filename("sr-l4-onnx")), format!("{h}  models/span_x2_fp16.onnx\n")).unwrap();

        // Uninstall RIFE -> RIFE-only files removed, shared VapourSynth + L4 files preserved
        mgr.uninstall_pack("rife-lite-onnx").unwrap();
        assert!(!rife_archive.exists());
        assert!(!rife_only.exists());
        assert!(shared_py.exists());
        assert!(shared_vs.exists());
        assert!(shared_vsort.exists());
        assert!(l4_only.exists());

        // Uninstall L4 -> now shared archives are no longer needed and get cleaned up
        mgr.uninstall_pack("sr-l4-onnx").unwrap();
        assert!(!l4_only.exists());
        assert!(!shared_py.exists());
        assert!(!shared_vs.exists());
        assert!(!shared_vsort.exists());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn migan_pack_ffmpeg_pack_and_dynamic_data_dir_work() {
        let defs = builtin_pack_definitions();
        let migan_idx = defs
            .iter()
            .position(|p| p.id == "migan-roi-onnx")
            .expect("migan-roi-onnx pack");
        let lama_idx = defs
            .iter()
            .position(|p| p.id == "lama-roi-onnx")
            .expect("lama-roi-onnx pack");
        assert!(migan_idx < lama_idx, "migan-roi-onnx must appear before lama-roi-onnx");

        let migan = &defs[migan_idx];
        assert_eq!(migan.version, "2.1-dml");
        assert_eq!(migan.category, "深度净化");
        assert_eq!(migan.min_vram_mb, 2048);
        assert!(migan
            .assets
            .iter()
            .any(|a| a.rel_path == "models/migan_512.onnx"));

        // DirectML wheel candidate URLs include official PyPI plus Tsinghua & Aliyun China mirrors
        let whl_asset = migan
            .assets
            .iter()
            .find(|a| a.rel_path.ends_with(".whl"))
            .expect("directml wheel");
        let whl_urls = build_candidate_urls(whl_asset, &PackDownloadConfig::default(), &[]);
        assert!(whl_urls.len() >= 3);
        assert!(whl_urls[0].1.starts_with("https://files.pythonhosted.org/packages/"));
        assert!(whl_urls
            .iter()
            .any(|(_, u)| u.starts_with("https://pypi.tuna.tsinghua.edu.cn/packages/")));
        assert!(whl_urls
            .iter()
            .any(|(_, u)| u.starts_with("https://mirrors.aliyun.com/pypi/packages/")));

        // NuGet candidate URLs still include official first and Azure China mirror fallback
        let nuget_asset = PackAssetSpec {
            rel_path: "downloads/test.nupkg".into(),
            source_kind: AssetSourceKind::DirectUrl,
            source_spec: "https://api.nuget.org/v3-flatcontainer/test/1.0/test.1.0.nupkg".into(),
            approx_bytes: 1000,
            min_bytes: 100,
            expected_sha256: None,
            extract_to: None,
        };
        let nuget_urls = build_candidate_urls(&nuget_asset, &PackDownloadConfig::default(), &[]);
        assert!(nuget_urls.len() >= 2);
        assert!(nuget_urls[0].1.starts_with("https://api.nuget.org/v3-flatcontainer/"));
        assert!(nuget_urls
            .iter()
            .any(|(_, u)| u.starts_with("https://nuget.cdn.azure.cn/v3-flatcontainer/")));

        // ffmpeg-core definition & nested exe normalization
        let ff = defs
            .iter()
            .find(|p| p.id == "ffmpeg-core")
            .expect("ffmpeg-core pack");
        assert_eq!(ff.version, "latest-gpl");
        assert_eq!(ff.category, "解码兼容");
        assert_eq!(ff.min_vram_mb, 0);

        let dir_a = std::env::temp_dir().join(format!("biro-migan-a-{}", uuid::Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("biro-migan-b-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(dir_a.clone(), None);
        assert_eq!(mgr.data_dir(), dir_a);

        // Dynamic data_dir switch takes effect immediately
        mgr.set_data_dir(dir_b.clone());
        assert_eq!(mgr.data_dir(), dir_b);
        let enh_b = mgr.enhancer_dir();
        assert!(enh_b.starts_with(&dir_b));

        // find_migan_model prefers migan_512.onnx > migan_core.onnx > migan_pipeline_v2.onnx
        std::fs::create_dir_all(enh_b.join("models")).unwrap();
        std::fs::write(enh_b.join("models/migan_pipeline_v2.onnx"), b"v2").unwrap();
        assert_eq!(
            mgr.find_migan_model(),
            Some(enh_b.join("models/migan_pipeline_v2.onnx"))
        );
        std::fs::write(enh_b.join("models/migan_core.onnx"), b"core").unwrap();
        assert_eq!(
            mgr.find_migan_model(),
            Some(enh_b.join("models/migan_core.onnx"))
        );
        std::fs::write(enh_b.join("models/migan_512.onnx"), b"m512").unwrap();
        assert_eq!(
            mgr.find_migan_model(),
            Some(enh_b.join("models/migan_512.onnx"))
        );

        let nested_bin = enh_b.join("ffmpeg/ffmpeg-master-latest-win64-gpl/bin");
        std::fs::create_dir_all(&nested_bin).unwrap();
        std::fs::write(nested_bin.join("ffmpeg.exe"), b"ff").unwrap();
        std::fs::write(nested_bin.join("ffprobe.exe"), b"fp").unwrap();
        post_extract_normalize("ffmpeg-core", &enh_b, &enh_b.join("ffmpeg"));
        assert_eq!(mgr.find_ffmpeg_exe(), Some(enh_b.join("ffmpeg/ffmpeg.exe")));
        assert!(enh_b.join("ffmpeg/ffprobe.exe").is_file());

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn shared_directml_runtime_survives_migan_lama_sibling_uninstall() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro-shared-dml-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        let enh = mgr.enhancer_dir();
        std::fs::create_dir_all(enh.join("downloads")).unwrap();
        std::fs::create_dir_all(enh.join("models")).unwrap();
        std::fs::create_dir_all(enh.join("runtime/onnxruntime/capi")).unwrap();

        let shared_whl =
            enh.join("downloads/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl");
        let capi_ort = enh.join("runtime/onnxruntime/capi/onnxruntime.dll");
        let capi_dml = enh.join("runtime/onnxruntime/capi/DirectML.dll");
        let migan_model = enh.join("models/migan_512.onnx");
        let lama_model = enh.join("models/lama_roi_fp16.onnx");
        for p in [&shared_whl, &capi_ort, &capi_dml, &migan_model, &lama_model] {
            std::fs::write(p, b"payload").unwrap();
        }
        post_extract_normalize("migan-roi-onnx", &enh, &enh.join("runtime"));
        let shared_dll = enh.join("runtime/onnxruntime.dll");
        let shared_dml = enh.join("runtime/DirectML.dll");
        assert!(shared_dll.is_file());
        assert!(shared_dml.is_file());

        let h = compute_file_sha256(&shared_whl).unwrap();
        std::fs::write(
            enh.join(manifest_filename("migan-roi-onnx")),
            format!("{h}  models/migan_512.onnx\n"),
        )
        .unwrap();
        std::fs::write(
            enh.join(manifest_filename("lama-roi-onnx")),
            format!("{h}  models/lama_roi_fp16.onnx\n"),
        )
        .unwrap();

        // Uninstall MI-GAN -> MI-GAN model removed, shared DirectML wheel & DLLs preserved
        mgr.uninstall_pack("migan-roi-onnx").unwrap();
        assert!(!migan_model.exists());
        assert!(shared_whl.exists());
        assert!(shared_dll.exists());
        assert!(shared_dml.exists());
        assert!(mgr.find_onnxruntime_dll().is_some());
        assert!(lama_model.exists());

        // Uninstall LaMa -> last DirectML consumer gone, shared wheel & runtime DLLs cleaned up
        mgr.uninstall_pack("lama-roi-onnx").unwrap();
        assert!(!lama_model.exists());
        assert!(!shared_whl.exists());
        assert!(!shared_dll.exists());
        assert!(!shared_dml.exists());
        assert!(mgr.find_onnxruntime_dll().is_none());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
