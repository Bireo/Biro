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
const BUNDLED_FSR_GLSL: &str = include_str!("../../../assets/shaders/FSR.glsl");
const BUNDLED_LETTERBOX_GLSL: &str = include_str!("../../../assets/shaders/letterbox_purify.glsl");
const BUNDLED_ALPHA_DEBLEND_GLSL: &str =
    include_str!("../../../assets/shaders/alpha_deblend_purify.glsl");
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
    /// SHA-256 obtained independently from the trusted manifest publisher.
    /// The downloaded manifest cannot establish its own trust.
    pub custom_manifest_sha256: String,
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
            custom_manifest_sha256: String::new(),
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
    /// `"idle"` | `"downloading"` | `"verifying"` | `"merging"` | `"extracting"` | `"completed"` | `"cancelled"` | `"failed"`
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
    /// Presence and a local, self-created file manifest are not provenance.
    pub trust_status: String,
    pub new_install_allowed: bool,
    pub progress: Option<PackInstallProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackVerifyReport {
    pub pack_id: String,
    pub ok: bool,
    pub verified_files: usize,
    pub integrity_verified_files: usize,
    pub trust_status: String,
    pub unpinned_files: Vec<String>,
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExistingRuntimeStamp {
    bytes: u64,
    modified: std::time::SystemTime,
}

fn existing_runtime_stamp(path: &Path) -> Option<ExistingRuntimeStamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || unsafe_link(&meta) { return None; }
    Some(ExistingRuntimeStamp { bytes: meta.len(), modified: meta.modified().ok()? })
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
    // Startup migration or completed pinned installation only. The stamp detects
    // newly introduced/replaced files during the session; it is not a signature.
    existing_runtime: Arc<RwLock<HashMap<PathBuf, ExistingRuntimeStamp>>>,
}

impl PackManager {
    pub fn new(data_dir: PathBuf, initial_config: Option<PackDownloadConfig>) -> Self {
        let http = Client::builder()
            .user_agent(PACK_UA)
            .connect_timeout(Duration::from_secs(12))
            .read_timeout(Duration::from_secs(30))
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
            existing_runtime: Arc::new(RwLock::new(HashMap::new())),
        };
        mgr.ensure_bundled_shaders();
        mgr.normalize_installed_vapoursynth();
        mgr.capture_existing_runtime_root();
        mgr
    }

    fn capture_runtime_tree(&self, dir: &Path, depth: usize) {
        if depth == 0 { return; }
        let Ok(meta) = std::fs::symlink_metadata(dir) else { return; };
        if unsafe_link(&meta) { return; }
        if meta.is_file() {
            if let Some(stamp) = existing_runtime_stamp(dir) {
                if let Ok(mut map) = self.existing_runtime.write() { map.insert(dir.to_path_buf(), stamp); }
            }
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return; };
        for entry in entries.flatten() {
            self.capture_runtime_tree(&entry.path(), depth - 1);
        }
    }

    fn capture_existing_runtime_root(&self) {
        let root = self.enhancer_dir();
        // Only already-present candidate component directories. No archives are
        // unpacked, and these resources remain explicitly legacy_unverified.
        for sub in ["mpv", "ffmpeg", "whisper", "runtime", "vapoursynth", "models", "scripts"] {
            self.capture_runtime_tree(&root.join(sub), 8);
        }
    }

    fn runtime_unchanged(&self, path: &Path) -> bool {
        let Some(current) = existing_runtime_stamp(path) else { return false; };
        self.existing_runtime.read().ok().and_then(|map| map.get(path).cloned()).is_some_and(|old| old == current)
    }

    fn find_existing_runtime_file(&self, dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
        if depth == 0 || std::fs::symlink_metadata(dir).ok().is_some_and(|m| unsafe_link(&m)) {
            return None;
        }
        let direct = dir.join(name);
        if self.runtime_unchanged(&direct) { return Some(direct); }
        let entries = std::fs::read_dir(dir).ok()?;
        entries.filter_map(Result::ok).find_map(|entry| {
            let p = entry.path();
            let meta = std::fs::symlink_metadata(&p).ok()?;
            if unsafe_link(&meta) { return None; }
            if meta.is_dir() { self.find_existing_runtime_file(&p, name, depth - 1) }
            else if entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) && self.runtime_unchanged(&p) { Some(p) }
            else { None }
        })
    }

    fn capture_completed_runtime(&self, def: &PackDefinition, dir: &Path) {
        if def.install_target != "enhancer" || validate_trusted_definition(def).is_err() { return; }
        for asset in &def.assets {
            if let Ok(path) = scoped_install_path(dir, &asset.rel_path) {
                if let Some(stamp) = existing_runtime_stamp(&path) {
                    if let Ok(mut map) = self.existing_runtime.write() { map.insert(path, stamp); }
                }
            }
            if let Some(target) = &asset.extract_to {
                if let Ok(path) = scoped_install_path(dir, target) { self.capture_runtime_tree(&path, 8); }
            }
        }
        // Normalizers may copy validated archives' installed files into their
        // canonical runtime paths. Only refresh the component of this exact pack.
        let subdirs: &[&str] = match def.id.as_str() {
            "native-mpv-gpu" => &["mpv"],
            "ffmpeg-core" => &["ffmpeg"],
            "whisper-ai-sub" => &["whisper"],
            "ai-sr-rife-dml" | "nvidia-tensorrt-pro" => &["vapoursynth", "scripts"],
            _ => &[],
        };
        for sub in subdirs { self.capture_runtime_tree(&dir.join(sub), 8); }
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
        next.custom_manifest_sha256 = next.custom_manifest_sha256.trim().to_ascii_lowercase();
        let previous = self.get_config();
        if previous.custom_manifest_url != next.custom_manifest_url
            || previous.custom_manifest_sha256 != next.custom_manifest_sha256 {
            if let Ok(mut remote) = self.remote_packs.write() {
                remote.clear();
            }
        }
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

    /// Ensures bundled GLSL shaders (`FSR.glsl`, `cas.glsl`, `letterbox_purify.glsl`,
    /// `alpha_deblend_purify.glsl`, `split_compare.glsl`) are always present in `shaders_dir()`,
    /// and mirrors any neural shaders installed inside `enhancer/shaders/`.
    pub fn ensure_bundled_shaders(&self) {
        let dir = self.shaders_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        for (name, body) in [
            ("FSR.glsl", BUNDLED_FSR_GLSL),
            ("cas.glsl", BUNDLED_CAS_GLSL),
            ("letterbox_purify.glsl", BUNDLED_LETTERBOX_GLSL),
            ("alpha_deblend_purify.glsl", BUNDLED_ALPHA_DEBLEND_GLSL),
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
        // Mirror downloaded neural GLSL shaders from unified `native-mpv-gpu` (`enhancer/shaders/*.glsl`) into `shaders_dir()`
        let enh_shaders = self.enhancer_dir().join("shaders");
        if let Ok(rd) = std::fs::read_dir(&enh_shaders) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("glsl"))
                    .unwrap_or(false)
                {
                    if let Some(name) = p.file_name() {
                        copy_if_missing_or_diff_size(&p, &dir.join(name));
                    }
                }
            }
        }
    }

    pub fn has_pro_shaders_installed(&self) -> bool {
        let sdir = self.shaders_dir();
        let esdir = self.enhancer_dir().join("shaders");
        (sdir.join("ArtCNN_C4F32.glsl").is_file() || esdir.join("ArtCNN_C4F32.glsl").is_file())
            && (sdir.join("Anime4K_Upscale_CNN_x2_L.glsl").is_file()
                || esdir.join("Anime4K_Upscale_CNN_x2_L.glsl").is_file())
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
        self.find_existing_runtime_file(&self.enhancer_dir().join("mpv"), "mpv.exe", 4)
    }

    pub fn find_onnxruntime_dll(&self) -> Option<PathBuf> {
        self.find_existing_runtime_file(&self.enhancer_dir().join("runtime"), "onnxruntime.dll", 6)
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
        self.find_existing_runtime_file(&self.enhancer_dir().join("ffmpeg"), "ffmpeg.exe", 5)
            .or_else(|| self.find_existing_runtime_file(&self.enhancer_dir().join("mpv"), "ffmpeg.exe", 4))
    }

    pub fn find_ffprobe_exe(&self) -> Option<PathBuf> {
        self.find_existing_runtime_file(&self.enhancer_dir().join("ffmpeg"), "ffprobe.exe", 5)
            .or_else(|| self.find_existing_runtime_file(&self.enhancer_dir().join("mpv"), "ffprobe.exe", 4))
    }

    pub fn find_rife_model(&self) -> Option<PathBuf> {
        let enh = self.enhancer_dir();
        let vs_models = enh.join("vapoursynth").join("vs-plugins").join("models");
        [
            enh.join("models").join("rife_v4.25_lite.onnx"),
            vs_models.join("rife").join("rife_v4.25_lite.onnx"),
            vs_models.join("rife_v2").join("rife_v4.25_lite.onnx"),
        ]
        .into_iter()
        .find(|p| self.runtime_unchanged(p))
    }

    pub fn find_rife_script(&self) -> Option<PathBuf> {
        let vpy = self.enhancer_dir().join("scripts").join("rife_60fps.vpy");
        if self.find_rife_model().is_some() && self.runtime_unchanged(&vpy) && self.has_vapoursynth_runtime() {
            Some(vpy)
        } else {
            None
        }
    }

    pub fn is_pack_installed(&self, pack_id: &str) -> bool {
        let Some(def) = self.find_definition(pack_id) else {
            return false;
        };
        if def.assets.is_empty() {
            return false;
        }
        let dir = self.resolve_pack_dir(&def.install_target);
        def.assets.iter().all(|a| {
            std::fs::metadata(dir.join(&a.rel_path))
                .map(|m| m.is_file() && m.len() >= a.min_bytes.max(1))
                .unwrap_or(false)
        })
    }

    pub fn has_vapoursynth_runtime(&self) -> bool {
        let vs_dir = self.enhancer_dir().join("vapoursynth");
        if !vs_dir.is_dir() {
            return false;
        }
        let has_py = self.runtime_unchanged(&vs_dir.join("python312.dll"));
        let has_vs = self.runtime_unchanged(&vs_dir.join("vapoursynth.dll"))
            || self.runtime_unchanged(&vs_dir.join("libvapoursynth.dll"))
            || self.runtime_unchanged(&vs_dir.join("vapoursynth.cp312-win_amd64.pyd"));
        let has_vsscript =
            self.runtime_unchanged(&vs_dir.join("VSScript.dll")) || self.runtime_unchanged(&vs_dir.join("vsscript.dll"));
        let plugins_dir = vs_dir.join("vs-plugins");
        let has_vsort = self.runtime_unchanged(&plugins_dir.join("vsort.dll"));
        let has_dml = self.runtime_unchanged(&plugins_dir.join("vsort").join("DirectML.dll"));
        has_py && has_vs && has_vsscript && has_vsort && has_dml
            && (self.runtime_unchanged(&self.enhancer_dir().join("scripts/vsmlrt.py"))
                || self.runtime_unchanged(&vs_dir.join("vsmlrt.py")))
    }

    pub fn find_l4_span_model(&self) -> Option<PathBuf> {
        let p = self.enhancer_dir().join("models").join("span_x2_fp16.onnx");
        if self.runtime_unchanged(&p) { Some(p) } else { None }
    }

    pub fn find_l4_realesrgan_model(&self) -> Option<PathBuf> {
        let p = self.enhancer_dir().join("models").join("real_esrgan_x2.onnx");
        if self.runtime_unchanged(&p) { Some(p) } else { None }
    }

    pub fn find_l4_animejanai_model(&self) -> Option<PathBuf> {
        let p = self.enhancer_dir().join("models").join("animejanai_x2.onnx");
        if self.runtime_unchanged(&p) { Some(p) } else { None }
    }

    pub fn find_l4_span_script(&self) -> Option<PathBuf> {
        let vpy = self.enhancer_dir().join("scripts").join("sr_l4_span.vpy");
        if self.find_l4_span_model().is_some() && self.runtime_unchanged(&vpy) && self.has_vapoursynth_runtime() {
            Some(vpy)
        } else {
            None
        }
    }

    pub fn find_l4_realesrgan_script(&self) -> Option<PathBuf> {
        let vpy = self
            .enhancer_dir()
            .join("scripts")
            .join("sr_l4_realesrgan.vpy");
        if self.find_l4_realesrgan_model().is_some()
            && self.runtime_unchanged(&vpy)
            && self.has_vapoursynth_runtime()
        {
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
            && self.runtime_unchanged(&vpy)
            && self.has_vapoursynth_runtime()
        {
            Some(vpy)
        } else {
            None
        }
    }

    pub fn has_tensorrt_runtime(&self) -> bool {
        let plugins = self.enhancer_dir().join("vapoursynth").join("vs-plugins");
        if !plugins.is_dir() {
            return false;
        }
        let has_vstrt = self.find_existing_runtime_file(&plugins, "vstrt.dll", 4).is_some();
        let has_trtexec = self.find_existing_runtime_file(&plugins, "trtexec.exe", 5).is_some();
        has_vstrt && has_trtexec
    }

    pub fn find_whisper_cli(&self) -> Option<PathBuf> {
        let base = self.enhancer_dir().join("whisper");
        ["whisper-cli.exe", "main.exe"].into_iter()
            .find_map(|name| self.find_existing_runtime_file(&base, name, 5))
    }

    pub fn find_whisper_model(&self) -> Option<PathBuf> {
        let models = self.enhancer_dir().join("models");
        for name in [
            "ggml-large-v3-turbo-q5_0.bin",
            "ggml-small.bin",
            "ggml-base.bin",
        ] {
            let p = models.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        None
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
        let canonical = match pack_id {
            "shaders-pro" => "native-mpv-gpu",
            "rife-lite-onnx" | "sr-l4-onnx" => "ai-sr-rife-dml",
            other => other,
        };
        self.all_definitions()
            .into_iter()
            .find(|p| p.id == pack_id || p.id == canonical)
    }

    /// Loads optional developer custom manifest JSON (`custom_manifest_url`) if configured.
    pub async fn sync_custom_manifest(&self) -> Result<usize, String> {
        let cfg = self.get_config();
        let url = cfg.custom_manifest_url;
        if url.is_empty() {
            if let Ok(mut r) = self.remote_packs.write() {
                r.clear();
            }
            return Ok(0);
        }
        if !url.starts_with("https://") {
            return Err("自定义资源清单必须使用 HTTPS".into());
        }
        if !valid_sha256(&cfg.custom_manifest_sha256) {
            return Err("资源清单缺少通过可信渠道独立取得的 SHA-256，禁止加载".into());
        }
        let mut resp = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .map_err(|e| format!("拉取自定义资源清单失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("自定义资源清单返回 HTTP {}", resp.status()));
        }
        const MANIFEST_LIMIT: usize = 1024 * 1024;
        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| format!("读取自定义资源清单失败: {e}"))? {
            if bytes.len().saturating_add(chunk.len()) > MANIFEST_LIMIT {
                return Err("自定义资源清单超过 1MiB 限制".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        if !hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(&cfg.custom_manifest_sha256) {
            return Err("自定义资源清单 SHA-256 与可信值不符".into());
        }
        let parsed: RemotePackManifest = serde_json::from_slice(&bytes)
            .map_err(|e| format!("解析自定义资源清单 JSON 失败: {e}"))?;
        let mut ids = std::collections::HashSet::new();
        for def in &parsed.packs {
            validate_trusted_definition(def)?;
            if !ids.insert(def.id.clone()) { return Err("自定义资源清单存在重复包名".into()); }
        }
        // Do not install a response from an old manifest when user config changes in flight.
        let active = self.get_config();
        if active.custom_manifest_url != url || active.custom_manifest_sha256 != cfg.custom_manifest_sha256 {
            return Err("资源清单配置已更新，请重新加载".into());
        }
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
                let new_install_allowed = validate_trusted_definition(&def).is_ok();
                let trust_status = if installed {
                    if new_install_allowed { "pinned_unverified" } else { "legacy_unverified" }
                } else if installed_files > 0 { "incomplete" } else { "missing" };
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
                    trust_status: trust_status.to_string(),
                    new_install_allowed,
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
        // Refuse unpinned downloads and updates before any I/O or background task.
        validate_trusted_definition(&def)?;
        let root = self.resolve_pack_dir(&def.install_target);
        for a in &def.assets {
            scoped_install_path(&root, &a.rel_path)?;
            if let Some(target) = &a.extract_to { scoped_install_path(&root, target)?; }
        }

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
        let mut sibling_installed = std::collections::HashSet::new();
        for other in self.all_definitions() {
            if other.id == def.id || other.install_target != def.install_target {
                continue;
            }
            let other_manifest = dir.join(manifest_filename(&other.id));
            if other_manifest.is_file() {
                sibling_installed.insert(other.id.clone());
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
            if def.id == "ffmpeg-core" && a.extract_to.as_deref() == Some("ffmpeg") {
                let _ = std::fs::remove_dir_all(dir.join("ffmpeg"));
                removed += 1;
            } else if def.id == "whisper-ai-sub" && a.extract_to.as_deref() == Some("whisper") {
                let _ = std::fs::remove_dir_all(dir.join("whisper"));
                removed += 1;
            }
        }
        // Clean extracted runtime directories & normalized model copies owned by each pack.
        let vs_dir = dir.join("vapoursynth");
        let plugins = vs_dir.join("vs-plugins");
        if def.id == "native-mpv-gpu" {
            let mpv_dir = dir.join("mpv");
            if mpv_dir.exists() && std::fs::remove_dir_all(&mpv_dir).is_ok() {
                removed += 1;
            }
        } else if def.id == "ai-sr-rife-dml" {
            for rel in [
                "models/rife_v4.25_lite.onnx",
                "models/animejanai_x2.onnx",
                "models/span_x2_fp16.onnx",
                "models/real_esrgan_x2.onnx",
                "scripts/vsmlrt.py",
                "scripts/rife_60fps.vpy",
                "scripts/sr_l4_span.vpy",
                "scripts/sr_l4_realesrgan.vpy",
                "scripts/sr_l4_animejanai.vpy",
            ] {
                let p = dir.join(rel);
                if p.is_file() && std::fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
            if !sibling_installed.contains("nvidia-tensorrt-pro") {
                if vs_dir.exists() && std::fs::remove_dir_all(&vs_dir).is_ok() {
                    removed += 1;
                }
            } else {
                for sub in ["vsort", "vsov", "models"] {
                    let sd = plugins.join(sub);
                    if sd.exists() {
                        let _ = std::fs::remove_dir_all(&sd);
                        removed += 1;
                    }
                }
                for f in ["vsort.dll", "vsov.dll", "vsncnn.dll"] {
                    let fp = plugins.join(f);
                    if fp.is_file() && std::fs::remove_file(&fp).is_ok() {
                        removed += 1;
                    }
                }
            }
        } else if def.id == "nvidia-tensorrt-pro" {
            for f in ["vstrt.dll", "vstrt_rtx.dll"] {
                let fp = plugins.join(f);
                if fp.is_file() && std::fs::remove_file(&fp).is_ok() {
                    removed += 1;
                }
            }
            for sd in [
                plugins.join("vstrt"),
                plugins.join("vsmlrt-cuda"),
                dir.join("trt_cache"),
            ] {
                if sd.exists() && std::fs::remove_dir_all(&sd).is_ok() {
                    removed += 1;
                }
            }
            if !sibling_installed.contains("ai-sr-rife-dml") && vs_dir.exists() {
                let _ = std::fs::remove_dir_all(&vs_dir);
                removed += 1;
            }
        }
        // Always sweep retired legacy inpaint/staging leftovers so upgrades never leave GBs behind.
        let runtime_dir = dir.join("runtime");
        if runtime_dir.exists() && std::fs::remove_dir_all(&runtime_dir).is_ok() {
            removed += 1;
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let p = e.path();
                if p.is_dir() && name.starts_with(".biro_stage_") {
                    let _ = std::fs::remove_dir_all(&p);
                } else if p.is_file()
                    && matches!(
                        name.as_str(),
                        "manifest.ai-inpaint-pro.sha256"
                            | "manifest.migan-roi-onnx.sha256"
                            | "manifest.lama-roi-onnx.sha256"
                            | "manifest.rife-lite-onnx.sha256"
                            | "manifest.sr-l4-onnx.sha256"
                    )
                {
                    let _ = std::fs::remove_file(&p);
                }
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

        validate_definition_paths(&def)?;
        let mut verified_files = 0usize;
        let mut integrity_verified_files = 0usize;
        let mut unpinned_files = Vec::new();
        let mut missing_files = Vec::new();
        let mut mismatched_files = Vec::new();

        for a in &def.assets {
            let p = scoped_install_path(&dir, &a.rel_path)?;
            if !p.is_file() {
                missing_files.push(a.rel_path.clone());
                continue;
            }
            if let Some(hex_hash) = a.expected_sha256.as_deref().filter(|h| valid_sha256(h)) {
                match verify_pack_sha256(&p, hex_hash) {
                    Ok(true) => { verified_files += 1; integrity_verified_files += 1; }
                    _ => mismatched_files.push(a.rel_path.clone()),
                }
            } else {
                unpinned_files.push(a.rel_path.clone());
                // A locally written manifest only reports integrity against a prior copy,
                // not whether its source was trusted.
                if let Some(local) = expected_map.get(&a.rel_path).filter(|h| valid_sha256(h)) {
                    match verify_pack_sha256(&p, local) {
                        Ok(true) => integrity_verified_files += 1,
                        _ => mismatched_files.push(a.rel_path.clone()),
                    }
                }
            }
        }

        let ok = !def.assets.is_empty() && unpinned_files.is_empty() && missing_files.is_empty() && mismatched_files.is_empty();
        let trust_status = if ok { "trusted_verified" }
            else if !mismatched_files.is_empty() { "invalid" }
            else if !missing_files.is_empty() { "incomplete" }
            else { "legacy_unverified" };
        Ok(PackVerifyReport {
            pack_id: def.id,
            ok,
            verified_files,
            integrity_verified_files,
            trust_status: trust_status.to_string(),
            unpinned_files,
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

    fn protected_asset_paths_for_other_packs(
        &self,
        dir: &Path,
        def: &PackDefinition,
    ) -> std::collections::HashSet<PathBuf> {
        let mut protected = std::collections::HashSet::new();
        for other in self.all_definitions() {
            if other.id == def.id || other.install_target != def.install_target {
                continue;
            }
            let has_manifest = dir.join(manifest_filename(&other.id)).is_file();
            let all_assets_present = !other.assets.is_empty()
                && other.assets.iter().all(|oa| {
                    std::fs::metadata(dir.join(&oa.rel_path))
                        .map(|m| m.is_file() && m.len() >= oa.min_bytes.max(1))
                        .unwrap_or(false)
                });
            if has_manifest || all_assets_present {
                for oa in &other.assets {
                    protected.insert(dir.join(&oa.rel_path));
                }
            }
        }
        protected
    }

    fn cleanup_failed_install(&self, dir: &Path, def: &PackDefinition, newly_written: &[PathBuf]) {
        let protected = self.protected_asset_paths_for_other_packs(dir, def);

        for asset in &def.assets {
            let p = dir.join(&asset.rel_path);
            let part = part_path(&p);
            if part.is_file() {
                let _ = std::fs::remove_file(&part);
            }
            // Remove any split archive fragments (`downloads/*.7z.*`) owned by this pack
            if asset.rel_path.starts_with("downloads/") && asset.rel_path.contains(".7z.") {
                if !protected.contains(&p) && p.is_file() {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }

        for path in newly_written {
            if protected.contains(path) {
                continue;
            }
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
            let part = part_path(path);
            if part.is_file() {
                let _ = std::fs::remove_file(&part);
            }
        }

        let pack_manifest = dir.join(manifest_filename(&def.id));
        if pack_manifest.is_file() {
            let _ = std::fs::remove_file(&pack_manifest);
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
        let protected_paths = self.protected_asset_paths_for_other_packs(&dir, &def);
        let mut newly_written_files: Vec<PathBuf> = Vec::new();
        let mut manifest_lines: Vec<(String, String)> = Vec::new();
        let mut completed_bytes: u64 = 0;
        let files_total = def.assets.len();

        for (idx, asset) in def.assets.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                self.cleanup_failed_install(&dir, &def, &newly_written_files);
                self.set_progress(PackInstallProgress {
                    pack_id: def.id,
                    status: "cancelled".into(),
                    current_file: asset.rel_path.clone(),
                    active_mirror: String::new(),
                    files_done: 0,
                    files_total,
                    downloaded_bytes: 0,
                    total_bytes: def.approx_total_bytes,
                    speed_bps: 0,
                    message: "下载已取消".into(),
                    error: None,
                });
                return;
            }

            let dst = match scoped_install_path(&dir, &asset.rel_path) {
                Ok(path) => path,
                Err(error) => {
                    self.set_progress(PackInstallProgress {
                        pack_id: def.id.clone(), status: "failed".into(),
                        current_file: asset.rel_path.clone(), active_mirror: String::new(),
                        files_done: idx, files_total, downloaded_bytes: completed_bytes,
                        total_bytes: def.approx_total_bytes, speed_bps: 0,
                        message: "资源路径安全检查失败".into(), error: Some(error),
                    });
                    return;
                }
            };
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
                            .unwrap_or(false);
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
                            &cancel,
                        )
                        .await
                    {
                        Ok((sha_hex, bytes_written)) => {
                            asset_hash = Some(sha_hex);
                            asset_size = bytes_written;
                            if !protected_paths.contains(&dst) {
                                newly_written_files.push(dst.clone());
                            }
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
                self.cleanup_failed_install(&dir, &def, &newly_written_files);
                self.set_progress(PackInstallProgress {
                    pack_id: def.id,
                    status: "cancelled".into(),
                    current_file: asset.rel_path.clone(),
                    active_mirror: String::new(),
                    files_done: 0,
                    files_total,
                    downloaded_bytes: 0,
                    total_bytes: def.approx_total_bytes,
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
                            // Stop any active embedded mpv.exe before overwriting mpv / VapourSynth / FFmpeg files
                            // so Windows never refuses with `Can't unlink already-existing object: Permission denied`.
                            if matches!(
                                def.id.as_str(),
                                "native-mpv-gpu"
                                    | "ai-sr-rife-dml"
                                    | "nvidia-tensorrt-pro"
                                    | "rife-lite-onnx"
                                    | "sr-l4-onnx"
                                    | "ffmpeg-core"
                            ) {
                                crate::stop_native_mpv();
                                tokio::time::sleep(Duration::from_millis(180)).await;
                            }
                            self.set_progress(PackInstallProgress {
                                pack_id: def.id.clone(),
                                status: "extracting".into(),
                                current_file: asset.rel_path.clone(),
                                active_mirror: "本地解压部署".into(),
                                files_done: idx,
                                files_total,
                                downloaded_bytes: completed_bytes,
                                total_bytes: def.approx_total_bytes.max(completed_bytes),
                                speed_bps: 0,
                                message: format!("正在解压 {}（已用 0 秒）…", asset.rel_path),
                                error: None,
                            });
                            let dst_clone = dst.clone();
                            let target_clone = target_dir.clone();
                            let mut ex_task = tokio::task::spawn_blocking(move || {
                                extract_archive_to(&dst_clone, &target_clone)
                            });
                            let ex_started = Instant::now();
                            let ex_res = loop {
                                tokio::select! {
                                    res = &mut ex_task => break res,
                                    _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                        let secs = ex_started.elapsed().as_secs();
                                        self.set_progress(PackInstallProgress {
                                            pack_id: def.id.clone(),
                                            status: "extracting".into(),
                                            current_file: asset.rel_path.clone(),
                                            active_mirror: "本地解压部署".into(),
                                            files_done: idx,
                                            files_total,
                                            downloaded_bytes: completed_bytes,
                                            total_bytes: def.approx_total_bytes.max(completed_bytes),
                                            speed_bps: 0,
                                            message: format!("正在解压 {}（已耗时 {secs} 秒）…", asset.rel_path),
                                            error: None,
                                        });
                                    }
                                }
                            };
                            let ex_outcome = ex_res
                                .map_err(|e| format!("解压任务中断: {e}"))
                                .and_then(|inner| inner);
                            if let Err(e) = ex_outcome {
                                self.cleanup_failed_install(&dir, &def, &newly_written_files);
                                self.set_progress(PackInstallProgress {
                                    pack_id: def.id,
                                    status: "failed".into(),
                                    current_file: asset.rel_path.clone(),
                                    active_mirror: String::new(),
                                    files_done: 0,
                                    files_total,
                                    downloaded_bytes: 0,
                                    total_bytes: def.approx_total_bytes,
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
                    self.cleanup_failed_install(&dir, &def, &newly_written_files);
                    self.set_progress(PackInstallProgress {
                        pack_id: def.id,
                        status: "failed".into(),
                        current_file: asset.rel_path.clone(),
                        active_mirror: String::new(),
                        files_done: 0,
                        files_total,
                        downloaded_bytes: 0,
                        total_bytes: def.approx_total_bytes,
                        speed_bps: 0,
                        message: format!("下载 {} 失败，请切换镜像线路或检查网络", asset.rel_path),
                        error: Some(last_err),
                    });
                    return;
                }
            }
        }

        // Assemble and safely extract multi-volume `.7z.001` + `.7z.002` TensorRT runtime archive
        if def.id == "nvidia-tensorrt-pro" {
            crate::stop_native_mpv();
            tokio::time::sleep(Duration::from_millis(180)).await;
            let p1 = dir.join("downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.001");
            let p2 = dir.join("downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.002");
            let target_plugins = dir.join("vapoursynth").join("vs-plugins");
            self.set_progress(PackInstallProgress {
                pack_id: def.id.clone(),
                status: "merging".into(),
                current_file: "vsmlrt-windows-x64-tensorrt.v15.16.7z".into(),
                active_mirror: "合并分卷并部署".into(),
                files_done: files_total,
                files_total,
                downloaded_bytes: completed_bytes,
                total_bytes: def.approx_total_bytes.max(completed_bytes),
                speed_bps: 0,
                message: "正在合并 2.5GB 分卷并解压 TensorRT FP16 引擎（已耗时 0 秒 · 预计约 30–60 秒）…".into(),
                error: None,
            });
            let plugins_clone = target_plugins.clone();
            let mut split_task = tokio::task::spawn_blocking(move || {
                extract_split_7z_to(&[p1, p2], &plugins_clone)
            });
            let split_started = Instant::now();
            let split_res = loop {
                tokio::select! {
                    res = &mut split_task => break res,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {
                        let secs = split_started.elapsed().as_secs();
                        let stage = if secs < 10 { "merging" } else { "extracting" };
                        let label = if secs < 10 { "合并分卷" } else { "解压部署" };
                        let est = 45u64.saturating_sub(secs);
                        let eta_text = if est > 3 {
                            format!("预计剩余约 {est} 秒")
                        } else {
                            "即将完成".to_string()
                        };
                        self.set_progress(PackInstallProgress {
                            pack_id: def.id.clone(),
                            status: stage.into(),
                            current_file: "vsmlrt-windows-x64-tensorrt.v15.16.7z".into(),
                            active_mirror: label.into(),
                            files_done: files_total,
                            files_total,
                            downloaded_bytes: completed_bytes,
                            total_bytes: def.approx_total_bytes.max(completed_bytes),
                            speed_bps: 0,
                            message: format!("正在{label} TensorRT FP16 引擎（已耗时 {secs} 秒 · {eta_text}）…"),
                            error: None,
                        });
                    }
                }
            };
            let split_outcome = split_res
                .map_err(|e| format!("分卷解压任务中断: {e}"))
                .and_then(|inner| inner);
            if let Err(e) = split_outcome {
                self.cleanup_failed_install(&dir, &def, &newly_written_files);
                self.set_progress(PackInstallProgress {
                    pack_id: def.id,
                    status: "failed".into(),
                    current_file: "vsmlrt-windows-x64-tensorrt.v15.16.7z".into(),
                    active_mirror: String::new(),
                    files_done: 0,
                    files_total,
                    downloaded_bytes: 0,
                    total_bytes: def.approx_total_bytes,
                    speed_bps: 0,
                    message: "解压 TensorRT 分卷包失败".into(),
                    error: Some(e),
                });
                return;
            }
            post_extract_normalize(&def.id, &dir, &target_plugins);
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

        if def.id == "native-mpv-gpu" || def.id == "shaders-pro" {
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
                &scripts_dir.join("sr_l4_realesrgan.vpy"),
                &generate_l4_realesrgan_vpy(&dir),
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

        self.capture_completed_runtime(&def, &dir);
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
        cancel: &Arc<AtomicBool>,
    ) -> Result<(String, u64), String> {
        const MAX_RESUME_RETRIES: usize = 4;
        let part = part_path(dst);

        for attempt in 0..=MAX_RESUME_RETRIES {
            if cancel.load(Ordering::SeqCst) {
                return Err("已取消".into());
            }

            let existing_len = tokio::fs::metadata(&part)
                .await
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .unwrap_or(0);

            let mut req = self
                .http
                .get(url)
                .header(reqwest::header::ACCEPT_ENCODING, "identity");
            if existing_len > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    let msg = if e.is_timeout() {
                        "连接/读取超时".to_string()
                    } else {
                        e.to_string()
                    };
                    if attempt < MAX_RESUME_RETRIES
                        && existing_len > 0
                        && !cancel.load(Ordering::SeqCst)
                    {
                        tokio::time::sleep(Duration::from_millis(600 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    return Err(msg);
                }
            };

            let status = resp.status();
            if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && existing_len > 0 {
                let complete = resp
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.rsplit('/').next())
                    .and_then(|n| n.trim().parse::<u64>().ok())
                    .map(|total| total == existing_len)
                    .unwrap_or(false);
                if complete {
                    break;
                }
                let _ = tokio::fs::remove_file(&part).await;
                if attempt < MAX_RESUME_RETRIES {
                    continue;
                }
                return Err("HTTP 416 Range Not Satisfiable".into());
            }

            if !status.is_success() {
                return Err(format!("HTTP {}", status.as_u16()));
            }

            let supports_range = status == reqwest::StatusCode::PARTIAL_CONTENT
                || resp
                    .headers()
                    .get(reqwest::header::ACCEPT_RANGES)
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.to_ascii_lowercase().contains("bytes"))
                    .unwrap_or(false);

            let resp_content_len = resp.content_length();
            let (mut file, mut written, expected_total) =
                if status == reqwest::StatusCode::PARTIAL_CONTENT && existing_len > 0 {
                    let f = tokio::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&part)
                        .await
                        .map_err(|e| format!("无法追加临时文件: {e}"))?;
                    let total = resp_content_len
                        .map(|rem| existing_len + rem)
                        .unwrap_or(asset.approx_bytes.max(existing_len));
                    (f, existing_len, total)
                } else {
                    let f = tokio::fs::File::create(&part)
                        .await
                        .map_err(|e| format!("无法写入临时文件: {e}"))?;
                    let total = resp_content_len.unwrap_or(asset.approx_bytes);
                    (f, 0u64, total)
                };

            let start = Instant::now();
            let mut attempt_bytes: u64 = 0;
            let mut last_report = Instant::now();
            let mut stream = resp.bytes_stream();
            let mut stream_err: Option<String> = None;

            while let Some(chunk_res) = stream.next().await {
                if cancel.load(Ordering::SeqCst) {
                    let _ = file.flush().await;
                    drop(file);
                    return Err("已取消".into());
                }
                let chunk = match chunk_res {
                    Ok(c) => c,
                    Err(e) => {
                        stream_err = Some(format!("流传输中断: {e}"));
                        break;
                    }
                };
                file.write_all(&chunk)
                    .await
                    .map_err(|e| format!("磁盘写入失败: {e}"))?;
                written += chunk.len() as u64;
                attempt_bytes += chunk.len() as u64;

                if last_report.elapsed() >= Duration::from_millis(160) {
                    last_report = Instant::now();
                    let elapsed = start.elapsed().as_secs_f64().max(0.05);
                    let speed_bps = (attempt_bytes as f64 / elapsed) as u64;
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
                            .max(prior_bytes + expected_total.max(written)),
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

            if stream_err.is_none() {
                if let Some(expected_rem) = resp_content_len {
                    if attempt_bytes < expected_rem {
                        stream_err = Some(format!(
                            "流提前结束 ({attempt_bytes}/{expected_rem} bytes)"
                        ));
                    }
                }
            }

            if let Some(err_msg) = stream_err {
                if attempt < MAX_RESUME_RETRIES
                    && !cancel.load(Ordering::SeqCst)
                    && (written > 0 || supports_range)
                {
                    tokio::time::sleep(Duration::from_millis(600 * (attempt as u64 + 1))).await;
                    continue;
                }
                // Keep `.part` on disk across mirror failover so the next mirror can resume via HTTP 206
                return Err(err_msg);
            }

            break;
        }

        let written = tokio::fs::metadata(&part)
            .await
            .map(|m| m.len())
            .map_err(|e| format!("无法读取临时文件信息: {e}"))?;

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

        // Always re-hash `.part` from byte 0 so SHA-256 is 100% exact across Range resumes & mirror failovers
        let part_for_hash = part.clone();
        let sha_hex = tokio::task::spawn_blocking(move || compute_file_sha256(&part_for_hash))
            .await
            .map_err(|e| format!("SHA-256 计算线程失败: {e}"))?
            .map_err(|e| format!("计算 SHA-256 失败: {e}"))?;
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

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 512 || path.contains('\\') || path.contains(':') || path.starts_with('/') {
        return false;
    }
    path.split('/').all(|part| {
        let upper = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        !part.is_empty() && part != "." && part != ".."
            && !part.ends_with(' ') && !part.ends_with('.')
            && !part.chars().any(|c| c.is_control() || matches!(c,'<' | '>' | '"' | '|' | '?' | '*'))
            && !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT")) && upper.as_bytes()[3].is_ascii_digit())
    })
}

fn scoped_install_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if !safe_relative_path(rel) { return Err("非法资源目标路径".into()); }
    let mut path = root.to_path_buf();
    if std::fs::symlink_metadata(&path).ok().is_some_and(|m| unsafe_link(&m)) {
        return Err("资源目录是文件系统链接，禁止部署".into());
    }
    for part in rel.split('/') {
        path.push(part);
        if std::fs::symlink_metadata(&path).ok().is_some_and(|m| unsafe_link(&m)) {
            return Err("资源目标路径包含文件系统链接，禁止部署".into());
        }
    }
    Ok(path)
}

fn validate_definition_paths(def: &PackDefinition) -> Result<(), String> {
    if def.id.is_empty() || def.id.len() > 80 || !def.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("不合法的资源包标识".into());
    }
    if !matches!(def.install_target.as_str(), "enhancer" | "shaders") || def.assets.is_empty() || def.assets.len() > 128 {
        return Err("不合法的资源包安装范围".into());
    }
    let mut paths = std::collections::HashSet::new();
    for asset in &def.assets {
        if !safe_relative_path(&asset.rel_path)
            || !paths.insert(asset.rel_path.to_ascii_lowercase())
            || asset.extract_to.as_ref().is_some_and(|p| !safe_relative_path(p)) {
            return Err(format!("资源目标路径非法或重复: {}", asset.rel_path));
        }
    }
    Ok(())
}

fn validate_trusted_definition(def: &PackDefinition) -> Result<(), String> {
    validate_definition_paths(def)?;
    for asset in &def.assets {
        if !asset.expected_sha256.as_deref().is_some_and(valid_sha256) {
            return Err(format!("资源 {} 缺少独立可信 SHA-256；已阻止新安装/更新，现有文件仅标为未验证", asset.rel_path));
        }
    }
    Ok(())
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
                routes.push((
                    "hk_gh_proxy".into(),
                    "HK GH-Proxy 备用节点".into(),
                    format!("https://hk.gh-proxy.org/{}", asset.source_spec),
                ));
            }
            routes.push((
                "official".into(),
                "官方直连".into(),
                asset.source_spec.clone(),
            ));
            // BtbN/FFmpeg-Builds `latest` tag can intermittently 404 on mirrors during nightly rebuilds;
            // provide gyan.dev official stable Windows release zip as permanent fallback.
            if asset
                .source_spec
                .contains("BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip")
            {
                routes.push((
                    "gyan_ffmpeg".into(),
                    "Gyan.dev 官方 FFmpeg 备用源".into(),
                    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip".into(),
                ));
            }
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

fn clear_readonly_recursive(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
        if meta.is_dir() {
            if let Ok(rd) = std::fs::read_dir(path) {
                for entry in rd.flatten() {
                    clear_readonly_recursive(&entry.path());
                }
            }
        }
    }
}

fn replace_file_safely(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目标子目录失败: {e}"))?;
    }
    clear_readonly_recursive(src);
    if dst.exists() {
        clear_readonly_recursive(dst);
    }

    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..4u8 {
        if dst.exists() {
            let _ = std::fs::remove_file(dst);
        }
        match std::fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(_) => match std::fs::copy(src, dst) {
                Ok(_) => {
                    let _ = std::fs::remove_file(src);
                    return Ok(());
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 3 {
                        std::thread::sleep(Duration::from_millis(120 * (attempt as u64 + 1)));
                    }
                }
            },
        }
    }

    // If destination is still held open by an existing process/scanner but has identical byte size,
    // treat it as already up-to-date rather than aborting extraction of the whole pack.
    if let (Ok(sm), Ok(dm)) = (std::fs::metadata(src), std::fs::metadata(dst)) {
        if sm.is_file() && dm.is_file() && sm.len() == dm.len() && sm.len() > 0 {
            let _ = std::fs::remove_file(src);
            return Ok(());
        }
    }

    Err(format!(
        "写入 {} 失败: {}",
        dst.display(),
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "文件被占用或无权限".into())
    ))
}

fn unsafe_link(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() { return true; }
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return true; } // reparse point
    }
    false
}

fn merge_dir_safely(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst_dir).map_err(|e| format!("创建解压目录失败: {e}"))?;
    let rd = std::fs::read_dir(src_dir).map_err(|e| format!("读取临时解压目录失败: {e}"))?;
    for entry in rd.flatten() {
        let sp = entry.path();
        let dp = dst_dir.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&sp).map_err(|e| e.to_string())?;
        if unsafe_link(&meta) || std::fs::symlink_metadata(&dp).ok().is_some_and(|m| unsafe_link(&m)) {
            return Err("归档包含链接或目标路径是链接，禁止部署".into());
        }
        if sp.is_dir() {
            merge_dir_safely(&sp, &dp)?;
        } else if sp.is_file() {
            replace_file_safely(&sp, &dp)?;
        }
    }
    Ok(())
}

fn validate_archive_listing(names: &str, detail: &str) -> Result<(), String> {
    let mut count = 0usize;
    for raw in names.lines() {
        let mut name = raw.trim_end_matches('/');
        while let Some(relative) = name.strip_prefix("./") { name = relative; }
        if name == "." || name.is_empty() { continue; }
        if !safe_relative_path(name) {
            return Err(format!("归档包含不安全路径: {name}"));
        }
        count += 1;
        if count > 100_000 { return Err("归档条目超过限制".into()); }
    }
    if count == 0 { return Err("归档没有可部署文件".into()); }
    for line in detail.lines().filter(|l| !l.trim().is_empty()) {
        // BSD tar/full listing regular files and directories use '-' and 'd'.
        // Explicitly reject symlink, hardlink, device and named-pipe entries.
        if !matches!(line.as_bytes().first(), Some(b'-' | b'd')) {
            return Err("归档包含非普通文件/目录条目，禁止部署".into());
        }
    }
    Ok(())
}

fn archive_list(archive: &Path, mode: &str) -> Result<String, String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut command = std::process::Command::new("tar");
    command.arg(mode).arg(archive).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|e| format!("无法读取归档清单: {e}"))?;
    let mut out = Vec::new();
    let limit = 16 * 1024 * 1024;
    let read = child.stdout.take().ok_or("归档清单输出不可用")?
        .take(limit + 1).read_to_end(&mut out);
    if read.is_err() || out.len() as u64 > limit {
        let _ = child.kill();
        let _ = child.wait();
        return Err("归档清单读取失败或超过大小限制".into());
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() { return Err("归档清单校验失败".into()); }
    String::from_utf8(out).map_err(|_| "归档清单包含非 UTF-8 路径".into())
}

fn extract_archive_to(archive_path: &Path, target_dir: &Path) -> Result<(), String> {
    let names = archive_list(archive_path, "-tf")?;
    let detail = archive_list(archive_path, "-tvf")?;
    validate_archive_listing(&names, &detail)?;
    if std::fs::symlink_metadata(target_dir).ok().is_some_and(|m| unsafe_link(&m)) {
        return Err("归档目标是文件系统链接，禁止部署".into());
    }
    std::fs::create_dir_all(target_dir).map_err(|e| format!("创建解压目录失败: {e}"))?;

    // Extract into an isolated staging directory first, then clear Windows Read-Only flags and
    // merge into `target_dir`. This eliminates bsdtar `Can't unlink already-existing object: Permission denied`
    // failures when re-downloading or installing packs sharing VapourSynth / mpv / DirectML dirs.
    let stage_parent = target_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(target_dir);
    let stage_name = format!(".biro_stage_{}", uuid::Uuid::new_v4().simple());
    let stage_dir = stage_parent.join(stage_name);
    std::fs::create_dir_all(&stage_dir).map_err(|e| format!("创建临时解压目录失败: {e}"))?;

    let mut cmd = std::process::Command::new("tar");
    cmd.arg("-xf").arg(archive_path).arg("-C").arg(&stage_dir);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output();
    let res = match out {
        Err(e) => Err(format!("调用系统 tar 解压失败: {e}")),
        Ok(o) if !o.status.success() => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            Err(format!("tar 解压返回异常: {}", stderr.trim()))
        }
        Ok(_) => {
            clear_readonly_recursive(&stage_dir);
            merge_dir_safely(&stage_dir, target_dir)
        }
    };

    clear_readonly_recursive(&stage_dir);
    let _ = std::fs::remove_dir_all(&stage_dir);
    res
}

fn extract_split_7z_to(parts: &[PathBuf], target_dir: &Path) -> Result<(), String> {
    if parts.is_empty() {
        return Err("缺少分卷压缩包".into());
    }
    for p in parts {
        if !p.is_file() {
            return Err(format!("分卷文件缺失: {}", p.display()));
        }
    }
    let stage_parent = target_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(target_dir);
    let _ = std::fs::create_dir_all(stage_parent);
    let combined = stage_parent.join(format!(
        ".biro_combined_{}.7z",
        uuid::Uuid::new_v4().simple()
    ));

    let merge_res = (|| -> Result<(), String> {
        let mut out = std::fs::File::create(&combined)
            .map_err(|e| format!("创建临时合并包失败: {e}"))?;
        for part in parts {
            let mut f = std::fs::File::open(part)
                .map_err(|e| format!("打开分卷 {} 失败: {e}", part.display()))?;
            std::io::copy(&mut f, &mut out)
                .map_err(|e| format!("拼接分卷 {} 失败: {e}", part.display()))?;
        }
        Ok(())
    })();

    let res = match merge_res {
        Ok(()) => extract_archive_to(&combined, target_dir),
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&combined);
    res
}

fn post_extract_normalize(pack_id: &str, pack_root: &Path, target_dir: &Path) {
    if pack_id == "ai-inpaint-pro" || pack_id == "lama-roi-onnx" || pack_id == "migan-roi-onnx" {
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
    } else if pack_id == "whisper-ai-sub" {
        // Promote nested whisper-cli.exe & sibling runtime DLLs into enhancer_dir/whisper/
        if let Some(found_cli) = find_file_recursive(target_dir, "whisper-cli.exe", 4)
            .or_else(|| find_file_recursive(target_dir, "main.exe", 4))
        {
            if let Some(parent) = found_cli.parent() {
                if parent != target_dir {
                    if let Ok(rd) = std::fs::read_dir(parent) {
                        for e in rd.flatten() {
                            let p = e.path();
                            if p.is_file() {
                                if let Some(name) = p.file_name() {
                                    copy_if_missing_or_diff_size(&p, &target_dir.join(name));
                                }
                            }
                        }
                    }
                }
            }
        }
    } else if pack_id == "nvidia-tensorrt-pro" {
        // Promote nested `vstrt.dll` + `vstrt/` (trtexec.exe & TRT/CUDA DLLs) into `vapoursynth/vs-plugins/`
        if let Some(found_vstrt) = find_file_recursive(target_dir, "vstrt.dll", 4) {
            copy_if_missing_or_diff_size(&found_vstrt, &target_dir.join("vstrt.dll"));
            if let Some(parent) = found_vstrt.parent() {
                let nested_vstrt_dir = parent.join("vstrt");
                let dst_vstrt_dir = target_dir.join("vstrt");
                if nested_vstrt_dir.is_dir() && nested_vstrt_dir != dst_vstrt_dir {
                    let _ = merge_dir_safely(&nested_vstrt_dir, &dst_vstrt_dir);
                }
            }
        }
        let _ = std::fs::create_dir_all(pack_root.join("trt_cache"));
        normalize_vapoursynth_layout(pack_root);
    } else if pack_id == "ai-sr-rife-dml" || pack_id == "rife-lite-onnx" || pack_id == "sr-l4-onnx"
    {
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
/// - Does not automatically extract cached archives; installs require pinned hashes.
/// - Previously extracted layout only: `vapoursynth/wheel/VapourSynth-70-cp312-cp312-win_amd64.whl` into `vapoursynth/`
/// - Copies `Lib/site-packages/vapoursynth.dll` -> `vapoursynth/vapoursynth.dll`
/// - Preserves existing DLLs, including optional provider `vs-plugins/vsort/onnxruntime_providers_cuda.dll` so `vsort.dll` never logs CUDA error 126
/// - Writes `portable.vs` marker & `python312._pth` and mirrors `scripts/vsmlrt.py` -> `vapoursynth/vsmlrt.py`
/// - Mirrors `rife_v4.25_lite.onnx` & `animejanaiV3-HD-L3.onnx` into `models/` for legacy & status checks
/// - Regenerates bundled `.vpy` scripts (`rife_60fps.vpy`, `sr_l4_span.vpy`, `sr_l4_animejanai.vpy`)
pub fn normalize_vapoursynth_layout(pack_root: &Path) {
    let vs_dir = pack_root.join("vapoursynth");
    if !vs_dir.is_dir() {
        return;
    }
    let _ = std::fs::create_dir_all(&vs_dir);

    // Existing already-extracted files may be normalized for compatibility. Do
    // not automatically unpack cached archives or remove existing runtimes on
    // startup/status queries. Fresh installs must come through the pinned
    // installer; any nested wheel required by the manifest must be an explicitly
    // verified/extracted asset.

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
    //    without deleting existing provider DLLs during a status check.
    let plugins_dir = vs_dir.join("vs-plugins");
    if plugins_dir.is_dir() {
        if !plugins_dir.join("vsort.dll").is_file() {
            if let Some(found) = find_file_recursive(&plugins_dir, "vsort.dll", 3) {
                copy_if_missing_or_diff_size(&found, &plugins_dir.join("vsort.dll"));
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
        } else if pack_models.join("rife_v4.25_lite.onnx").is_file() {
            copy_if_missing_or_diff_size(
                &pack_models.join("rife_v4.25_lite.onnx"),
                &vs_models.join("rife").join("rife_v4.25_lite.onnx"),
            );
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

    // 5. Write bundled .vpy templates (syntax checked independently).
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
        &scripts_dir.join("sr_l4_realesrgan.vpy"),
        &generate_l4_realesrgan_vpy(pack_root),
    );
    write_if_changed(
        &scripts_dir.join("sr_l4_animejanai.vpy"),
        &generate_l4_animejanai_vpy(pack_root),
    );
}

fn generate_rife_60fps_vpy(pack_dir: &Path) -> String {
    let pack_str = pack_dir.to_string_lossy().replace('\\', "/");
    include_str!("vpy/rife_60fps.vpy").replace(
        "__PACK_DIR_JSON__",
        &serde_json::to_string(&pack_str).expect("serialize pack path"),
    )
}

fn generate_l4_sr_vpy(pack_dir: &Path, model_filename: &str, label: &str) -> String {
    let pack_str = pack_dir.to_string_lossy().replace('\\', "/");
    include_str!("vpy/l4_sr.vpy")
        .replace("__LABEL__", label)
        .replace(
            "__MODEL_FILENAME_JSON__",
            &serde_json::to_string(model_filename).expect("serialize model filename"),
        )
        .replace(
            "__PACK_DIR_JSON__",
            &serde_json::to_string(&pack_str).expect("serialize pack path"),
        )
}

fn generate_l4_span_vpy(pack_dir: &Path) -> String {
    generate_l4_sr_vpy(pack_dir, "span_x2_fp16.onnx", "SPAN x2 Real-World")
}

fn generate_l4_realesrgan_vpy(pack_dir: &Path) -> String {
    generate_l4_sr_vpy(
        pack_dir,
        "real_esrgan_x2.onnx",
        "APISR Anime RRDB-GAN x2 (legacy compatibility ID)",
    )
}

fn generate_l4_animejanai_vpy(pack_dir: &Path) -> String {
    generate_l4_sr_vpy(
        pack_dir,
        "animejanai_x2.onnx",
        "2x-AnimeJaNai V3 HD L3",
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

/// 6 Streamlined, High-Impact Modular Pro Packs (zero redundancy, 100% real local engines & models).
pub fn builtin_pack_definitions() -> Vec<PackDefinition> {
    vec![
        PackDefinition {
            id: "native-mpv-gpu".into(),
            name: "原生 GPU-Next 影院内核与旗舰着色器包".into(),
            version: "2026.12-pro".into(),
            category: "核心引擎".into(),
            description: "一体化桌面渲染底座：内含 mpv libplacebo 引擎、AMD FSR 1.0、ArtCNN C4F32 实拍超分与 Anime4K v4 L 动漫超分，并直通 NVIDIA RTX 硬件超分与 HDR。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 2048,
            approx_total_bytes: 34_910_000,
            generate_vpy: false,
            assets: vec![
                PackAssetSpec {
                    rel_path: "downloads/mpv-x86_64.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/zhongfly/mpv-winbuild/releases/download/2026-12-25-af4a2cd749/mpv-x86_64-20261225-git-af4a2cd749.7z".into(),
                    approx_bytes: 34_623_732,
                    min_bytes: 10_000_000,
                    expected_sha256: None,
                    extract_to: Some("mpv".into()),
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Clamp_Highlights.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
                    approx_bytes: 1_300,
                    min_bytes: 400,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Restore_CNN_S.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_S.glsl".into(),
                    approx_bytes: 4_800,
                    min_bytes: 1_500,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Restore_CNN_M.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_M.glsl".into(),
                    approx_bytes: 10_300,
                    min_bytes: 4_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Restore_CNN_L.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_L.glsl".into(),
                    approx_bytes: 22_800,
                    min_bytes: 8_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Upscale_CNN_x2_S.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Upscale/Anime4K_Upscale_CNN_x2_S.glsl".into(),
                    approx_bytes: 5_200,
                    min_bytes: 1_500,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Upscale_CNN_x2_M.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Upscale/Anime4K_Upscale_CNN_x2_M.glsl".into(),
                    approx_bytes: 12_400,
                    min_bytes: 4_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Upscale_CNN_x2_L.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@v4.0.1/glsl/Upscale/Anime4K_Upscale_CNN_x2_L.glsl".into(),
                    approx_bytes: 23_800,
                    min_bytes: 8_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/ArtCNN_C4F16.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@main/GLSL/ArtCNN_C4F16.glsl".into(),
                    approx_bytes: 52_000,
                    min_bytes: 10_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/ArtCNN_C4F32.glsl".into(),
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
            id: "ai-sr-rife-dml".into(),
            name: "AI 旗舰超分与 60 帧补帧包（Real-ESRGAN + SPAN + AnimeJaNai + RIFE）".into(),
            version: "3.0-r70-dml".into(),
            category: "AI 超分补帧".into(),
            description: "A/I/N 全独显通用：一站式挂载 Real-ESRGAN(APISR) x2、SPAN x2、2x-AnimeJaNai V3 HD 与 RIFE v4.25 真 60 帧光流补帧（含 VapourSynth R70 DirectML 运行时）。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 4096,
            approx_total_bytes: 141_942_000,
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
                    rel_path: "models/real_esrgan_x2.onnx".into(),
                    source_kind: AssetSourceKind::HuggingFaceFile,
                    source_spec: "Xenova/2x_APISR_RRDB_GAN_generator-onnx/onnx/model_fp16.onnx".into(),
                    approx_bytes: 9_034_931,
                    min_bytes: 3_000_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "downloads/contrib-models.v15.16.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/contrib-models.v15.16.7z".into(),
                    approx_bytes: 8_733_073,
                    min_bytes: 2_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth/vs-plugins/models".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/rife_v4.25_lite.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/external-models/rife_v4.25_lite.7z".into(),
                    approx_bytes: 20_936_472,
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
                    approx_bytes: 59_149_293,
                    min_bytes: 5_000_000,
                    expected_sha256: None,
                    extract_to: Some("vapoursynth/vs-plugins".into()),
                },
            ],
        },
        PackDefinition {
            id: "nvidia-tensorrt-pro".into(),
            name: "NVIDIA TensorRT FP16 旗舰加速包（N 卡发烧专享 · 约 2.5GB）".into(),
            version: "15.16-trt".into(),
            category: "TensorRT 加速".into(),
            description: "官方 VS-TRT TensorRT 10 + CUDA 引擎：安装后自动将 Real-ESRGAN / SPAN / AnimeJaNai / RIFE 全部切换至 RTX Tensor Core FP16 推理，吞吐暴涨 3–5 倍。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 6144,
            approx_total_bytes: 2_676_014_172,
            generate_vpy: true,
            assets: vec![
                PackAssetSpec {
                    rel_path: "downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.001".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/vsmlrt-windows-x64-tensorrt.v15.16.7z.001".into(),
                    approx_bytes: 2_147_483_647,
                    min_bytes: 500_000_000,
                    expected_sha256: None,
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.002".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/vsmlrt-windows-x64-tensorrt.v15.16.7z.002".into(),
                    approx_bytes: 528_530_525,
                    min_bytes: 100_000_000,
                    expected_sha256: None,
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "ffmpeg-core".into(),
            name: "全能解码与无损转封装包（FFmpeg GPL x64）".into(),
            version: "latest-gpl".into(),
            category: "解码兼容".into(),
            description: "提供独立 FFmpeg 媒体转封装、硬件转码、离线无痕去水印导出与 AI 字幕音轨提取核心，兼容 MKV / HEVC 10bit / 杜比 DDP / DTS。".into(),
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
        PackDefinition {
            id: "whisper-ai-sub".into(),
            name: "Whisper 本地 AI 实时字幕与翻译包（large-v3-turbo）".into(),
            version: "1.8.4-turbo".into(),
            category: "AI 字幕".into(),
            description: "内置官方 whisper.cpp OpenBLAS 加速引擎与 574MB large-v3-turbo-q5_0 多语种模型，生肉英/日/韩影视一键本地生成精准时间轴与中文/双语字幕。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 0,
            approx_total_bytes: 590_686_849,
            generate_vpy: false,
            assets: vec![
                PackAssetSpec {
                    rel_path: "downloads/whisper-blas-bin-x64.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.4/whisper-blas-bin-x64.zip".into(),
                    approx_bytes: 16_645_654,
                    min_bytes: 3_000_000,
                    expected_sha256: None,
                    extract_to: Some("whisper".into()),
                },
                PackAssetSpec {
                    rel_path: "models/ggml-large-v3-turbo-q5_0.bin".into(),
                    source_kind: AssetSourceKind::HuggingFaceFile,
                    source_spec: "ggerganov/whisper.cpp/ggml-large-v3-turbo-q5_0.bin".into(),
                    approx_bytes: 574_041_195,
                    min_bytes: 100_000_000,
                    expected_sha256: None,
                    extract_to: None,
                },
            ],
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

        // FFmpeg pack must include HK mirror & gyan.dev fallback so BtbN nightly 404 never bricks install
        let defs = builtin_pack_definitions();
        let ff_pack = defs.iter().find(|p| p.id == "ffmpeg-core").unwrap();
        let ff_urls = build_candidate_urls(&ff_pack.assets[0], &PackDownloadConfig::default(), &[]);
        assert!(ff_urls.iter().any(|(_, u)| u.contains("hk.gh-proxy.org")));
        assert!(ff_urls.iter().any(|(_, u)| u.contains("gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip")));
    }

    #[test]
    fn safe_merge_overwrites_readonly_existing_files_without_permission_denied() {
        let tmp_dir = std::env::temp_dir().join(format!("biro-merge-ro-{}", uuid::Uuid::new_v4()));
        let stage = tmp_dir.join("stage");
        let target = tmp_dir.join("target");
        std::fs::create_dir_all(stage.join("wheel")).unwrap();
        std::fs::create_dir_all(target.join("wheel")).unwrap();

        let existing = target.join("wheel").join("VapourSynth-70-cp312-cp312-win_amd64.whl");
        std::fs::write(&existing, b"old-readonly-data").unwrap();
        let mut perms = std::fs::metadata(&existing).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&existing, perms).unwrap();

        let incoming = stage.join("wheel").join("VapourSynth-70-cp312-cp312-win_amd64.whl");
        std::fs::write(&incoming, b"new-fresh-wheel-payload").unwrap();

        merge_dir_safely(&stage, &target).expect("must overwrite readonly target without Permission denied");
        assert_eq!(std::fs::read(&existing).unwrap(), b"new-fresh-wheel-payload");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn pack_verify_reads_sha256_manifest_and_detects_tampering() {
        let tmp_dir = std::env::temp_dir().join(format!("biro-pack-test-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PackManager::new(tmp_dir.clone(), None);
        let dir = mgr.resolve_pack_dir("enhancer");
        std::fs::create_dir_all(dir.join("downloads")).unwrap();
        std::fs::create_dir_all(dir.join("models")).unwrap();

        let defs = builtin_pack_definitions();
        assert_eq!(defs.len(), 5, "must expose exactly 5 streamlined core packs");
        assert!(defs.iter().all(|p| p.id != "ai-inpaint-pro"), "ai-inpaint-pro must be retired");
        let whisper_pack = defs.iter().find(|p| p.id == "whisper-ai-sub").unwrap();
        let mut manifest = String::new();
        for a in &whisper_pack.assets {
            let body = vec![b'A'; 256];
            let p = dir.join(&a.rel_path);
            if let Some(par) = p.parent() {
                std::fs::create_dir_all(par).unwrap();
            }
            std::fs::write(&p, &body).unwrap();
            let h = hex::encode(Sha256::digest(&body));
            manifest.push_str(&format!("{h}  {}\n", a.rel_path));
        }
        std::fs::write(dir.join(manifest_filename("whisper-ai-sub")), &manifest).unwrap();

        let ok_rep = mgr.verify_pack("whisper-ai-sub").unwrap();
        assert!(!ok_rep.ok, "local manifest cannot establish provenance: {ok_rep:?}");
        assert_eq!(ok_rep.trust_status, "legacy_unverified");
        assert_eq!(ok_rep.verified_files, 0);
        assert_eq!(ok_rep.integrity_verified_files, whisper_pack.assets.len());

        // Corrupt one file and ensure verification catches it
        let first_path = dir.join(&whisper_pack.assets[0].rel_path);
        std::fs::write(&first_path, b"corrupted").unwrap();
        let bad_rep = mgr.verify_pack("whisper-ai-sub").unwrap();
        assert!(!bad_rep.ok);
        assert_eq!(bad_rep.mismatched_files.len(), 1);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn l4_onnx_pack_definition_and_runtime_helpers_work() {
        let defs = builtin_pack_definitions();
        let l4 = defs.iter().find(|p| p.id == "ai-sr-rife-dml").expect("ai-sr-rife-dml pack");
        assert_eq!(l4.category, "AI 超分补帧");
        assert_eq!(l4.install_target, "enhancer");
        assert_eq!(l4.min_vram_mb, 4096);
        assert!(l4.generate_vpy);
        assert!(l4.assets.iter().any(|a| a.rel_path == "models/span_x2_fp16.onnx"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "models/real_esrgan_x2.onnx"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/contrib-models.v15.16.7z"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/rife_v4.25_lite.7z"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/python-3.12.10-embed-amd64.zip"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/VapourSynth64-Portable-R70.zip"));

        let trt = defs.iter().find(|p| p.id == "nvidia-tensorrt-pro").expect("nvidia-tensorrt-pro pack");
        assert_eq!(trt.assets.len(), 2);
        assert!(trt.assets[0].rel_path.ends_with(".7z.001"));
        assert!(trt.assets[1].rel_path.ends_with(".7z.002"));

        let tmp_dir = std::env::temp_dir().join(format!("biro-l4-pack-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        // Bundled FSR.glsl & cas.glsl must be auto-seeded into shaders_dir
        let fsr_path = mgr.shaders_dir().join("FSR.glsl");
        assert!(fsr_path.is_file(), "FSR.glsl should be seeded on PackManager startup");
        let fsr_body = std::fs::read_to_string(&fsr_path).unwrap();
        assert!(fsr_body.contains("//!SAVE FSR_EASU") && fsr_body.contains("RCAS"));
        let cas_path = mgr.shaders_dir().join("cas.glsl");
        assert!(cas_path.is_file(), "cas.glsl should be seeded on PackManager startup");
        let deblend_path = mgr.shaders_dir().join("alpha_deblend_purify.glsl");
        assert!(deblend_path.is_file(), "alpha_deblend_purify.glsl should be seeded on PackManager startup");

        let enh = mgr.enhancer_dir();
        std::fs::create_dir_all(enh.join("models")).unwrap();
        std::fs::create_dir_all(enh.join("scripts")).unwrap();

        assert!(!mgr.has_vapoursynth_runtime());
        assert!(!mgr.has_tensorrt_runtime());
        assert!(mgr.find_l4_span_model().is_none());
        assert!(mgr.find_l4_realesrgan_model().is_none());
        assert!(mgr.find_l4_span_script().is_none());

        std::fs::write(enh.join("models").join("span_x2_fp16.onnx"), b"fake-onnx").unwrap();
        std::fs::write(enh.join("models").join("real_esrgan_x2.onnx"), b"fake-esrgan").unwrap();
        std::fs::write(enh.join("scripts").join("vsmlrt.py"), b"# vsmlrt").unwrap();

        assert!(mgr.find_l4_span_model().is_none(), "new unknown models not activated");
        mgr.capture_existing_runtime_root(); // legacy bootstrap fixture
        assert!(mgr.find_l4_span_model().is_some());
        assert!(mgr.find_l4_realesrgan_model().is_some());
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

        assert!(!mgr.has_vapoursynth_runtime());

        mgr.normalize_installed_vapoursynth();
        assert!(!mgr.has_vapoursynth_runtime(), "new DLLs not activated during status normalization");
        mgr.capture_existing_runtime_root(); // known legacy installation fixture
        assert!(mgr.has_vapoursynth_runtime());
        assert!(vsort_dir.join("onnxruntime_providers_cuda.dll").exists());
        assert!(vs_dir.join("portable.vs").is_file());
        assert!(vs_dir.join("vsmlrt.py").is_file());
        assert!(enh.join("models").join("rife_v4.25_lite.onnx").is_file());
        assert!(mgr.find_l4_animejanai_model().is_some());
        assert!(mgr.find_l4_span_script().is_some());
        assert!(mgr.find_l4_realesrgan_script().is_some());
        assert!(mgr.find_l4_animejanai_script().is_some());

        let rife_vpy_src = std::fs::read_to_string(mgr.find_rife_script().unwrap()).unwrap();
        assert!(rife_vpy_src.contains("BIRO_VS_BACKEND"));
        assert!(rife_vpy_src.contains("BIRO_GPU_DEVICE_ID"));
        assert!(rife_vpy_src.contains("vsmlrt.Backend.TRT"));
        assert!(rife_vpy_src.contains("core.misc.SCDetect(clip, threshold=0.12)"));
        assert!(rife_vpy_src.contains("video_player=True"));
        assert!(rife_vpy_src.contains("pad_r = (64 - w % 64) % 64"));
        assert!(rife_vpy_src.contains("vs.YUV420P10"));
        assert!(!rife_vpy_src.contains("matrix_in_s='709'"));

        let esrgan_vpy_src = std::fs::read_to_string(mgr.find_l4_realesrgan_script().unwrap()).unwrap();
        assert!(esrgan_vpy_src.contains("real_esrgan_x2.onnx"));
        assert!(esrgan_vpy_src.contains("BIRO_VS_BACKEND"));
        assert!(esrgan_vpy_src.contains("vs.YUV420P10"));
        assert!(!esrgan_vpy_src.contains("matrix_in_s='709'"));

        // TensorRT detection once vstrt.dll + trtexec.exe exist
        std::fs::create_dir_all(vs_dir.join("vs-plugins").join("vstrt")).unwrap();
        std::fs::write(vs_dir.join("vs-plugins").join("vstrt.dll"), b"trt").unwrap();
        std::fs::write(vs_dir.join("vs-plugins").join("vstrt").join("trtexec.exe"), b"exe").unwrap();
        assert!(!mgr.has_tensorrt_runtime(), "unknown new TensorRT runtime is not activated");
        mgr.capture_existing_runtime_root();
        assert!(mgr.has_tensorrt_runtime());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn shared_vapoursynth_assets_survive_sibling_uninstall() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro-shared-pack-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        let enh = mgr.enhancer_dir();
        std::fs::create_dir_all(enh.join("downloads")).unwrap();
        std::fs::create_dir_all(enh.join("models")).unwrap();
        std::fs::create_dir_all(enh.join("vapoursynth/vs-plugins/vstrt")).unwrap();

        let trt1 = enh.join("downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.001");
        let trt2 = enh.join("downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.002");
        let vstrt = enh.join("vapoursynth/vs-plugins/vstrt.dll");
        let cuda_dir = enh.join("vapoursynth/vs-plugins/vsmlrt-cuda");
        let runtime_dir = enh.join("runtime");
        let stage_dir = enh.join(".biro_stage_deadbeef");
        let legacy_manifest = enh.join("manifest.lama-roi-onnx.sha256");
        let span = enh.join("models/span_x2_fp16.onnx");
        std::fs::create_dir_all(&cuda_dir).unwrap();
        std::fs::create_dir_all(&runtime_dir).unwrap();
        std::fs::create_dir_all(&stage_dir).unwrap();
        std::fs::write(cuda_dir.join("nvinfer.dll"), b"trt").unwrap();
        std::fs::write(runtime_dir.join("DirectML.dll"), b"dml").unwrap();
        std::fs::write(&legacy_manifest, b"old").unwrap();
        for p in [&trt1, &trt2, &vstrt, &span] {
            std::fs::write(p, b"payload").unwrap();
        }
        let h = compute_file_sha256(&span).unwrap();
        std::fs::write(enh.join(manifest_filename("ai-sr-rife-dml")), format!("{h}  models/span_x2_fp16.onnx\n")).unwrap();
        std::fs::write(enh.join(manifest_filename("nvidia-tensorrt-pro")), format!("{h}  downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.001\n")).unwrap();

        mgr.uninstall_pack("nvidia-tensorrt-pro").unwrap();
        assert!(!trt1.exists());
        assert!(!vstrt.exists());
        assert!(!cuda_dir.exists(), "vsmlrt-cuda must be removed when uninstalling TensorRT");
        assert!(!runtime_dir.exists(), "retired runtime/ leftover must be swept");
        assert!(!stage_dir.exists(), "stale .biro_stage_* dir must be swept");
        assert!(!legacy_manifest.exists(), "retired legacy manifest must be removed");
        assert!(span.exists(), "ai-sr-rife-dml model must survive TensorRT uninstall");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn ffmpeg_pack_whisper_pack_and_dynamic_data_dir_work() {
        let defs = builtin_pack_definitions();
        assert!(defs.iter().all(|p| p.id != "ai-inpaint-pro"));
        let ff = defs.iter().find(|p| p.id == "ffmpeg-core").expect("ffmpeg-core pack");
        assert_eq!(ff.version, "latest-gpl");

        let dir_a = std::env::temp_dir().join(format!("biro-migan-a-{}", uuid::Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("biro-migan-b-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(dir_a.clone(), None);
        assert_eq!(mgr.data_dir(), dir_a);
        mgr.set_data_dir(dir_b.clone());
        assert_eq!(mgr.data_dir(), dir_b);
        let enh_b = mgr.enhancer_dir();

        std::fs::create_dir_all(enh_b.join("models")).unwrap();
        std::fs::write(enh_b.join("models/migan_512.onnx"), b"m512").unwrap();
        assert_eq!(mgr.find_migan_model(), Some(enh_b.join("models/migan_512.onnx")));

        let nested_bin = enh_b.join("ffmpeg/ffmpeg-master-latest-win64-gpl/bin");
        std::fs::create_dir_all(&nested_bin).unwrap();
        std::fs::write(nested_bin.join("ffmpeg.exe"), b"ff").unwrap();
        std::fs::write(nested_bin.join("ffprobe.exe"), b"fp").unwrap();
        post_extract_normalize("ffmpeg-core", &enh_b, &enh_b.join("ffmpeg"));
        assert_eq!(mgr.find_ffmpeg_exe(), None, "new unknown executable is not activated");
        // Simulate a subsequent legacy startup with files already present.
        let mgr = PackManager::new(dir_b.clone(), None);
        assert_eq!(mgr.find_ffmpeg_exe(), Some(enh_b.join("ffmpeg/ffmpeg.exe")));
        std::fs::write(enh_b.join("ffmpeg/ffmpeg.exe"), b"changed executable").unwrap();
        assert_ne!(mgr.find_ffmpeg_exe(), Some(enh_b.join("ffmpeg/ffmpeg.exe")));

        // Whisper CLI + model discovery
        let nested_w = enh_b.join("whisper/Release");
        std::fs::create_dir_all(&nested_w).unwrap();
        std::fs::write(nested_w.join("whisper-cli.exe"), b"wcli").unwrap();
        std::fs::write(enh_b.join("models/ggml-large-v3-turbo-q5_0.bin"), b"wmodel").unwrap();
        post_extract_normalize("whisper-ai-sub", &enh_b, &enh_b.join("whisper"));
        assert_eq!(mgr.find_whisper_cli(), None);
        let mgr = PackManager::new(dir_b.clone(), None);
        assert_eq!(mgr.find_whisper_cli(), Some(enh_b.join("whisper/whisper-cli.exe")));
        assert_eq!(mgr.find_whisper_model(), Some(enh_b.join("models/ggml-large-v3-turbo-q5_0.bin")));

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn legacy_pack_id_aliases_resolve_cleanly() {
        let tmp_dir = std::env::temp_dir().join(format!("biro-alias-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        assert_eq!(mgr.find_definition("shaders-pro").unwrap().id, "native-mpv-gpu");
        assert_eq!(mgr.find_definition("rife-lite-onnx").unwrap().id, "ai-sr-rife-dml");
        assert_eq!(mgr.find_definition("sr-l4-onnx").unwrap().id, "ai-sr-rife-dml");
        assert!(mgr.find_definition("ai-inpaint-pro").is_none());
        assert!(mgr.find_definition("migan-roi-onnx").is_none());
        assert!(mgr.find_definition("lama-roi-onnx").is_none());
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn failed_install_cleans_part_and_partial_assets_without_touching_shared_files() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "biro-failed-cleanup-test-{}",
            uuid::Uuid::new_v4()
        ));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        let enh = mgr.enhancer_dir();
        std::fs::create_dir_all(enh.join("downloads")).unwrap();
        std::fs::create_dir_all(enh.join("models")).unwrap();

        // Mark `ai-sr-rife-dml` as already installed with a shared VapourSynth file
        let shared_vs = enh.join("downloads/VapourSynth64-Portable-R70.zip");
        let shared_span = enh.join("models/span_x2_fp16.onnx");
        std::fs::write(&shared_vs, b"shared-vs-zip").unwrap();
        std::fs::write(&shared_span, b"shared-span-model").unwrap();
        let h = compute_file_sha256(&shared_vs).unwrap();
        std::fs::write(
            enh.join(manifest_filename("ai-sr-rife-dml")),
            format!("{h}  downloads/VapourSynth64-Portable-R70.zip\n"),
        )
        .unwrap();

        // Simulate a failed `nvidia-tensorrt-pro` install leaving split archives, `.part` files,
        // and a partial newly written file (plus accidentally listing a shared file in newly_written)
        let trt_def = mgr
            .find_definition("nvidia-tensorrt-pro")
            .expect("nvidia-tensorrt-pro def");
        let trt1 = enh.join("downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.001");
        let trt2 = enh.join("downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.002");
        let trt2_part = part_path(&trt2);
        std::fs::write(&trt1, b"part1-data").unwrap();
        std::fs::write(&trt2_part, b"partial-part2-data").unwrap();

        let newly_written = vec![trt1.clone(), shared_vs.clone()];
        mgr.cleanup_failed_install(&enh, &trt_def, &newly_written);

        assert!(!trt1.exists(), "split archive 001 must be removed on failed install");
        assert!(!trt2_part.exists(), ".part file must be removed on failed install");
        assert!(
            shared_vs.exists(),
            "shared asset owned by another installed pack must remain intact"
        );
        assert!(
            shared_span.exists(),
            "unrelated installed pack model must remain intact"
        );

        // Also test a failed multi-asset pack (`whisper-ai-sub`) leaving 1 completed file + 1 `.part`
        let whisper_def = mgr
            .find_definition("whisper-ai-sub")
            .expect("whisper-ai-sub def");
        let w_cli_zip = enh.join(&whisper_def.assets[0].rel_path);
        let w_model_part = part_path(&enh.join(&whisper_def.assets[1].rel_path));
        if let Some(p) = w_cli_zip.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        if let Some(p) = w_model_part.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(&w_cli_zip, b"whisper-cli-zip").unwrap();
        std::fs::write(&w_model_part, b"whisper-model-partial").unwrap();

        mgr.cleanup_failed_install(&enh, &whisper_def, &[w_cli_zip.clone()]);
        assert!(
            !w_cli_zip.exists(),
            "partial newly written file must be removed so pack resets to 0/N"
        );
        assert!(
            !w_model_part.exists(),
            "whisper .part file must be removed on failed install"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}


#[cfg(test)]
mod trust_gate_tests {
    use super::*;
    #[test]
    fn paths_reject_traversal_and_windows_special_names() {
        for path in ["../file", "/absolute", "C:/file", "a/../b", "a\\b", "a//b", "COM1.bin", "x/a.", "a:x"] {
            assert!(!safe_relative_path(path), "accepted {path}");
        }
        assert!(safe_relative_path("downloads/verified.7z"));
        assert!(!valid_sha256(&"x".repeat(64)));
        assert!(valid_sha256(&"a".repeat(64)));
    }
    #[test]
    fn archive_listing_rejects_traversal_and_links() {
        assert!(validate_archive_listing("./dir/\n./dir/test.bin\n", "drwxr-xr-x root dir\n-rw-r--r-- root test.bin\n").is_ok());
        assert!(validate_archive_listing("../escape\n", "-rw-r--r-- root escape\n").is_err());
        assert!(validate_archive_listing("safe/path\n", "lrwxrwxrwx root safe/path -> ../escape\n").is_err());
        assert!(validate_archive_listing("safe/path\n", "hrw-r--r-- root safe/path\n").is_err());
    }

    #[test]
    fn builtin_without_independent_digest_is_not_installable() {
        let mut def = builtin_pack_definitions().remove(0);
        assert!(validate_trusted_definition(&def).is_err());
        for asset in &mut def.assets { asset.expected_sha256 = Some("a".repeat(64)); }
        assert!(validate_trusted_definition(&def).is_ok());
        def.assets[0].rel_path = "../escape.exe".into();
        assert!(validate_trusted_definition(&def).is_err());
    }
}
