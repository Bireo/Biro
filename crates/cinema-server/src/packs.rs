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
use crate::pack_runtime_trust::RuntimeSeal;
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
// Build-owned derived GLSL, not publisher archive hashes. Restrict canonical LF
// only for these source-controlled, independently pinned local artifacts.
const NATIVE_DERIVED_SHADER_REVISION: &str = "embedded-glsl-biro-fsr-cas-linear-anime-composite-20261228-r2";
const BUNDLED_ANIME_COMPOSITE_S: &str=include_str!("../../../assets/shaders/Biro_Anime4K_S_Guarded.glsl");
const NATIVE_ANIME_COMPOSITE_S_SHA: &str="c9caf5a06475d6ee8e506f881cefed5f02aac97edb9522ec75b32df9fe455b4b";
const BUNDLED_ANIME_COMPOSITE_M: &str=include_str!("../../../assets/shaders/Biro_Anime4K_M_Guarded.glsl");
const NATIVE_ANIME_COMPOSITE_M_SHA: &str="6fec4437240c7e773866d5d99aec95660dc3523cdc2b7cae255d81205f78182b";
const BUNDLED_ANIME_COMPOSITE_L: &str=include_str!("../../../assets/shaders/Biro_Anime4K_L_Guarded.glsl");
const NATIVE_ANIME_COMPOSITE_L_SHA: &str="a966e7ca1afbbca9ea7eb7e488a40bfc153aa4e1382f1e806eac2e384db3bc17";
const NATIVE_ANIME_COMPOSITE_LICENSE_ROOT: &str="licenses/biro-anime-composite-20261228-r2";
const ANIME_COMPOSITE_LICENSE: &str=include_str!("../../../assets/shaders/licenses/biro-anime-composite-20261228-r2/LICENSE-BIRO-ANIME-ENVELOPE-MIT.txt");
const ANIME_COMPOSITE_MANIFEST: &str=include_str!("../../../assets/shaders/licenses/biro-anime-composite-20261228-r2/manifest.json");
const ANIME_COMPOSITE_PROVENANCE: &str=include_str!("../../../assets/shaders/licenses/biro-anime-composite-20261228-r2/PROVENANCE.md");
const BUNDLED_ANIME_SOURCE: &str=include_str!("../../../assets/shaders/Biro_Anime_Source.glsl");
const BUNDLED_ANIME_ENVELOPE: &str=include_str!("../../../assets/shaders/Biro_Anime_Envelope.glsl");
const NATIVE_ANIME_SOURCE_SHA: &str="ee11ec9058518f008e7a2b863903ff826a58938ec90036070f7ff2bf2a52e816";
const NATIVE_ANIME_ENVELOPE_SHA: &str="cecbaac7c205d91bc5f3d2bb8e7d0a55c2249efb910334f464d24d57af01944c";
const NATIVE_ANIME_LICENSE_ROOT: &str="licenses/biro-anime-source-envelope-20261228-r1";
const ANIME_BIRO_LICENSE: &str=include_str!("../../../assets/shaders/licenses/biro-anime-source-envelope-20261228-r1/LICENSE-BIRO-ANIME-ENVELOPE-MIT.txt");
const ANIME_BIRO_PROVENANCE: &str=include_str!("../../../assets/shaders/licenses/biro-anime-source-envelope-20261228-r1/PROVENANCE.md");
const ANIME_BIRO_MANIFEST: &str=include_str!("../../../assets/shaders/licenses/biro-anime-source-envelope-20261228-r1/manifest.json");
const NATIVE_FSR_DERIVED_SHA: &str = "8b6f54e43ed35ffc16c1aa9c0c959e37e126355e184724525cb028f85485303a";
const NATIVE_CAS_DERIVED_SHA: &str = "48dd19b4403b6c3718723e720a0839253b06433856d37519235918e6aa3f6343";
const NATIVE_CAS_LICENSE_ROOT: &str="licenses/biro-cas-linear-envelope-20261228-r2";
const CAS_R2_LICENSE: &str=include_str!("../../../assets/shaders/licenses/biro-cas-linear-envelope-20261228-r2/CAS-AMD-MIT-LICENSE.txt");
const CAS_R2_PROVENANCE: &str=include_str!("../../../assets/shaders/licenses/biro-cas-linear-envelope-20261228-r2/PROVENANCE.md");
const CAS_R2_MANIFEST: &str=include_str!("../../../assets/shaders/licenses/biro-cas-linear-envelope-20261228-r2/manifest.json");
const NATIVE_DERIVED_LICENSE_ROOT: &str = "licenses/biro-native-fsr-cas-20261228-r1";
const FSR_AMD_LICENSE: &str=include_str!("../../../assets/shaders/licenses/biro-native-fsr-cas-20261228-r1/FSR-AMD-MIT-LICENSE.txt");
const CAS_AMD_LICENSE: &str=include_str!("../../../assets/shaders/licenses/biro-native-fsr-cas-20261228-r1/CAS-AMD-MIT-LICENSE.txt");
const DERIVED_PROVENANCE: &str=include_str!("../../../assets/shaders/licenses/biro-native-fsr-cas-20261228-r1/PROVENANCE.md");
const DERIVED_MANIFEST: &str=include_str!("../../../assets/shaders/licenses/biro-native-fsr-cas-20261228-r1/manifest.json");
const DERIVED_UPSTREAM_NOTICES: &str=include_str!("../../../assets/shaders/licenses/biro-native-fsr-cas-20261228-r1/upstream-license-manifest.json");
const BUNDLED_LETTERBOX_GLSL: &str = include_str!("../../../assets/shaders/letterbox_purify.glsl");
const BUNDLED_ALPHA_DEBLEND_GLSL: &str =
    include_str!("../../../assets/shaders/alpha_deblend_purify.glsl");
const BUNDLED_PURIFY_ERASE_GLSL: &str =
    include_str!("../../../assets/shaders/purify_erase.glsl");
const BUNDLED_HDR_BOOST_GLSL: &str =
    include_str!("../../../assets/shaders/biro_hdr_boost.glsl");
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
    /// This session has a receipt derived from a clean verified extraction; execution rechecks contents.
    #[serde(default)]
    pub runtime_verified: bool,
    pub progress: Option<PackInstallProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackVerifyReport {
    pub pack_id: String,
    pub ok: bool,
    pub verified_files: usize,
    pub integrity_verified_files: usize,
    #[serde(default)]
    pub runtime_verified: bool,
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

#[derive(Clone)]
pub struct PackManager {
    data_dir: Arc<RwLock<PathBuf>>,
    http: Client,
    config: Arc<RwLock<PackDownloadConfig>>,
    progress: Arc<RwLock<HashMap<String, PackInstallProgress>>>,
    cancels: Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>,
    cancel_notifiers: Arc<RwLock<HashMap<String, Arc<tokio::sync::Notify>>>>,
    last_probes: Arc<RwLock<Vec<MirrorProbeResult>>>,
    remote_packs: Arc<RwLock<Vec<PackDefinition>>>,
    // Ephemeral receipts only; editable manifests and startup legacy files
    // never create authority. Every executable lookup revalidates its scope.
    verified_runtime: Arc<RwLock<HashMap<String, RuntimeSeal>>>,
    install_gate: Arc<tokio::sync::Semaphore>,
}

#[derive(Default, Debug)]
pub struct DmlLaunchPaths{
    pub runtime:Option<PathBuf>,
    pub art:Option<PathBuf>,
    pub apisr:Option<PathBuf>,
    pub heavy:Option<PathBuf>,
    pub lite:Option<PathBuf>,
    pub span:Option<PathBuf>,
}

impl PackManager {
    pub fn new(data_dir: PathBuf, initial_config: Option<PackDownloadConfig>) -> Self {
        let http = Client::builder()
            .user_agent(PACK_UA)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(25))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(16)
            .redirect(reqwest::redirect::Policy::custom(|attempt|{
                let u=attempt.url();
                if attempt.previous().len()>=8||u.scheme()!="https"||!u.host_str().is_some_and(allowed_download_host)
                    ||!u.username().is_empty()||u.password().is_some(){attempt.error("非可信 HTTPS 发布重定向")}else{attempt.follow()}
            }))
            .build()
            .expect("pack http client");
        let mgr = Self {
            data_dir: Arc::new(RwLock::new(data_dir)),
            http,
            config: Arc::new(RwLock::new(initial_config.unwrap_or_default())),
            progress: Arc::new(RwLock::new(HashMap::new())),
            cancels: Arc::new(RwLock::new(HashMap::new())),
            cancel_notifiers: Arc::new(RwLock::new(HashMap::new())),
            last_probes: Arc::new(RwLock::new(default_mirror_stubs())),
            remote_packs: Arc::new(RwLock::new(Vec::new())),
            verified_runtime: Arc::new(RwLock::new(HashMap::new())),
            install_gate: Arc::new(tokio::sync::Semaphore::new(4)),
        };
        mgr.ensure_bundled_shaders();
        if tokio::runtime::Handle::try_current().is_ok(){mgr.schedule_cached_restore();}
        mgr
    }

    fn clear_runtime_trust(&self) {
        if let Ok(mut map)=self.verified_runtime.write(){map.clear();}
    }

    fn verified_runtime_base(&self)->PathBuf{
        self.enhancer_dir().join(".biro_verified_runtime_v2")
    }

    fn definition_identity(def:&PackDefinition)->String{
        let canonical = serde_json::json!({
            "id": def.id,
            "version": def.version,
            "install_target": def.install_target,
            "generate_vpy": def.generate_vpy,
            "assets": def.assets.iter().map(|a| serde_json::json!({
                "rel_path": a.rel_path,
                "source_kind": a.source_kind,
                "source_spec": a.source_spec,
                "expected_sha256": a.expected_sha256,
                "extract_to": a.extract_to,
            })).collect::<Vec<_>>(),
        });
        let bytes=serde_json::to_vec(&canonical).unwrap_or_default();
        format!("{:x}",Sha256::digest(bytes))
    }

    fn clean_generation(&self,label:&str)->Result<PathBuf,String>{
        let root=self.verified_runtime_base();
        if !root.is_absolute(){return Err("可信运行时必须使用明确绝对路径".into());}
        // Never traverse a junction/symlink or create under a non-directory.
        for parent in root.ancestors().collect::<Vec<_>>().into_iter().rev(){
            if parent.as_os_str().is_empty(){continue;}
            match std::fs::symlink_metadata(parent){
                Ok(m) if m.is_dir()&&!unsafe_link(&m)=>{},
                Ok(_)=>return Err("可信运行时根路径包含链接或非法目录".into()),
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>std::fs::create_dir(parent).map_err(|e|e.to_string())?,
                Err(e)=>return Err(e.to_string()),
            }
        }
        let next=root.join(format!("{}-{}",label,uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&next).map_err(|e|e.to_string())?;
        Ok(next)
    }

    fn active_seal(&self,id:&str)->Option<RuntimeSeal>{
        let seal=self.verified_runtime.read().ok()?.get(id).cloned()?;
        if seal.root().parent()!=Some(self.verified_runtime_base().as_path()){return None;}
        if id!="__bundled_shaders"{
            let def=self.find_definition(id)?;
            if validate_trusted_definition(&def).is_err()||seal.source_id()!=Self::definition_identity(&def){return None;}
        }
        Some(seal)
    }

    fn verified_runtime_hint(&self,id:&str)->bool{self.active_seal(id).is_some()}

    fn candidate_asset_roots(&self,def:&PackDefinition)->Vec<PathBuf>{
        let mut list=vec![self.resolve_pack_dir(&def.install_target)];
        if let Some(seal)=self.active_seal(&def.id){list.insert(0,seal.root().to_path_buf());}
        let base=self.verified_runtime_base();
        if std::fs::symlink_metadata(&base).ok().is_some_and(|m|m.is_dir()&&!unsafe_link(&m)){
            if let Ok(rd)=std::fs::read_dir(&base){
                let prefix=format!("{}-",def.id);
                for entry in rd.flatten().take(256){
                    let path=entry.path();
                    if entry.file_name().to_string_lossy().starts_with(&prefix)
                        && std::fs::symlink_metadata(&path).ok().is_some_and(|m|m.is_dir()&&!unsafe_link(&m))
                        && !list.contains(&path){list.push(path);}
                }
            }
        }
        list
    }

    fn display_asset_root(&self,def:&PackDefinition)->PathBuf{
        if let Some(seal)=self.active_seal(&def.id){return seal.root().to_path_buf();}
        self.candidate_asset_roots(def).into_iter().max_by_key(|root|{
            def.assets.iter().filter(|a|scoped_install_path(root,&a.rel_path).ok()
                .and_then(|p|std::fs::symlink_metadata(p).ok())
                .is_some_and(|m|m.is_file()&&!unsafe_link(&m)&&m.len()>=a.min_bytes.max(1))).count()
        }).unwrap_or_else(||self.resolve_pack_dir(&def.install_target))
    }

    fn copy_verified_source(&self,def:&PackDefinition,asset:&PackAssetSpec,dst:&Path,cancel:&AtomicBool)->Option<(String,u64)>{
        use std::io::{Read, Write};
        let expected=asset.expected_sha256.as_deref().filter(|h|valid_sha256(h))?;
        for root in self.candidate_asset_roots(def){
            if cancel.load(Ordering::Relaxed) { return None; }
            let Ok(src)=crate::pack_runtime_trust::checked_path(&root,Path::new(&asset.rel_path))else{continue;};
            if src==dst||!src.is_file(){continue;}
            let Ok(src_meta)=std::fs::symlink_metadata(&src)else{continue;};
            if !src_meta.is_file()||unsafe_link(&src_meta)||src_meta.len()<asset.min_bytes.max(1){continue;}
            // Single-pass stream copy + SHA-256 verification on the exact written bytes
            // with per-chunk cancellation (3x faster than double-hashing 200MB-2.5GB files).
            let Ok(mut reader)=std::fs::File::open(&src)else{continue;};
            let _=std::fs::remove_file(dst);
            let Ok(mut writer)=std::fs::File::create(dst)else{continue;};
            let mut hasher=Sha256::new();
            let mut buf=[0u8; 262_144];
            let mut total:u64=0;
            let mut ok=true;
            loop {
                if cancel.load(Ordering::Relaxed) { ok=false; break; }
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if writer.write_all(&buf[..n]).is_err() { ok=false; break; }
                        hasher.update(&buf[..n]);
                        total += n as u64;
                    }
                    Err(_) => { ok=false; break; }
                }
            }
            if ok {
                let _=writer.flush();
                drop(writer);
                let digest=hex::encode(hasher.finalize());
                if digest.eq_ignore_ascii_case(expected.trim()) && total >= asset.min_bytes.max(1) {
                    return Some((expected.to_ascii_lowercase(), total));
                }
            } else {
                drop(writer);
            }
            let _=std::fs::remove_file(dst);
            if cancel.load(Ordering::Relaxed) { return None; }
        }
        None
    }

    fn automatic_restore_supported(id:&str)->bool{
        matches!(id,"native-mpv-gpu"|"ai-sr-rife-dml"|"nvidia-tensorrt-pro"|"ffmpeg-core"|"whisper-ai-sub")
    }
    fn restore_intent_path(&self,id:&str)->PathBuf{
        self.verified_runtime_base().join(format!("active-{id}.json"))
    }
    fn write_restore_intent(&self,def:&PackDefinition,root:&Path)->Result<(),String>{
        if !Self::automatic_restore_supported(&def.id){return Ok(());}
        let base=self.verified_runtime_base();let path=self.restore_intent_path(&def.id);
        if root.parent()!=Some(base.as_path()){return Err("历史运行目录范围不符".into());}
        let generation=root.file_name().and_then(|x|x.to_str()).ok_or("历史代际名称无效")?;
        let body=serde_json::to_vec(&serde_json::json!({"version":1,"source_id":Self::definition_identity(def),"generation":generation}))
            .map_err(|e|e.to_string())?;
        if let Ok(m)=std::fs::symlink_metadata(&path){
            if !m.is_file()||unsafe_link(&m){return Err("本地启用意图文件不安全".into());}
        }
        let temp=base.join(format!(".intent-{}.tmp",uuid::Uuid::new_v4().simple()));
        use std::io::Write;
        let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&temp).map_err(|e|e.to_string())?;
        if file.write_all(&body).and_then(|()|file.sync_all()).is_err(){
            let _=std::fs::remove_file(&temp);return Err("写入启用意图失败".into());
        }
        drop(file);
        if path.exists(){std::fs::remove_file(&path).map_err(|e|e.to_string())?;}
        std::fs::rename(&temp,&path).map_err(|e|e.to_string())?;
        Ok(())
    }
    fn read_restore_intent(&self,def:&PackDefinition)->Option<PathBuf>{
        if !Self::automatic_restore_supported(&def.id){return None;}
        let path=self.restore_intent_path(&def.id);
        let prefix = format!("{}-", def.id);
        if let Ok(m)=std::fs::symlink_metadata(&path) {
            if m.is_file() && !unsafe_link(&m) && m.len()<=4096 {
                if let Ok(raw)=std::fs::read(&path) {
                    if let Ok(value)=serde_json::from_slice::<serde_json::Value>(&raw) {
                        if value["version"].as_u64()==Some(1) {
                            if let Some(generation)=value["generation"].as_str() {
                                if let Some(suffix)=generation.strip_prefix(&prefix) {
                                    if suffix.len()==32 && suffix.bytes().all(|b|b.is_ascii_hexdigit()) {
                                        let root=self.verified_runtime_base().join(generation);
                                        if let Ok(dm)=std::fs::symlink_metadata(&root) {
                                            if dm.is_dir() && !unsafe_link(&dm) {
                                                return Some(root);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // Fallback: if an already-verified generation exists on disk (e.g. nvidia-tensorrt-pro
        // installed before auto-restore intent was enabled), discover the newest complete directory.
        let base = self.verified_runtime_base();
        let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&base) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(suffix) = name.strip_prefix(&prefix) else { continue; };
                if suffix.len() != 32 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) { continue; }
                let root = entry.path();
                let Ok(dm) = std::fs::symlink_metadata(&root) else { continue; };
                if !dm.is_dir() || unsafe_link(&dm) || !root.join("manifest.sha256").is_file() { continue; }
                let mtime = dm.modified().unwrap_or(std::time::UNIX_EPOCH);
                candidates.push((mtime, root));
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        candidates.into_iter().next().map(|(_, p)| p)
    }
    fn schedule_cached_restore(&self){
        for def in builtin_pack_definitions(){
            if validate_trusted_definition(&def).is_err(){continue;}
            if let Some(old)=self.read_restore_intent(&def){
                // For the 2.5 GB TensorRT pack, verify the already-extracted generation in-place
                // (full publisher SHA-256 pin check + extracted manifest.sha256 digest check + tree proof)
                // under install_gate and cancellation control instead of re-decompressing 2.5 GB of 7z
                // on every single app startup.
                if def.id == "nvidia-tensorrt-pro"
                    && old.join("vapoursynth/vs-plugins/vstrt.dll").is_file()
                    && old.join("vapoursynth/vs-plugins/vsmlrt-cuda/trtexec.exe").is_file()
                    && old.join("manifest.sha256").is_file()
                {
                    let mgr = self.clone();
                    let def_clone = def.clone();
                    let old_clone = old.clone();
                    let total_bytes: u64 = def.assets.iter().map(|a| a.min_bytes).sum();
                    let files_total = def.assets.len();
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    let cancel_notify = Arc::new(tokio::sync::Notify::new());
                    if let Ok(mut c) = mgr.cancels.write() {
                        c.insert(def.id.clone(), cancel_flag.clone());
                    }
                    if let Ok(mut cn) = mgr.cancel_notifiers.write() {
                        cn.insert(def.id.clone(), cancel_notify.clone());
                    }
                    mgr.set_progress(PackInstallProgress {
                        pack_id: def.id.clone(),
                        status: "verifying".into(),
                        current_file: String::new(),
                        active_mirror: "本地已核验目录".into(),
                        files_done: files_total,
                        files_total,
                        downloaded_bytes: total_bytes,
                        total_bytes,
                        speed_bps: 0,
                        message: "正在复核 TensorRT 运行目录完整性…".into(),
                        error: None,
                    });
                    tokio::spawn(async move {
                        let _permit = match mgr.install_gate.clone().acquire_owned().await {
                            Ok(p) => p,
                            Err(_) => return,
                        };
                        if cancel_flag.load(Ordering::SeqCst) {
                            return;
                        }
                        let id_for_log = def_clone.id.clone();
                        let title_for_msg = def_clone.name.clone();
                        let def_for_task = def_clone.clone();
                        let mgr_for_task = mgr.clone();
                        let old_for_fallback = old_clone.clone();
                        let cancel_for_task = cancel_flag.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            if cancel_for_task.load(Ordering::SeqCst) {
                                return Err("已取消".into());
                            }
                            let id = Self::definition_identity(&def_for_task);
                            let mut pins: Vec<(PathBuf, String)> = def_for_task.assets.iter()
                                .map(|a| (PathBuf::from(&a.rel_path), a.expected_sha256.clone().unwrap_or_default()))
                                .collect();
                            // Also require every extracted binary recorded in manifest.sha256 to match exact SHA-256.
                            let manifest_text = std::fs::read_to_string(old_clone.join("manifest.sha256"))
                                .map_err(|e| format!("读取 TensorRT 清单失败: {e}"))?;
                            let mut has_vstrt_pin = false;
                            let mut has_trtexec_pin = false;
                            for line in manifest_text.lines() {
                                let trimmed = line.trim();
                                if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
                                let mut parts = trimmed.splitn(2, "  ");
                                let Some(hash) = parts.next().map(str::trim).filter(|h| valid_sha256(h)) else {
                                    return Err("TensorRT 清单摘要格式无效".into());
                                };
                                let Some(rel) = parts.next().map(str::trim).filter(|r| !r.is_empty()) else {
                                    return Err("TensorRT 清单路径格式无效".into());
                                };
                                let rel_norm = rel.replace('\\', "/");
                                if rel_norm.ends_with("vapoursynth/vs-plugins/vstrt.dll") { has_vstrt_pin = true; }
                                if rel_norm.ends_with("vapoursynth/vs-plugins/vsmlrt-cuda/trtexec.exe") { has_trtexec_pin = true; }
                                pins.push((PathBuf::from(rel_norm), hash.to_ascii_lowercase()));
                            }
                            if !has_vstrt_pin || !has_trtexec_pin {
                                return Err("TensorRT 清单缺少关键引擎文件摘要，转完整重解验证".into());
                            }
                            let seal = RuntimeSeal::from_clean_verified_install(&old_clone, id, &pins)?;
                            if cancel_for_task.load(Ordering::SeqCst) {
                                return Err("已取消".into());
                            }
                            let mut rt = mgr_for_task.verified_runtime.write().map_err(|_| "运行时注册失败")?;
                            if cancel_for_task.load(Ordering::SeqCst) {
                                return Err("已取消".into());
                            }
                            mgr_for_task.write_restore_intent(&def_for_task, seal.root())?;
                            let active_root = seal.root().to_path_buf();
                            rt.insert(def_for_task.id.clone(), seal);
                            drop(rt);
                            mgr_for_task.prune_superseded_generations(&def_for_task.id, &active_root);
                            Ok::<(), String>(())
                        }).await;
                        drop(_permit);
                        if cancel_flag.load(Ordering::SeqCst) {
                            return;
                        }
                        match res {
                            Ok(Ok(())) => {
                                mgr.set_progress_if_not_cancelled(PackInstallProgress {
                                    pack_id: id_for_log.clone(),
                                    status: "completed".into(),
                                    current_file: String::new(),
                                    active_mirror: "已完成 SHA-256 校验".into(),
                                    files_done: files_total,
                                    files_total,
                                    downloaded_bytes: total_bytes,
                                    total_bytes,
                                    speed_bps: 0,
                                    message: format!("{} 已核验并启用", title_for_msg),
                                    error: None,
                                }, &cancel_flag);
                                tracing::info!("nvidia-tensorrt-pro fast in-place SHA-256 restore succeeded");
                            }
                            _ => {
                                // Clear "verifying" before invoking start_install_inner so it never deadlocks!
                                if let Ok(mut p) = mgr.progress.write() {
                                    p.remove(&id_for_log);
                                }
                                let _ = mgr.start_install_inner(&id_for_log, Some(old_for_fallback));
                            }
                        }
                    });
                    continue;
                }
                // The local marker is merely previous user intent and a path
                // hint. Never use it as publisher trust or permit a download.
                let _=self.start_install_inner(&def.id,Some(old));
            }
        }
    }

    fn register_verified_install(&self,def:&PackDefinition,dir:&Path,cancel:&AtomicBool,restore_from:Option<&Path>)->Result<bool,String>{
        validate_trusted_definition(def)?;
        if dir.parent()!=Some(self.verified_runtime_base().as_path()){return Err("安装期间可信目录已改变".into());}
        let current=self.find_definition(&def.id).ok_or("资源定义失效")?;
        let id=Self::definition_identity(def);
        if Self::definition_identity(&current)!=id{return Err("安装期间可信定义已改变".into());}
        let mut pins=def.assets.iter().map(|a|(PathBuf::from(&a.rel_path),a.expected_sha256.clone().unwrap_or_default())).collect::<Vec<_>>();
        if matches!(def.id.as_str(),"native-mpv-gpu"|"shaders-pro"){
            // Fresh deployed tree must include exact current Biro-derived payloads.
            // External archive/Anime/ArtCNN pins are untouched and still mandatory.
            pins.extend(Self::compiled_shader_payloads()?.into_iter().map(|(rel,_,hash)|(rel,hash)));
        }
        if def.id=="ai-sr-rife-dml" {
            pins.extend(compiled_r73_derived_payloads()?.into_iter().map(|(rel,_,hash)|(rel,hash.to_string())));
        }
        let fresh=RuntimeSeal::from_clean_verified_install(dir,id.clone(),&pins)?;
        // Reuse the previous generation when byte-identical; if Biro upgraded bundled `.vpy`
        // scripts or shaders since the old generation was created, seamlessly promote `fresh`
        // (which ALREADY passed 100% publisher SHA-256 verification) instead of breaking startup restore!
        let (seal, promoted_fresh) = if let Some(old)=restore_from{
            match fresh.rebind_existing(old,&pins){
                Ok(rebound)=>(rebound, false),
                Err(_)=>(fresh, true),
            }
        }else{(fresh, true)};
        let mut runtime=self.verified_runtime.write().map_err(|_|"运行时注册失败")?;
        if cancel.load(Ordering::SeqCst)||dir.parent()!=Some(self.verified_runtime_base().as_path())
            ||self.find_definition(&def.id).is_none_or(|current|Self::definition_identity(&current)!=id){
            return Err("安装已取消，或可信代际/定义已变化".into());
        }
        self.write_restore_intent(def,seal.root())?;
        let active_root = seal.root().to_path_buf();
        runtime.insert(def.id.clone(),seal);
        drop(runtime);
        // Best-effort prune superseded generations for this pack so .biro_verified_runtime_v2
        // does not accumulate gigabytes of stale folders across restarts/upgrades.
        self.prune_superseded_generations(&def.id, &active_root);
        Ok(promoted_fresh)
    }

    fn prune_superseded_generations(&self, label: &str, keep_root: &Path) {
        let base = self.verified_runtime_base();
        let Ok(base_canon) = base.canonicalize() else { return; };
        let keep_canon = keep_root.canonicalize().ok();
        let prefix = format!("{label}-");
        let Ok(rd) = std::fs::read_dir(&base) else { return; };
        for entry in rd.flatten() {
            let p = entry.path();
            if p == keep_root { continue; }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(suffix) = name.strip_prefix(&prefix) else { continue; };
            if suffix.len() != 32 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            if !std::fs::symlink_metadata(&p).ok().is_some_and(|m| m.is_dir() && !unsafe_link(&m)) {
                continue;
            }
            let Ok(target) = p.canonicalize() else { continue; };
            if target.parent() != Some(base_canon.as_path())
                || keep_canon.as_deref() == Some(target.as_path())
            {
                continue;
            }
            clear_readonly_recursive(&target);
            let _ = std::fs::remove_dir_all(&target);
        }
    }

    fn revoke_runtime(&self,id:&str){
        if let Ok(mut map)=self.verified_runtime.write(){map.remove(id);}
    }

    fn verified_file(&self,id:&str,relative:&str)->Option<PathBuf>{
        let seal=self.active_seal(id)?;let rel=Path::new(relative);
        let file=seal.file(rel);
        if file.is_none()&&seal.contains(rel){self.revoke_runtime(id);}
        file
    }

    fn verified_tree(&self,id:&str,relative:&str)->Option<PathBuf>{
        let seal=self.active_seal(id)?;
        if seal.verify_scope(Path::new(relative)).is_err(){self.revoke_runtime(id);return None;}
        Some(seal.root().join(relative))
    }

    fn trusted_file_named(&self,id:&str,scope:&str,name:&str)->Option<PathBuf>{
        let seal=self.active_seal(id)?;
        match seal.find_verified_unique(Path::new(scope),name){
            Ok(result)=>result.filter(|_|self.active_seal(id).is_some_and(|active|active.root()==seal.root()&&active.source_id()==seal.source_id())),
            Err(_)=>{
                if let Ok(mut runtime)=self.verified_runtime.write(){
                    if runtime.get(id).is_some_and(|active|active.root()==seal.root()){runtime.remove(id);}
                }
                None
            }
        }
    }

    /// Cheap, explicitly historical deployment evidence. No executable is
    /// loaded or hashed by a status poll. Every real launch uses checked methods.
    pub fn deployment_ai_hints(&self)->crate::ai_engine::AiStatusInputs{
        use crate::ai_engine::AiStatusInputs;
        let file=|id:&str,rel:&str|self.active_seal(id).and_then(|seal|seal.hint_file(Path::new(rel)));
        let tree=|id:&str,rel:&str|self.active_seal(id).and_then(|seal|seal.hint_tree(Path::new(rel)));
        let named=|id:&str,scope:&str,name:&str|self.active_seal(id).and_then(|seal|seal.hint_unique(Path::new(scope),name));
        let dml="ai-sr-rife-dml";
        let vapoursynth_ready=self.builtin_r73_selected()&&tree(dml,"vapoursynth").is_some()
            &&file(dml,"vapoursynth/python312.dll").is_some()
            &&["vapoursynth/vapoursynth.dll","vapoursynth/libvapoursynth.dll","vapoursynth/vapoursynth.cp312-win_amd64.pyd"].into_iter().any(|p|file(dml,p).is_some())
            &&["vapoursynth/VSScript.dll","vapoursynth/vsscript.dll"].into_iter().any(|p|file(dml,p).is_some())
            &&file(dml,"vapoursynth/vs-plugins/vsort.dll").is_some()
            &&file(dml,"vapoursynth/vs-plugins/vsort/DirectML.dll").is_some()
            &&file(dml,"scripts/vsmlrt.py").is_some();
        let rife_script=if vapoursynth_ready&&file(dml,"vapoursynth/vs-plugins/models/rife_v2/rife_v4.25_lite.onnx").is_some(){
            file(dml,"scripts/rife_v4_25_lite.vpy")
        }else{None};
        let span=if vapoursynth_ready&&file(dml,"models/span_nomosuni_x2_fp32.onnx").is_some(){
            file(dml,"scripts/sr_l4_span_nomosuni.vpy")
        }else{None};
        let rife_heavy_script=if vapoursynth_ready&&["vapoursynth/vs-plugins/models/rife/rife_v4.26_heavy.onnx","vapoursynth/vs-plugins/models/rife_v2/rife_v4.26_heavy.onnx"].into_iter().all(|p|file(dml,p).is_some()){
            file(dml,"scripts/rife_v4_26_heavy.vpy")
        }else{None};
        let apisr=if vapoursynth_ready&&file(dml,"models/apisr_rrdb_gan_x2_fp16.onnx").is_some(){file(dml,"scripts/sr_l4_apisr.vpy")}else{None};
        AiStatusInputs{
            dll_path:["ai-inpaint-pro","migan-roi-onnx","lama-roi-onnx"].into_iter().find_map(|id|named(id,"runtime","onnxruntime.dll")),
            slbr_path:["slbr_decomp.onnx","denet_decomp.onnx","slbr_v1.onnx"].into_iter().find_map(|n|file("ai-inpaint-pro",&format!("models/{n}"))),
            migan_path:["migan_512.onnx","migan_core.onnx","migan_pipeline_v2.onnx"].into_iter().find_map(|n|["migan-roi-onnx","ai-inpaint-pro"].into_iter().find_map(|id|file(id,&format!("models/{n}")))),
            lama_path:None,
            tspan_path:["tspan_x2_fp16.onnx","tspan_x2.onnx"].into_iter().find_map(|n|file("sr-l4-onnx",&format!("models/{n}"))),
            propainter_dir:["propainter","alpha-aware-watermark"].into_iter().find_map(|n|tree("ai-inpaint-pro",n)),
            mpv_path:named("native-mpv-gpu","mpv","mpv.exe"),
            rife_pack_installed:rife_script.is_some()||rife_heavy_script.is_some(),rife_script,rife_heavy_script,
            shaders_installed:file("native-mpv-gpu","shaders/ArtCNN_C4F32.glsl").is_some()&&file("native-mpv-gpu","shaders/Anime4K_Upscale_CNN_x2_L.glsl").is_some(),
            l4_span_script:span,
            artcnn_deployed:ARTCNN_DML_ASSETS.map(|(m,s)|vapoursynth_ready&&file(dml,m).is_some()&&file(dml,s).is_some()),
            l4_realesrgan_script:apisr,
            l4_animejanai_script:None,
            vapoursynth_ready,tensorrt_ready:self.has_tensorrt_runtime(),
            whisper_ready:["whisper-cli.exe","main.exe"].into_iter().any(|name|named("whisper-ai-sub","whisper",name).is_some())
                &&file("whisper-ai-sub","models/ggml-large-v3-turbo-q5_0.bin").is_some(),
            ffmpeg_path:named("ffmpeg-core","ffmpeg","ffmpeg.exe").or_else(||named("native-mpv-gpu","mpv","ffmpeg.exe")),
            ..AiStatusInputs::default()
        }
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
        self.clear_runtime_trust();
        crate::stop_native_mpv();
        self.ensure_bundled_shaders();
    }

    pub fn get_config(&self) -> PackDownloadConfig {
        self.config.read().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn set_config(&self, mut next: PackDownloadConfig) -> PackDownloadConfig {
        next.preferred_mirror = next.preferred_mirror.trim().to_string();
        if next.preferred_mirror.is_empty() {
            next.preferred_mirror = "auto".into();
        }
        next.custom_github_mirror = sanitize_public_https_mirror(&next.custom_github_mirror);
        next.custom_hf_mirror = sanitize_public_https_mirror(&next.custom_hf_mirror);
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
        if previous.custom_pack_dir!=next.custom_pack_dir
            ||previous.custom_manifest_url!=next.custom_manifest_url
            ||previous.custom_manifest_sha256!=next.custom_manifest_sha256 {self.clear_runtime_trust();crate::stop_native_mpv();}
        self.ensure_bundled_shaders();
        next
    }

    pub fn shaders_dir(&self)->PathBuf{
        if let Some(p)=self.verified_tree("native-mpv-gpu","shaders"){return p;}
        self.ensure_bundled_shaders();
        self.verified_tree("__bundled_shaders","shaders").unwrap_or_else(||self.verified_runtime_base().join(format!("disabled-shaders-{}",uuid::Uuid::new_v4().simple())))
    }

    fn compiled_shader_payloads()->Result<Vec<(PathBuf,Vec<u8>,String)>,String>{
        let mut files=Vec::new();
        for (name,body,local_pin) in [
            ("FSR.glsl",BUNDLED_FSR_GLSL,Some(NATIVE_FSR_DERIVED_SHA)),("cas.glsl",BUNDLED_CAS_GLSL,Some(NATIVE_CAS_DERIVED_SHA)),
            ("letterbox_purify.glsl",BUNDLED_LETTERBOX_GLSL,None),("alpha_deblend_purify.glsl",BUNDLED_ALPHA_DEBLEND_GLSL,None),
            ("split_compare.glsl",BUNDLED_SPLIT_COMPARE_GLSL,None),
            ("Biro_Anime_Source.glsl",BUNDLED_ANIME_SOURCE,Some(NATIVE_ANIME_SOURCE_SHA)),
            ("Biro_Anime_Envelope.glsl",BUNDLED_ANIME_ENVELOPE,Some(NATIVE_ANIME_ENVELOPE_SHA)),
            ("Biro_Anime4K_S_Guarded.glsl",BUNDLED_ANIME_COMPOSITE_S,Some(NATIVE_ANIME_COMPOSITE_S_SHA)),
            ("Biro_Anime4K_M_Guarded.glsl",BUNDLED_ANIME_COMPOSITE_M,Some(NATIVE_ANIME_COMPOSITE_M_SHA)),
            ("Biro_Anime4K_L_Guarded.glsl",BUNDLED_ANIME_COMPOSITE_L,Some(NATIVE_ANIME_COMPOSITE_L_SHA))]{
            let payload=if local_pin.is_some(){body.replace("\r\n","\n").into_bytes()}else{body.as_bytes().to_vec()};
            let sha=format!("{:x}",Sha256::digest(&payload));
            if local_pin.is_some_and(|expected|expected!=sha){return Err("Biro 派生着色器本地固定指纹不一致".into());}
            files.push((PathBuf::from("shaders").join(name),payload,sha));
        }
        // Preserve exact MIT notices and independently versioned local provenance.
        for (name,body,expected) in [
            ("FSR-AMD-MIT-LICENSE.txt",FSR_AMD_LICENSE,"db089274ce766da70f5b7d791029c3486f9f9e27c8c79c652689603d3192e802"),
            ("CAS-AMD-MIT-LICENSE.txt",CAS_AMD_LICENSE,"e008031a95f6f655def9eaf914118531c9e1055b8ea201eb98b9f95f1af9bec4"),
            ("PROVENANCE.md",DERIVED_PROVENANCE,"9608ec18f26453adfdbeadd6568908b41d4ad2ba467316c06b9ef99ca93814ae"),
            ("manifest.json",DERIVED_MANIFEST,"65b264d90da17f3742fab0cead5022fe7232c72d291d1237fd09518056c8fb49"),
            ("upstream-license-manifest.json",DERIVED_UPSTREAM_NOTICES,"51a9283ab8320ec41c410370a8897f09ce67eaac18f063e847e42fad063d0b86")]{
            let payload=body.replace("\r\n","\n").into_bytes();
            let sha=format!("{:x}",Sha256::digest(&payload));
            if sha!=expected{return Err("Biro 派生着色器许可/来源清单指纹不一致".into());}
            files.push((PathBuf::from("shaders").join(NATIVE_DERIVED_LICENSE_ROOT).join(name),payload,sha));
        }
        for (name,body,expected) in [
            ("LICENSE-BIRO-ANIME-ENVELOPE-MIT.txt",ANIME_BIRO_LICENSE,"4ad6030d1aea630d2204d811ce300babdafd12defc975e5ea95d398600fe5b06"),
            ("PROVENANCE.md",ANIME_BIRO_PROVENANCE,"a66495cd765f4fe164cd17478b0fb3932b5ae4a12afb08044585a18b395ee3ea"),
            ("manifest.json",ANIME_BIRO_MANIFEST,"4b54487652fe382a3199e3299bbd0cce249c8c0a8e71234ac0249b348be1d817")]{
            let payload=body.replace("\r\n","\n").into_bytes();
            let sha=format!("{:x}",Sha256::digest(&payload));
            if !sha.eq_ignore_ascii_case(expected){return Err("Biro Anime 原创着色器许可/来源清单指纹不一致".into());}
            files.push((PathBuf::from("shaders").join(NATIVE_ANIME_LICENSE_ROOT).join(name),payload,sha));
        }
        // Keep the earlier source history and pin this distinct new Biro CAS derivative.
        for (name,body,expected) in [
            ("CAS-AMD-MIT-LICENSE.txt",CAS_R2_LICENSE,"e008031a95f6f655def9eaf914118531c9e1055b8ea201eb98b9f95f1af9bec4"),
            ("PROVENANCE.md",CAS_R2_PROVENANCE,"864ca070f0154bd62903ee40ae6c3132198f3e59a28bbf8a48eaa6b0d723d8c8"),
            ("manifest.json",CAS_R2_MANIFEST,"e80dd469127f15f8be6d68b344009219e1cab0cdf518b2910e4f1ca365452a9e")]{
            let payload=body.replace("\r\n","\n").into_bytes();
            let sha=format!("{:x}",Sha256::digest(&payload));
            if sha!=expected{return Err("Biro CAS r2 provenance fingerprint mismatch".into());}
            files.push((PathBuf::from("shaders").join(NATIVE_CAS_LICENSE_ROOT).join(name),payload,sha));
        }
        // The official original components are preserved exactly inside each independently pinned Biro composite.
        for (name,body,expected) in [
            ("LICENSE-BIRO-ANIME-ENVELOPE-MIT.txt",ANIME_COMPOSITE_LICENSE,"4ad6030d1aea630d2204d811ce300babdafd12defc975e5ea95d398600fe5b06"),
            ("manifest.json",ANIME_COMPOSITE_MANIFEST,"67a29f3470795e95a502c36026b8180f8b485ed1ed86677e465a3fc79c61ef5b"),
            ("PROVENANCE.md",ANIME_COMPOSITE_PROVENANCE,"fd222440b4fe8b99426bc3c7b6b2779faaf5b25d055de4190ca6f7733a73ecb8")]{
            let payload=body.replace("\r\n","\n").into_bytes();
            let sha=format!("{:x}",Sha256::digest(&payload));
            if sha!=expected{return Err("Biro Anime composite provenance fingerprint mismatch".into());}
            files.push((PathBuf::from("shaders").join(NATIVE_ANIME_COMPOSITE_LICENSE_ROOT).join(name),payload,sha));
        }
        Ok(files)
    }

    fn write_compiled_shaders(dir:&Path)->Result<Vec<(PathBuf,String)>,String>{
        let files=Self::compiled_shader_payloads()?;
        for rel in [PathBuf::from("shaders"),PathBuf::from("shaders/licenses"),PathBuf::from("shaders").join(NATIVE_DERIVED_LICENSE_ROOT),PathBuf::from("shaders").join(NATIVE_ANIME_LICENSE_ROOT),PathBuf::from("shaders").join(NATIVE_CAS_LICENSE_ROOT),PathBuf::from("shaders").join(NATIVE_ANIME_COMPOSITE_LICENSE_ROOT)]{
            let dest=dir.join(rel);
            match std::fs::symlink_metadata(&dest){
                Ok(m) if m.is_dir()&&!unsafe_link(&m)=>{},
                Ok(_)=>return Err("可信着色器目录包含链接或非法项".into()),
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>std::fs::create_dir(&dest).map_err(|e|e.to_string())?,
                Err(e)=>return Err(e.to_string()),
            }
        }
        let mut pins=Vec::new();
        for (rel,body,sha) in files{
            let dest=dir.join(&rel);
            if let Ok(m)=std::fs::symlink_metadata(&dest){if !m.is_file()||unsafe_link(&m){return Err("可信着色器文件路径不安全".into());}}
            std::fs::write(&dest,body).map_err(|e|e.to_string())?;
            if !verify_pack_sha256(&dest,&sha).map_err(|e|e.to_string())?{return Err("Biro 内置着色器部署指纹不一致".into());}
            pins.push((rel,sha));
        }
        Ok(pins)
    }

    /// The bundled shader source is compile-time trusted. Never normalize or
    /// mirror legacy GLSL; write a fresh isolated generation instead.
    pub fn ensure_bundled_shaders(&self){
        let data_dir = self.data_dir();
        for (filename, body) in [
            ("biro_purify_erase.glsl", BUNDLED_PURIFY_ERASE_GLSL.as_bytes()),
            ("biro_hdr_boost.glsl", BUNDLED_HDR_BOOST_GLSL.as_bytes()),
        ] {
            let path = data_dir.join(filename);
            let need_write = std::fs::read(&path)
                .map(|existing| existing != body)
                .unwrap_or(true);
            if need_write {
                let _ = std::fs::create_dir_all(&data_dir);
                let _ = std::fs::write(&path, body);
            }
        }
        if self.verified_tree("__bundled_shaders","shaders").is_some(){return;}
        let Ok(dir)=self.clean_generation("bundled-shaders")else{return;};
        let stage_guard = OwnedRestoreStage { path: dir.clone(), parent: self.verified_runtime_base() };
        let Ok(pins)=Self::write_compiled_shaders(&dir)else{return;};
        let Ok(seal)=RuntimeSeal::from_clean_verified_install(&dir,NATIVE_DERIVED_SHADER_REVISION.into(),&pins)else{return;};
        if let Ok(mut map)=self.verified_runtime.write(){map.insert("__bundled_shaders".into(),seal);}
        std::mem::forget(stage_guard);
        self.prune_superseded_generations("bundled-shaders", &dir);
    }

    pub fn has_pro_shaders_installed(&self)->bool{
        self.verified_tree("native-mpv-gpu","shaders").is_some()
            &&self.verified_file("native-mpv-gpu","shaders/ArtCNN_C4F32.glsl").is_some()
            &&self.verified_file("native-mpv-gpu","shaders/Anime4K_Upscale_CNN_x2_L.glsl").is_some()
    }

    /// Old user storage is an untrusted cache; never return it as a loader path.
    pub fn enhancer_dir(&self)->PathBuf{self.resolve_pack_dir("enhancer")}
    pub fn vapoursynth_dir(&self)->Option<PathBuf>{
        self.verified_tree("ai-sr-rife-dml","vapoursynth")
    }
    pub fn normalize_installed_vapoursynth(&self){
        // Normalization is allowed only while building a fresh verified stage.
        // Existing archives/scripts and completed sealed directories are not mutated.
    }

    pub fn find_mpv_exe(&self)->Option<PathBuf>{self.trusted_file_named("native-mpv-gpu","mpv","mpv.exe")}
    pub fn find_onnxruntime_dll(&self)->Option<PathBuf>{
        ["ai-inpaint-pro","migan-roi-onnx","lama-roi-onnx"].into_iter()
            .find_map(|id|self.trusted_file_named(id,"runtime","onnxruntime.dll"))
    }
    pub fn find_slbr_model(&self)->Option<PathBuf>{
        ["slbr_decomp.onnx","denet_decomp.onnx","slbr_v1.onnx"].into_iter()
            .find_map(|name|self.verified_file("ai-inpaint-pro",&format!("models/{name}")))
    }
    pub fn find_tspan_model(&self)->Option<PathBuf>{
        ["tspan_x2_fp16.onnx","tspan_x2.onnx"].into_iter()
            .find_map(|name|self.verified_file("sr-l4-onnx",&format!("models/{name}")))
    }
    pub fn find_propainter_dir(&self)->Option<PathBuf>{
        ["propainter","alpha-aware-watermark"].into_iter()
            .find_map(|name|self.verified_tree("ai-inpaint-pro",name))
    }
    pub fn find_lama_model(&self)->Option<PathBuf>{
        ["lama-roi-onnx","ai-inpaint-pro"].into_iter().find_map(|id|self.verified_file(id,"models/lama_roi_fp16.onnx"))
    }
    pub fn find_migan_model(&self)->Option<PathBuf>{
        ["migan_512.onnx","migan_core.onnx","migan_pipeline_v2.onnx"].into_iter()
            .find_map(|name|["migan-roi-onnx","ai-inpaint-pro"].into_iter().find_map(|id|self.verified_file(id,&format!("models/{name}"))))
    }
    // Cheap opaque generation identity, not an executable-trust assertion. Actual worker
    // must call find_ffmpeg_exe for full scope hash verification before launching.
    pub(crate) fn ffmpeg_probe_generation(&self)->Option<String>{
        let mut h=Sha256::new();let mut any=false;
        for id in ["ffmpeg-core","native-mpv-gpu"]{
            if let Some(seal)=self.active_seal(id){any=true;h.update(id.as_bytes());h.update(seal.root().to_string_lossy().as_bytes());h.update(seal.source_id().as_bytes());}
        }
        any.then(||format!("{:x}",h.finalize()))
    }
    pub fn find_ffmpeg_exe(&self)->Option<PathBuf>{
        self.trusted_file_named("ffmpeg-core","ffmpeg","ffmpeg.exe")
        .or_else(||self.trusted_file_named("native-mpv-gpu","mpv","ffmpeg.exe"))
    }
    pub(crate) fn verified_remux_tools(&self,need_ffmpeg:bool,need_ffprobe:bool)->Option<(Option<PathBuf>,Option<PathBuf>)>{
        if need_ffmpeg&&need_ffprobe{
            for (id,scope) in [("ffmpeg-core","ffmpeg"),("native-mpv-gpu","mpv")]{
                let Some(seal)=self.active_seal(id)else{continue;};
                match seal.find_verified_many_unique(Path::new(scope),&["ffmpeg.exe","ffprobe.exe"]){
                    Ok(Some(paths)) if paths.len()==2&&self.active_seal(id).is_some_and(|a|a.root()==seal.root()&&a.source_id()==seal.source_id())=>return Some((Some(paths[0].clone()),Some(paths[1].clone()))),
                    Err(_)=>{if let Ok(mut runtime)=self.verified_runtime.write(){if runtime.get(id).is_some_and(|a|a.root()==seal.root()){runtime.remove(id);}}},
                    _=>{},
                }
            }
        }
        // Rare split bundles remain individually verified; do not use untrusted PATH/tools.
        let ffmpeg=if need_ffmpeg{Some(self.find_ffmpeg_exe()?)}else{None};
        let ffprobe=if need_ffprobe{Some(self.find_ffprobe_exe()?)}else{None};
        Some((ffmpeg,ffprobe))
    }
    pub fn find_ffprobe_exe(&self)->Option<PathBuf>{
        self.trusted_file_named("ffmpeg-core","ffmpeg","ffprobe.exe")
        .or_else(||self.trusted_file_named("native-mpv-gpu","mpv","ffprobe.exe"))
    }
    pub fn find_rife_model(&self)->Option<PathBuf>{
        if !self.builtin_r73_selected(){return None;}
        self.verified_file("ai-sr-rife-dml","vapoursynth/vs-plugins/models/rife_v2/rife_v4.25_lite.onnx")
    }
    pub fn find_rife_script(&self)->Option<PathBuf>{
        if self.find_rife_model().is_none()||!self.has_vapoursynth_runtime(){return None;}
        self.verified_tree("ai-sr-rife-dml","scripts")?;
        self.verified_file("ai-sr-rife-dml","scripts/rife_v4_25_lite.vpy")
    }
    pub fn is_pack_installed(&self,pack_id:&str)->bool{
        self.verified_runtime_hint(pack_id)
    }
    fn builtin_r73_selected(&self)->bool{
        if !cfg!(target_os="windows"){return false;}
        let current=self.find_definition("ai-sr-rife-dml");
        let fixed=builtin_pack_definitions().into_iter().find(|p|p.id=="ai-sr-rife-dml");
        matches!((current,fixed),(Some(c),Some(f)) if c.version==R73_DML_VERSION&&Self::definition_identity(&c)==Self::definition_identity(&f))
    }
    pub fn has_vapoursynth_runtime(&self)->bool{
        if !self.builtin_r73_selected(){return false;}
        let Some(seal)=self.active_seal("ai-sr-rife-dml")else{return false;};
        if seal.verify_scope(Path::new("vapoursynth")).is_err()||seal.verify_scope(Path::new("scripts")).is_err(){
            self.revoke_runtime("ai-sr-rife-dml");return false;
        }
        ["vapoursynth/python312.dll","vapoursynth/python3.dll","vapoursynth/vapoursynth.dll","vapoursynth/vapoursynth.pyd","vapoursynth/VSScript.dll","vapoursynth/vs-plugins/vsort.dll","vapoursynth/vs-plugins/vsort/DirectML.dll","vapoursynth/vs-plugins/vsort/onnxruntime.dll","scripts/vsmlrt.py"]
            .into_iter().all(|rel|seal.hint_file(Path::new(rel)).is_some())
    }
    pub fn find_l4_span_model(&self)->Option<PathBuf>{
        if !self.builtin_r73_selected(){return None;}
        self.verified_file("ai-sr-rife-dml","models/span_nomosuni_x2_fp32.onnx")
    }
    pub fn find_l4_realesrgan_model(&self)->Option<PathBuf>{
        if !self.builtin_r73_selected(){return None;}
        self.verified_file("ai-sr-rife-dml","models/apisr_rrdb_gan_x2_fp16.onnx")
    }
    pub fn find_l4_animejanai_model(&self)->Option<PathBuf>{None} // creator NC-SA, never in general package
    pub fn find_l4_span_script(&self)->Option<PathBuf>{
        if self.find_l4_span_model().is_none()||!self.has_vapoursynth_runtime(){return None;}
        self.verified_file("ai-sr-rife-dml","scripts/sr_l4_span_nomosuni.vpy")
    }
    pub fn find_l4_realesrgan_script(&self)->Option<PathBuf>{
        if self.find_l4_realesrgan_model().is_none()||!self.has_vapoursynth_runtime(){return None;}
        self.verified_file("ai-sr-rife-dml","scripts/sr_l4_apisr.vpy")
    }
    pub fn find_l4_animejanai_script(&self)->Option<PathBuf>{None}
    /// Actual launch closure, separately gated from historical deployment status.
    /// Ordinary MPV playback never hashes unused DML models/runtime.
    pub fn verified_dml_launch_paths(&self,want_apisr:bool,want_heavy:bool,want_span:bool,want_lite:bool,want_art:Option<usize>)->DmlLaunchPaths{
        if !want_apisr&&!want_heavy&&!want_span&&!want_lite&&want_art.is_none(){return DmlLaunchPaths::default();}
        if !self.builtin_r73_selected(){return DmlLaunchPaths::default();}
        let id="ai-sr-rife-dml";
        let Some(seal)=self.active_seal(id)else{return DmlLaunchPaths::default();};
        if seal.verify_scope(Path::new("vapoursynth")).is_err()||seal.verify_scope(Path::new("scripts")).is_err(){
            self.revoke_runtime(id);return DmlLaunchPaths::default();
        }
        let required=["vapoursynth/python312.dll","vapoursynth/python3.dll","vapoursynth/vapoursynth.dll","vapoursynth/vapoursynth.pyd","vapoursynth/VSScript.dll","vapoursynth/vs-plugins/vsort.dll","vapoursynth/vs-plugins/vsort/DirectML.dll","vapoursynth/vs-plugins/vsort/onnxruntime.dll","scripts/vsmlrt.py"];
        if !required.into_iter().all(|p|seal.hint_file(Path::new(p)).is_some()){return DmlLaunchPaths::default();}
        let live_scripts_dir = self.data_dir().join("vs_scripts_live");
        let _ = std::fs::create_dir_all(&live_scripts_dir);
        let write_live = |name: &str, code: String| -> Option<PathBuf> {
            let p = live_scripts_dir.join(name);
            write_if_changed(&p, &code);
            p.is_file().then_some(p)
        };
        let art=if let Some(i)=want_art{
            let Some((model,_))=ARTCNN_DML_ASSETS.get(i)else{return DmlLaunchPaths::default();};
            if seal.file(Path::new(model)).is_none(){self.revoke_runtime(id);return DmlLaunchPaths::default();}
            let name=Path::new(model).file_name().and_then(|n|n.to_str()).unwrap_or("ArtCNN_C4F16.onnx");
            let pack=serde_json::to_string(&seal.root().to_string_lossy().replace('\\',"/")).unwrap_or_default();
            let code=include_str!("vpy/artcnn_luma_r73.vpy").replace("__PACK_DIR_JSON__",&pack)
                .replace("__MODEL_NAME_JSON__",&serde_json::to_string(name).unwrap_or_default());
            let script_name = if i == 0 { "artcnn_dml_c4f16.vpy" } else { "artcnn_dml_c4f32.vpy" };
            write_live(script_name, code)
        }else{None};
        let apisr=if want_apisr{
            let expected=Path::new("models/apisr_rrdb_gan_x2_fp16.onnx");
            if seal.file(expected).is_none(){
                self.revoke_runtime(id);return DmlLaunchPaths::default();
            }
            write_live("sr_l4_apisr.vpy", generate_r73_l4_vpy(seal.root()))
        }else{None};
        let heavy=if want_heavy&&["vapoursynth/vs-plugins/models/rife/rife_v4.26_heavy.onnx","vapoursynth/vs-plugins/models/rife_v2/rife_v4.26_heavy.onnx"].into_iter().all(|p|seal.hint_file(Path::new(p)).is_some()){
            write_live("rife_v4_26_heavy.vpy", generate_r73_heavy_vpy(seal.root()))
        }else{None};
        let lite=if want_lite&&seal.hint_file(Path::new("vapoursynth/vs-plugins/models/rife_v2/rife_v4.25_lite.onnx")).is_some(){
            write_live("rife_v4_25_lite.vpy", generate_r73_lite_vpy(seal.root()))
        }else{None};
        let span=if want_span{
            if seal.file(Path::new("models/span_nomosuni_x2_fp32.onnx")).is_none(){
                self.revoke_runtime(id);return DmlLaunchPaths::default();
            }
            write_live("sr_l4_span_nomosuni.vpy", generate_r73_span_vpy(seal.root()))
        }else{None};
        if !self.active_seal(id).is_some_and(|current|current.root()==seal.root()&&current.source_id()==seal.source_id()){
            return DmlLaunchPaths::default();
        }
        DmlLaunchPaths{runtime:if art.is_some()||apisr.is_some()||heavy.is_some()||span.is_some()||lite.is_some(){seal.hint_tree(Path::new("vapoursynth"))}else{None},apisr,heavy,span,lite,art}
    }
    pub fn find_rife_heavy_script(&self)->Option<PathBuf>{
        if !self.has_vapoursynth_runtime(){return None;}
        let seal=self.active_seal("ai-sr-rife-dml")?;
        if !["vapoursynth/vs-plugins/models/rife/rife_v4.26_heavy.onnx","vapoursynth/vs-plugins/models/rife_v2/rife_v4.26_heavy.onnx"].into_iter().all(|r|seal.hint_file(Path::new(r)).is_some()){return None;}
        seal.hint_file(Path::new("scripts/rife_v4_26_heavy.vpy"))
    }
    pub fn has_tensorrt_runtime(&self)->bool{
        if !self.has_vapoursynth_runtime(){return false;}
        let Some(seal)=self.active_seal("nvidia-tensorrt-pro") else {return false;};
        seal.hint_file(Path::new("vapoursynth/vs-plugins/vstrt.dll")).is_some()
            && (seal.hint_file(Path::new("vapoursynth/vs-plugins/vsmlrt-cuda/trtexec.exe")).is_some()
                || seal.hint_file(Path::new("vapoursynth/vs-plugins/vstrt/trtexec.exe")).is_some())
    }
    pub fn verified_tensorrt_plugins_dir(&self)->Option<PathBuf>{
        if !self.has_tensorrt_runtime(){return None;}
        self.verified_tree("nvidia-tensorrt-pro","vapoursynth/vs-plugins")
    }
    pub fn find_whisper_cli(&self)->Option<PathBuf>{
        ["whisper-cli.exe","main.exe"].into_iter().find_map(|name|self.trusted_file_named("whisper-ai-sub","whisper",name))
    }
    pub fn find_whisper_model(&self)->Option<PathBuf>{
        let seal=self.active_seal("whisper-ai-sub")?;
        if seal.verify_scope(Path::new("models")).is_err(){self.revoke_runtime("whisper-ai-sub");return None;}
        seal.hint_file(Path::new("models/ggml-large-v3-turbo-q5_0.bin"))
    }
    pub fn resolve_pack_dir(&self,install_target:&str)->PathBuf{
        let cfg=self.get_config();
        match install_target{
            "shaders"=>self.data_dir().join("assets").join("shaders"),
            _=>if !cfg.custom_pack_dir.is_empty(){PathBuf::from(&cfg.custom_pack_dir)}else{self.data_dir().join("enhancer-pack")},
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
                let dir=self.display_asset_root(&def);
                let runtime_verified=self.verified_runtime_hint(&def.id);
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
                    if runtime_verified {"trusted_verified"} else if new_install_allowed {"pinned_unverified"} else {"legacy_unverified"}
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
                    runtime_verified,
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
            if is_safe_pack_mirror_url(&probe_url) {
                targets.push((
                    "custom_github".into(),
                    "自定义 GitHub 镜像".into(),
                    "开发者自定义线路".into(),
                    probe_url,
                ));
            }
        }
        if !cfg.custom_hf_mirror.is_empty() {
            let base = cfg.custom_hf_mirror.trim_end_matches('/');
            let probe_url = format!("{base}/t9749/rife-4.25-lite-onnx/resolve/main/rife_v425lite.onnx");
            if is_safe_pack_mirror_url(&probe_url) {
                targets.push((
                    "custom_hf".into(),
                    "自定义模型镜像".into(),
                    "开发者自定义模型线路".into(),
                    probe_url,
                ));
            }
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
        self.start_install_inner(pack_id,None)
    }

    fn start_install_inner(&self,pack_id:&str,restore_from:Option<PathBuf>)->Result<PackInstallProgress,String>{
        let def = self
            .find_definition(pack_id)
            .ok_or_else(|| format!("未知资源包: {pack_id}"))?;
        // Refuse unpinned downloads and updates before any I/O or background task.
        validate_trusted_definition(&def)?;
        // Do not require an old user cache to be writable or safe; a fresh
        // isolated generation is the only install destination.
        let mut progress=self.progress.write().map_err(|_|"无法进入核验队列")?;
        if let Some(cur)=progress.get(&def.id){
            if matches!(cur.status.as_str(),"downloading"|"verifying"|"merging"|"extracting"){return Ok(cur.clone());}
        }
        let cancel_flag=Arc::new(AtomicBool::new(false));
        let cancel_notify=Arc::new(tokio::sync::Notify::new());
        self.cancels.write().map_err(|_|"无法建立取消状态")?.insert(def.id.clone(),cancel_flag.clone());
        self.cancel_notifiers.write().map_err(|_|"无法建立取消通知")?.insert(def.id.clone(),cancel_notify.clone());
        let cached_only=restore_from.is_some();

        let initial = PackInstallProgress {
            pack_id: def.id.clone(),
            status: if cached_only{"verifying"}else{"downloading"}.into(),
            current_file: def
                .assets
                .first()
                .map(|a| a.rel_path.clone())
                .unwrap_or_default(),
            active_mirror: "核对可信源与本地缓存…".into(),
            files_done: 0,
            files_total: def.assets.len(),
            downloaded_bytes: 0,
            total_bytes: def.approx_total_bytes,
            speed_bps: 0,
            message: if cached_only{format!("后台核验已安装的 {}（不联网）…",def.name)}else{format!("准备下载 {}…",def.name)},
            error: None,
        };
        progress.insert(def.id.clone(),initial.clone());drop(progress);
        let mgr = self.clone();
        tokio::spawn(async move {
            mgr.run_install_task(def, cancel_flag, cancel_notify, restore_from).await;
        });

        Ok(initial)
    }

    pub fn cancel_install(&self, pack_id: &str) -> bool {
        let id=self.find_definition(pack_id).map(|d|d.id).unwrap_or_else(||pack_id.to_string());
        let mut found = false;
        if let Ok(c) = self.cancels.read() {
            if let Some(flag) = c.get(&id) {
                flag.store(true, Ordering::SeqCst);
                found = true;
            }
        }
        if let Ok(n) = self.cancel_notifiers.read() {
            if let Some(notify) = n.get(&id) {
                notify.notify_waiters();
                found = true;
            }
        }
        // Immediately reflect cancellation in progress so UI never hangs waiting for a blocking/network unwind.
        if let Ok(mut p) = self.progress.write() {
            if let Some(cur) = p.get_mut(&id) {
                if matches!(cur.status.as_str(), "downloading" | "verifying" | "merging" | "extracting") {
                    cur.status = "cancelled".into();
                    cur.speed_bps = 0;
                    cur.active_mirror.clear();
                    cur.message = "已取消".into();
                    cur.error = None;
                    found = true;
                }
            }
        }
        found
    }

    pub fn uninstall_pack(&self,pack_id:&str)->Result<usize,String>{
        let def=self.find_definition(pack_id).ok_or_else(||format!("未知资源包: {pack_id}"))?;
        self.cancel_install(&def.id);
        // Disable future cache restoration as well as the in-memory receipt.
        // Never remove previous installed/downloaded runtime files.
        let mut runtime=self.verified_runtime.write().map_err(|_|"运行时停用失败")?;
        let revoked=runtime.remove(&def.id).is_some();
        let path=self.restore_intent_path(&def.id);
        let intent_result=if let Ok(m)=std::fs::symlink_metadata(&path){
            if !m.is_file()||unsafe_link(&m){Ok(())} // startup also ignores this invalid marker
            else{std::fs::remove_file(&path).map_err(|e|format!("已停用本次会话，但无法清除重启意图: {e}"))}
        }else{Ok(())};
        drop(runtime);
        if let Ok(mut p)=self.progress.write(){p.remove(&def.id);}
        if matches!(def.id.as_str(),"native-mpv-gpu"|"ai-sr-rife-dml"|"nvidia-tensorrt-pro"){crate::stop_native_mpv();}
        intent_result?;
        Ok(usize::from(revoked))
    }

    pub fn verify_pack(&self, pack_id: &str) -> Result<PackVerifyReport, String> {
        let def = self
            .find_definition(pack_id)
            .ok_or_else(|| format!("未知资源包: {pack_id}"))?;
        let dir=self.display_asset_root(&def);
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
        let runtime_verified=ok&&self.active_seal(&def.id).is_some_and(|seal|seal.root()==dir&&seal.verify_scope(Path::new("")).is_ok());
        if !runtime_verified&&self.verified_runtime_hint(&def.id){if let Ok(mut m)=self.verified_runtime.write(){m.remove(&def.id);}}
        let trust_status = if ok { "trusted_verified" }
            else if !mismatched_files.is_empty() { "invalid" }
            else if !missing_files.is_empty() { "incomplete" }
            else { "legacy_unverified" };
        Ok(PackVerifyReport {
            pack_id: def.id,
            ok,
            verified_files,
            integrity_verified_files,
            runtime_verified,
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

    fn set_progress_if_not_cancelled(&self, p: PackInstallProgress, cancel: &AtomicBool) {
        if cancel.load(Ordering::SeqCst) && p.status != "cancelled" {
            return;
        }
        self.set_progress(p);
    }

    fn clear_cancel_slot(&self, pack_id: &str, cancel: &Arc<AtomicBool>) {
        if let Ok(mut map) = self.cancels.write() {
            if map.get(pack_id).is_some_and(|cur| Arc::ptr_eq(cur, cancel)) {
                map.remove(pack_id);
            }
        }
        if let Ok(mut map) = self.cancel_notifiers.write() {
            if self.cancels.read().map(|c| !c.contains_key(pack_id)).unwrap_or(true) {
                map.remove(pack_id);
            }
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

    async fn run_install_task(
        &self,
        def: PackDefinition,
        cancel: Arc<AtomicBool>,
        cancel_notify: Arc<tokio::sync::Notify>,
        restore_from: Option<PathBuf>,
    ) {
        struct CancelGuard {
            mgr: PackManager,
            pack_id: String,
            cancel: Arc<AtomicBool>,
        }
        impl Drop for CancelGuard {
            fn drop(&mut self) {
                self.mgr.clear_cancel_slot(&self.pack_id, &self.cancel);
            }
        }
        let _cancel_guard = CancelGuard {
            mgr: self.clone(),
            pack_id: def.id.clone(),
            cancel: cancel.clone(),
        };

        if cancel.load(Ordering::SeqCst) {
            self.set_progress(PackInstallProgress {
                pack_id: def.id,
                status: "cancelled".into(),
                current_file: String::new(),
                active_mirror: String::new(),
                files_done: 0,
                files_total: def.assets.len(),
                downloaded_bytes: 0,
                total_bytes: def.approx_total_bytes,
                speed_bps: 0,
                message: "已取消".into(),
                error: None,
            });
            return;
        }
        let _permit = tokio::select! {
            biased;
            _ = cancel_notify.notified() => {
                self.set_progress(PackInstallProgress {
                    pack_id: def.id,
                    status: "cancelled".into(),
                    current_file: String::new(),
                    active_mirror: String::new(),
                    files_done: 0,
                    files_total: def.assets.len(),
                    downloaded_bytes: 0,
                    total_bytes: def.approx_total_bytes,
                    speed_bps: 0,
                    message: "已取消".into(),
                    error: None,
                });
                return;
            }
            res = self.install_gate.acquire() => match res {
                Ok(p) => p,
                Err(_) => return,
            }
        };
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let cfg=self.get_config();
        let dir=match self.clean_generation(&def.id){
            Ok(path)=>path,
            Err(e)=>{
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
        };

        let stage_guard = OwnedRestoreStage { path: dir.clone(), parent: self.verified_runtime_base() };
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


            // SHA of source and copied destination are both mandatory. Run the
            // disk/CPU work on the blocking pool (one install-gate permit holds),
            // never on HTTP worker threads. The result is the already verified
            // exact hash of our immutable fresh staged object; no third duplicate
            // hash until final enrollment/execution rechecks.
            self.set_progress_if_not_cancelled(PackInstallProgress {
                pack_id:def.id.clone(),status:"verifying".into(),current_file:asset.rel_path.clone(),
                active_mirror:"本地缓存核验".into(),files_done:idx,files_total,downloaded_bytes:completed_bytes,
                total_bytes:def.approx_total_bytes.max(completed_bytes),speed_bps:0,
                message:format!("正在核对本地可信资源 {}",asset.rel_path),error:None,
            }, &cancel);
            let manager=self.clone();let task_def=def.clone();let task_asset=asset.clone();let task_dst=dst.clone();let task_cancel=cancel.clone();
            let mut copy_task = tokio::task::spawn_blocking(move||manager.copy_verified_source(&task_def,&task_asset,&task_dst,&task_cancel));
            let copy_res = tokio::select! {
                biased;
                _ = cancel_notify.notified() => None,
                r = &mut copy_task => r.ok().flatten(),
            };
            if let Some((hash,size))=copy_res{
                asset_hash=Some(hash);asset_size=size;
                self.set_progress_if_not_cancelled(PackInstallProgress {
                    pack_id:def.id.clone(),status:"verifying".into(),current_file:asset.rel_path.clone(),
                    active_mirror:"已核验本地组件".into(),files_done:idx,files_total,
                    downloaded_bytes:completed_bytes+asset_size,total_bytes:def.approx_total_bytes.max(completed_bytes+asset_size),
                    speed_bps:0,message:format!("已复用本地可信组件 {}",asset.rel_path),error:None,
                }, &cancel);
            }
            if cancel.load(Ordering::SeqCst){
                self.cleanup_failed_install(&dir,&def,&newly_written_files);
                self.set_progress(PackInstallProgress{pack_id:def.id,status:"cancelled".into(),current_file:String::new(),active_mirror:String::new(),files_done:idx,files_total,downloaded_bytes:completed_bytes,total_bytes:completed_bytes,speed_bps:0,message:"已取消".into(),error:None});
                return;
            }

            if asset_hash.is_none() && restore_from.is_some(){
                last_err="历史本地缓存缺失或发布摘要不匹配；后台核验不会联网，请手动核验安装".into();
            } else if asset_hash.is_none() {
                let probes = self.last_mirror_probes();
                let candidates = build_download_candidates(asset, &cfg, &probes);
                for (mirror_label, url) in &candidates {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    self.set_progress_if_not_cancelled(PackInstallProgress {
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
                    }, &cancel);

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
                            &cancel_notify,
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
                        let skip_reextract = false; // each generation is extracted afresh
                        if !skip_reextract {
                            // A clean sealed generation never overwrites live runtime files.
                            // Preserve current playback while a new pack deploys.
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
                                if cancel.load(Ordering::SeqCst) {
                                    self.cleanup_failed_install(&dir, &def, &newly_written_files);
                                    self.set_progress(PackInstallProgress {
                                        pack_id: def.id, status: "cancelled".into(),
                                        current_file: String::new(), active_mirror: String::new(),
                                        files_done: 0, files_total, downloaded_bytes: 0,
                                        total_bytes: def.approx_total_bytes, speed_bps: 0,
                                        message: "已取消".into(), error: None,
                                    });
                                    return;
                                }
                                tokio::select! {
                                    biased;
                                    _ = cancel_notify.notified() => {
                                        self.cleanup_failed_install(&dir, &def, &newly_written_files);
                                        self.set_progress(PackInstallProgress {
                                            pack_id: def.id, status: "cancelled".into(),
                                            current_file: String::new(), active_mirror: String::new(),
                                            files_done: 0, files_total, downloaded_bytes: 0,
                                            total_bytes: def.approx_total_bytes, speed_bps: 0,
                                            message: "已取消".into(), error: None,
                                        });
                                        return;
                                    }
                                    res = &mut ex_task => break res,
                                    _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                        let secs = ex_started.elapsed().as_secs();
                                        self.set_progress_if_not_cancelled(PackInstallProgress {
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
                                        }, &cancel);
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
                if cancel.load(Ordering::SeqCst) {
                    self.cleanup_failed_install(&dir, &def, &newly_written_files);
                    self.set_progress(PackInstallProgress {
                        pack_id: def.id, status: "cancelled".into(),
                        current_file: String::new(), active_mirror: String::new(),
                        files_done: 0, files_total, downloaded_bytes: 0,
                        total_bytes: def.approx_total_bytes, speed_bps: 0,
                        message: "已取消".into(), error: None,
                    });
                    return;
                }
                tokio::select! {
                    biased;
                    _ = cancel_notify.notified() => {
                        self.cleanup_failed_install(&dir, &def, &newly_written_files);
                        self.set_progress(PackInstallProgress {
                            pack_id: def.id, status: "cancelled".into(),
                            current_file: String::new(), active_mirror: String::new(),
                            files_done: 0, files_total, downloaded_bytes: 0,
                            total_bytes: def.approx_total_bytes, speed_bps: 0,
                            message: "已取消".into(), error: None,
                        });
                        return;
                    }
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
                        self.set_progress_if_not_cancelled(PackInstallProgress {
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
                        }, &cancel);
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

        if def.id=="native-mpv-gpu"||def.id=="shaders-pro"{
            if let Err(e)=Self::write_compiled_shaders(&dir){
                self.set_progress(PackInstallProgress{pack_id:def.id,status:"failed".into(),current_file:String::new(),active_mirror:String::new(),files_done:files_total,files_total,downloaded_bytes:completed_bytes,total_bytes:completed_bytes,speed_bps:0,message:"内置着色器部署失败".into(),error:Some(e)});
                return;
            }
        }

        if def.id=="ai-sr-rife-dml" {
            if def.version!=R73_DML_VERSION{
                self.set_progress(PackInstallProgress{pack_id:def.id,status:"failed".into(),current_file:String::new(),active_mirror:String::new(),files_done:files_total,files_total,downloaded_bytes:completed_bytes,total_bytes:completed_bytes,speed_bps:0,message:"AI运行时版本未获实际验证".into(),error:Some("需要固定R73发布定义".into())});
                return;
            }
            let stage_dir=dir.clone();
            let result=tokio::task::spawn_blocking(move||compose_r73_dml_runtime(&stage_dir)).await.map_err(|e|e.to_string()).and_then(|r|r);
            if let Err(e)=result{
                self.set_progress(PackInstallProgress{pack_id:def.id,status:"failed".into(),current_file:String::new(),active_mirror:String::new(),files_done:files_total,files_total,downloaded_bytes:completed_bytes,total_bytes:completed_bytes,speed_bps:0,message:"R73可信运行目录组装失败".into(),error:Some(e)});
                return;
            }
        } else if def.generate_vpy {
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

        if cancel.load(Ordering::SeqCst) {
            self.cleanup_failed_install(&dir, &def, &newly_written_files);
            return;
        }
        self.set_progress_if_not_cancelled(PackInstallProgress{pack_id:def.id.clone(),status:"verifying".into(),current_file:String::new(),active_mirror:"隔离运行目录".into(),files_done:files_total,files_total,downloaded_bytes:completed_bytes,total_bytes:completed_bytes,speed_bps:0,message:"正在核验运行目录文件".into(),error:None}, &cancel);
        let mgr=self.clone();let task_def=def.clone();let task_dir=dir.clone();let task_cancel=cancel.clone();let prior=restore_from.clone();
        // Await reg_task cleanly rather than detaching it: register_verified_install checks `cancel`
        // atomically under `verified_runtime.write()`, and awaiting prevents `_restore_stage::drop()`
        // from ever deleting a newly promoted active generation directory on a cancellation race.
        let reg_res = tokio::task::spawn_blocking(move||mgr.register_verified_install(&task_def,&task_dir,&task_cancel,prior.as_deref())).await;
        let result = reg_res.map_err(|e|format!("后台核验任务失败: {e}")).and_then(|r|r);
        let promoted_fresh = match result {
            Ok(v) => v,
            Err(e) => {
                let cancelled = cancel.load(Ordering::SeqCst);
                self.set_progress(PackInstallProgress{pack_id:def.id,status:if cancelled{"cancelled"}else{"failed"}.into(),current_file:String::new(),active_mirror:String::new(),files_done:files_total,files_total,downloaded_bytes:completed_bytes,total_bytes:completed_bytes,speed_bps:0,message:if cancelled{"已取消"}else{"运行时可信部署未通过"}.into(),error:if cancelled{None}else{Some(e)}});
                return;
            }
        };
        if cancel.load(Ordering::SeqCst) {
            // If cancel arrived immediately after register_verified_install committed, keep the
            // sealed directory intact if promoted_fresh (never delete an active generation).
            if promoted_fresh {
                std::mem::forget(stage_guard);
            }
            return;
        }
        // If `fresh` was promoted as the new active generation (e.g. bundled .vpy scripts upgraded),
        // disarm the staging cleanup guard so the newly sealed directory is kept on disk!
        if promoted_fresh {
            std::mem::forget(stage_guard);
        }
        self.set_progress_if_not_cancelled(PackInstallProgress {
            pack_id: def.id.clone(),
            status: "completed".into(),
            current_file: String::new(),
            active_mirror: "已完成 SHA-256 校验".into(),
            files_done: files_total,
            files_total,
            downloaded_bytes: completed_bytes,
            total_bytes: completed_bytes,
            speed_bps: 0,
            message: format!("{} 已核验并启用", def.name),
            error: None,
        }, &cancel);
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
        cancel_notify: &Arc<tokio::sync::Notify>,
    ) -> Result<(String, u64), String> {
        const MAX_RESUME_RETRIES: usize = 3;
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

            let send_res = tokio::select! {
                biased;
                _ = cancel_notify.notified() => return Err("已取消".into()),
                r = req.send() => r,
            };
            let resp = match send_res {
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
                        tokio::select! {
                            biased;
                            _ = cancel_notify.notified() => return Err("已取消".into()),
                            _ = tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))) => {}
                        }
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

            loop {
                let next_item = tokio::select! {
                    biased;
                    _ = cancel_notify.notified() => {
                        let _ = file.flush().await;
                        drop(file);
                        return Err("已取消".into());
                    }
                    item = stream.next() => item,
                };
                let Some(chunk_res) = next_item else { break; };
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
                    self.set_progress_if_not_cancelled(PackInstallProgress {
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
                    }, cancel);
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
            && !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            && !upper.strip_prefix("COM").or_else(|| upper.strip_prefix("LPT"))
                .is_some_and(|suffix| matches!(suffix, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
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

fn official_pack_host(host:&str)->bool{
    let h=host.to_ascii_lowercase();
    matches!(h.as_str(),"github.com"|"raw.githubusercontent.com"|"release-assets.githubusercontent.com"|"objects.githubusercontent.com"|"www.python.org"|"python.org"|"huggingface.co")
        ||h.ends_with(".hf.co")||h.ends_with(".xethub.hf.co")
}
fn allowed_download_host(host:&str)->bool{
    if official_pack_host(host) { return true; }
    let h=host.to_ascii_lowercase();
    matches!(h.as_str(),
        "cdn.jsdelivr.net"|"fastly.jsdelivr.net"|"testingcf.jsdelivr.net"|
        "gh-proxy.com"|"ghfast.top"|"hf-mirror.com"|
        "cdn-lfs.hf.co"|"cdn-lfs-us-1.hf.co"|"cdn-lfs-eu-1.hf.co"|"cas-bridge.xethub.hf.co"
    ) || h.ends_with(".hf-mirror.com") || h.ends_with(".jsdelivr.net") || h.ends_with(".githubusercontent.com")
}
fn is_safe_pack_mirror_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("https://") && crate::media_security::safe_http_url(trimmed, false)
}

fn sanitize_public_https_mirror(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let sample = if trimmed.contains("{url}") {
        trimmed.replace("{url}", "https://github.com/example/repo")
    } else {
        trimmed.to_string()
    };
    if is_safe_pack_mirror_url(&sample) {
        trimmed.to_string()
    } else {
        String::new()
    }
}

fn build_download_candidates(asset:&PackAssetSpec, cfg:&PackDownloadConfig, probes:&[MirrorProbeResult])->Vec<(String,String)>{
    let official = trusted_asset_urls(asset);
    let Some((_, official_url)) = official.first() else { return Vec::new(); };
    let mut routes: Vec<(String, String, String)> = Vec::new(); // (route_id, label, url)

    if let AssetSourceKind::GithubRepoFile = asset.source_kind {
        if let Some((repo, tail)) = asset.source_spec.split_once('@') {
            if let Some((rev, file)) = tail.split_once('/') {
                routes.push(("jsdelivr_cdn".into(), "jsDelivr 全球节点".into(), format!("https://cdn.jsdelivr.net/gh/{repo}@{rev}/{file}")));
                routes.push(("jsdelivr_fastly".into(), "jsDelivr Fastly".into(), format!("https://fastly.jsdelivr.net/gh/{repo}@{rev}/{file}")));
                routes.push(("jsdelivr_cf".into(), "jsDelivr Cloudflare".into(), format!("https://testingcf.jsdelivr.net/gh/{repo}@{rev}/{file}")));
            }
        }
        if !cfg.custom_github_mirror.is_empty() {
            let m = cfg.custom_github_mirror.trim();
            let u = if m.contains("{url}") { m.replace("{url}", official_url) } else { format!("{}{}", m.trim_end_matches('/'), format!("/{official_url}")) };
            if is_safe_pack_mirror_url(&u) {
                routes.push(("custom".into(), "自定义 GitHub 镜像".into(), u));
            }
        }
        routes.push(("gh_proxy".into(), "GH-Proxy 国内加速".into(), format!("https://gh-proxy.com/{official_url}")));
        routes.push(("official".into(), "GitHub 官方直连".into(), official_url.clone()));
    } else if official_url.starts_with("https://github.com/") {
        if !cfg.custom_github_mirror.is_empty() {
            let m = cfg.custom_github_mirror.trim();
            let u = if m.contains("{url}") { m.replace("{url}", official_url) } else { format!("{}/{}", m.trim_end_matches('/'), official_url) };
            if is_safe_pack_mirror_url(&u) {
                routes.push(("custom".into(), "自定义 GitHub 镜像".into(), u));
            }
        }
        routes.push(("gh_proxy".into(), "GH-Proxy 国内加速".into(), format!("https://gh-proxy.com/{official_url}")));
        routes.push(("official".into(), "GitHub 官方直连".into(), official_url.clone()));
    } else if official_url.starts_with("https://huggingface.co/") {
        if !cfg.custom_hf_mirror.is_empty() {
            let base = cfg.custom_hf_mirror.trim().trim_end_matches('/');
            let u = official_url.replacen("https://huggingface.co", base, 1);
            if is_safe_pack_mirror_url(&u) {
                routes.push(("custom".into(), "自定义 HF 镜像".into(), u));
            }
        }
        routes.push(("hf_mirror".into(), "HF-Mirror 国内镜像".into(), official_url.replacen("https://huggingface.co", "https://hf-mirror.com", 1)));
        routes.push(("official".into(), "HuggingFace 官方直连".into(), official_url.clone()));
    } else {
        routes.push(("official".into(), "官方固定发布源".into(), official_url.clone()));
    }

    // Order by user's preferred mirror or lowest probed latency; always retain official as fallback.
    let pref = cfg.preferred_mirror.trim();
    let latency_of = |id: &str| -> u64 {
        probes.iter().find(|p| p.id == id && p.ok).and_then(|p| p.latency_ms).unwrap_or(u64::MAX / 2)
    };
    routes.sort_by_key(|(id, _, _)| {
        if pref != "auto" && id == pref { (0u8, 0u64) }
        else if id == "custom" && pref == "custom" { (0u8, 0u64) }
        else if pref == "auto" { (1u8, latency_of(id)) }
        else if id == "official" { (3u8, latency_of(id)) }
        else { (2u8, latency_of(id)) }
    });
    routes.into_iter().map(|(_, label, url)| (label, url)).collect()
}
fn trusted_asset_urls(asset:&PackAssetSpec)->Vec<(String,String)>{
    let url=match asset.source_kind{
        AssetSourceKind::GithubRepoFile=>{
            let Some((repo,tail))=asset.source_spec.split_once('@')else{return Vec::new();};
            let Some((rev,file))=tail.split_once('/')else{return Vec::new();};
            if rev.len()!=40||!rev.bytes().all(|b|b.is_ascii_hexdigit())||repo.split('/').count()!=2||file.is_empty(){
                return Vec::new();
            }
            format!("https://raw.githubusercontent.com/{repo}/{rev}/{file}")
        }
        AssetSourceKind::DirectUrl=>asset.source_spec.clone(),
        // This legacy format resolves mutable main. Use a fixed-commit
        // HTTPS DirectUrl with upstream LFS SHA-256 for approved model assets.
        AssetSourceKind::HuggingFaceFile=>return Vec::new(),
    };
    let Ok(parsed)=reqwest::Url::parse(&url)else{return Vec::new();};
    let Some(host)=parsed.host_str()else{return Vec::new();};
    if parsed.scheme()!="https"||!official_pack_host(host)||!parsed.username().is_empty()||parsed.password().is_some()
        ||parsed.query().is_some()||parsed.fragment().is_some()||parsed.path().contains("/latest/")
        ||parsed.path().contains("/resolve/main/")||parsed.path().contains("/resolve/master/"){
        return Vec::new();
    }
    vec![("官方固定发布源".into(),url)]
}

fn validate_trusted_definition(def: &PackDefinition) -> Result<(), String> {
    if def.id=="ai-sr-rife-dml"&&!cfg!(target_os="windows"){return Err("R73 DirectML 仅用于 Windows 桌面可选扩展".into());}
    validate_definition_paths(def)?;
    for asset in &def.assets {
        if !asset.expected_sha256.as_deref().is_some_and(valid_sha256) {
            return Err(format!("资源 {} 缺少独立可信 SHA-256；已阻止新安装/更新，现有文件仅标为未验证", asset.rel_path));
        }
        if trusted_asset_urls(asset).is_empty(){return Err(format!("资源 {} 缺少官方 HTTPS 固定发布地址",asset.rel_path));}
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

struct OwnedRestoreStage{path:PathBuf,parent:PathBuf}
impl Drop for OwnedRestoreStage{
    fn drop(&mut self){
        if self.path.parent()!=Some(self.parent.as_path()){return;}
        let Ok(m)=std::fs::symlink_metadata(&self.path)else{return;};
        if !m.is_dir()||unsafe_link(&m){return;}
        let Ok(target)=self.path.canonicalize()else{return;};
        let Ok(parent)=self.parent.canonicalize()else{return;};
        if target.parent()!=Some(parent.as_path()){return;}
        clear_readonly_recursive(&target);
        let _=std::fs::remove_dir_all(&target);
    }
}

fn clear_readonly_recursive(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if unsafe_link(&meta) { return; }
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

const ARCHIVE_MEMBER_LIMIT: usize = 100_000;
const ARCHIVE_FILE_LIMIT: u64 = 8 * 1024 * 1024 * 1024;
const ARCHIVE_TOTAL_LIMIT: u64 = 24 * 1024 * 1024 * 1024;

#[derive(Debug, Default)]
struct ArchiveManifest {
    files: std::collections::BTreeMap<String, u64>,
    dirs: std::collections::BTreeSet<String>,
}

fn archive_rows(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    // Do not trim actual names: reject unsafe whitespace/path bytes, not decode locale text.
    bytes.strip_suffix(b"\n").unwrap_or(bytes).split(|b| *b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

fn archive_detail_size(prefix: &[u8]) -> Result<u64, String> {
    // BSD tar on Windows prints locale-dependent date bytes (e.g. GBK 月).
    // GNU/BSD numeric fields are ASCII. ONLY decode the unambiguously selected size token.
    let mut tokens = prefix.split(|b| b.is_ascii_whitespace()).filter(|v| !v.is_empty());
    let mode = tokens.next().ok_or("缺少归档成员类型")?;
    if mode.len() < 10 || !matches!(mode[0], b'-' | b'd') {
        return Err("归档包含非普通文件/目录条目，禁止部署".into());
    }
    let second = tokens.next().ok_or("缺少归档成员属性")?;
    let size = if second.contains(&b'/') { // GNU tar: mode owner/group size ...
        tokens.next()
    } else { // BSD tar: mode links owner group size ...
        if second.is_empty() || !second.iter().all(u8::is_ascii_digit) {
            return Err("无法确认归档成员清单格式".into());
        }
        tokens.nth(2)
    }.ok_or("缺少归档成员大小")?;
    if size.is_empty() || !size.iter().all(u8::is_ascii_digit) {
        return Err("归档成员大小格式无效".into());
    }
    let size = std::str::from_utf8(size).map_err(|_| "归档成员大小编码无效")?
        .parse::<u64>().map_err(|_| "归档成员大小超出限制")?;
    if size > ARCHIVE_FILE_LIMIT { return Err("归档单个文件超出大小限制".into()); }
    Ok(size)
}

fn validate_archive_listing(names: &str, detail: &[u8]) -> Result<ArchiveManifest, String> {
    let mut manifest = ArchiveManifest::default();
    let mut canonical = std::collections::BTreeMap::<String, String>::new();
    let mut explicit = std::collections::BTreeSet::<String>::new();
    let mut detail_rows = archive_rows(detail);
    let mut total = 0u64;
    for (index, raw_bytes) in archive_rows(names.as_bytes()).enumerate() {
        if index >= ARCHIVE_MEMBER_LIMIT { return Err("归档条目超过限制".into()); }
        let row = detail_rows.next().ok_or("归档详细清单条目不一致")?;
        let prefix = row.strip_suffix(raw_bytes).ok_or("归档详细清单成员不一致")?;
        if raw_bytes.is_empty() || !prefix.last().is_some_and(u8::is_ascii_whitespace) {
            return Err("归档详细清单路径边界无效".into());
        }
        let kind = row.first().copied();
        if !matches!(kind, Some(b'-' | b'd')) {
            return Err("归档包含非普通文件/目录条目，禁止部署".into());
        }
        let size = archive_detail_size(prefix)?;
        let raw = std::str::from_utf8(raw_bytes).map_err(|_| "归档清单包含非 UTF-8 路径")?;
        let mut name = raw;
        while let Some(relative) = name.strip_prefix("./") { name = relative; }
        let trailing_slash = name.ends_with('/');
        if trailing_slash { name = name.strip_suffix('/').unwrap_or(name); }
        if (name == "." || name.is_empty()) && kind == Some(b'd') &&
            matches!(raw, "." | "./") {
            if !explicit.insert(String::new()) { return Err("归档包含重复根目录".into()); }
            continue;
        }
        if !safe_relative_path(name) || (trailing_slash && kind != Some(b'd')) {
            return Err("归档包含不安全路径".into());
        }
        if !explicit.insert(name.to_uppercase()) {
            return Err("归档包含重复或大小写冲突的成员".into());
        }
        for (offset, ch) in name.char_indices() {
            if ch != '/' { continue; }
            let parent = &name[..offset];
            let previous = canonical.insert(parent.to_uppercase(), parent.to_string());
            if previous.is_some_and(|v| v != parent) || manifest.files.contains_key(parent) {
                return Err("归档包含冲突的父目录".into());
            }
            manifest.dirs.insert(parent.to_string());
            if manifest.dirs.len() + manifest.files.len() > ARCHIVE_MEMBER_LIMIT {
                return Err("归档目录展开超过条目限制".into());
            }
        }
        let previous = canonical.insert(name.to_uppercase(), name.to_string());
        if previous.is_some_and(|v| v != name) { return Err("归档包含大小写冲突的成员".into()); }
        match kind {
            Some(b'd') => {
                if manifest.files.contains_key(name) { return Err("归档目录与文件冲突".into()); }
                manifest.dirs.insert(name.to_string());
            }
            Some(b'-') => {
                if manifest.dirs.contains(name) { return Err("归档文件与目录冲突".into()); }
                total = total.checked_add(size).ok_or("归档总大小溢出")?;
                if total > ARCHIVE_TOTAL_LIMIT { return Err("归档解压大小超过限制".into()); }
                manifest.files.insert(name.to_string(), size);
            }
            _ => unreachable!(),
        }
        if manifest.dirs.len() + manifest.files.len() > ARCHIVE_MEMBER_LIMIT {
            return Err("归档目录展开超过条目限制".into());
        }
    }
    if detail_rows.next().is_some() || manifest.files.is_empty() {
        return Err("归档详细清单条目不一致或没有可部署文件".into());
    }
    Ok(manifest)
}

fn verify_extracted_archive(stage: &Path, expected: &ArchiveManifest) -> Result<(), String> {
    let stage_meta = std::fs::symlink_metadata(stage).map_err(|e| e.to_string())?;
    if unsafe_link(&stage_meta) || !stage_meta.is_dir() { return Err("解压目录不可信".into()); }
    let mut actual = ArchiveManifest::default();
    let mut stack = vec![(stage.to_path_buf(), String::new())];
    while let Some((path, prefix)) = stack.pop() {
        for entry in std::fs::read_dir(&path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().into_string().map_err(|_| "解压路径编码无效")?;
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if !safe_relative_path(&rel) { return Err("解压路径不安全".into()); }
            let meta = std::fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if unsafe_link(&meta) { return Err("解压结果中发现文件系统链接".into()); }
            if meta.is_dir() && expected.dirs.contains(&rel) {
                actual.dirs.insert(rel.clone());
                stack.push((entry.path(), rel));
            } else if meta.is_file() && expected.files.get(&rel) == Some(&meta.len()) {
                actual.files.insert(rel, meta.len());
            } else { return Err("解压结果超出归档清单或大小不匹配".into()); }
            if actual.dirs.len() + actual.files.len() > ARCHIVE_MEMBER_LIMIT {
                return Err("解压结果条目超过限制".into());
            }
        }
    }
    if actual.files != expected.files || actual.dirs != expected.dirs {
        return Err("解压结果缺少预期成员".into());
    }
    Ok(())
}

fn trusted_system_tar()->Result<PathBuf,String>{
    #[cfg(windows)]
    let path=crate::pack_runtime_trust::trusted_os_search_dirs()?.into_iter().next()
        .ok_or("系统 tar 路径不可用")?.join("tar.exe");
    #[cfg(not(windows))]
    let path=PathBuf::from("/usr/bin/tar");
    let m=std::fs::symlink_metadata(&path).map_err(|e|format!("系统 tar 不可用: {e}"))?;
    if !m.is_file()||unsafe_link(&m){return Err("系统 tar 路径不可信".into());}
    Ok(path)
}
fn archive_list(archive: &Path, mode: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::process::Stdio;
    let tool=trusted_system_tar()?;let mut command=crate::pack_runtime_trust::verified_tool_command(&tool)?;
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
    Ok(out)
}

fn extract_archive_to(archive_path: &Path, target_dir: &Path) -> Result<(), String> {
    let names = String::from_utf8(archive_list(archive_path, "-tf")?)
        .map_err(|_| "归档清单包含非 UTF-8 路径")?;
    let detail = archive_list(archive_path, "-tvf")?;
    let expected = validate_archive_listing(&names, &detail)?;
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
    std::fs::create_dir(&stage_dir).map_err(|e| format!("创建临时解压目录失败: {e}"))?;

    let tool=trusted_system_tar()?;let mut cmd=crate::pack_runtime_trust::verified_tool_command(&tool)?;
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
        Ok(_) => verify_extracted_archive(&stage_dir, &expected).and_then(|()| {
            clear_readonly_recursive(&stage_dir);
            merge_dir_safely(&stage_dir, target_dir)
        }),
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
    } else if pack_id == "ffmpeg-core" || pack_id == "whisper-ai-sub" {
        // Keep the verified publisher archive layout exactly once. Executable
        // lookup uses its unique sealed nested path and rechecks the actual
        // sibling execution directory. Never duplicate PE/DLLs into another bin.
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
    } else if pack_id == "ai-sr-rife-dml" {
        // Compose the exact R73 input manifests only after all publisher assets pass.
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
pub const ARTCNN_DML_ASSETS:[(&str,&str);2]=[
    ("models/ArtCNN_C4F16.onnx","scripts/artcnn_dml_c4f16.vpy"),
    ("models/ArtCNN_C4F32.onnx","scripts/artcnn_dml_c4f32.vpy"),
];
pub fn artcnn_dml_id(s:&str)->Option<usize>{match s{"artcnn_dml_c4f16"=>Some(0),"artcnn_dml_c4f32"=>Some(1),_=>None}}
pub const R73_DML_VERSION:&str="4.2-r73-dml-apisr-span-rife-artcnn-win";
const R73_WHEEL:&str="r73-inputs/r73/wheel/vapoursynth-73-cp312-abi3-win_amd64.whl";
const R73_WHEEL_SHA256:&str="f1aa9cf4d015856c1f2f42a22a9d321e02127bc78291c50e193611f91a4747b0";
#[derive(Deserialize)]
struct DerivedR73File{from:String,to:String,sha256:String,bytes:u64}

// The small, independently checked derived models are compiled into Windows
// only, and deployed only on an explicitly requested enhancer-pack install.
// iOS/Android/macOS do not embed these weights or offer a Windows DML install.
#[cfg(target_os="windows")]
fn compiled_r73_derived_payloads()->Result<Vec<(PathBuf,Vec<u8>,&'static str)>,String>{
    let values:&[(&str,&[u8],bool,&str)]=&[
        ("models/span_nomosuni_x2_fp32.onnx",include_bytes!("../../../assets/models/windows-r73/span_nomosuni_x2_fp32.onnx").as_slice(),false,"81355ea6ffaae853582a5afc4c9f20ad4628ecc562e6ab6a6a9335b943aca7a6"),
        ("vapoursynth/vs-plugins/models/rife_v2/rife_v4.25_lite.onnx",include_bytes!("../../../assets/models/windows-r73/rife_v4.25_lite.onnx").as_slice(),false,"3c70afd31871bc8c86c14c298fdedbad53ab2b1ebdb83b33ac357b327ab4f647"),
        ("vapoursynth/licenses/BIRO-DERIVED-MODEL-PROVENANCE.json",include_bytes!("../../../assets/models/windows-r73/BIRO-DERIVED-MODEL-PROVENANCE.json").as_slice(),true,"ac8c700bafbfa8408b4aaf701c63ac6b3925f1a03e524cfc3b8058a904b03d1d"),
        ("vapoursynth/licenses/RIFE-MIT-LICENSE.txt",include_bytes!("../../../assets/models/windows-r73/RIFE-MIT-LICENSE.txt").as_slice(),true,"7932fb49341512b959b1744a6d9cbb39e5a1ec89da438a34d0454d5d8df9fecd"),
        ("vapoursynth/licenses/SPAN-CC-BY-4.0-NOTICE.txt",include_bytes!("../../../assets/models/windows-r73/SPAN-CC-BY-4.0-NOTICE.txt").as_slice(),true,"91f3c5dc5f27be9e669628406929cf32f76d10b846a1712ce610798dedd0859d"),
    ];
    let mut result=Vec::with_capacity(values.len());
    for (relative,raw,normalize_lf,expected) in values{
        let data = if *normalize_lf {
            String::from_utf8_lossy(raw).replace("\r\n", "\n").into_bytes()
        } else {
            raw.to_vec()
        };
        let actual = hex::encode(Sha256::digest(&data));
        if !valid_sha256(expected)||actual!=*expected{return Err(format!("内置派生模型或许可证固定摘要不符: {relative} (len={}, actual={actual}, expected={expected})", data.len()));}
        result.push((PathBuf::from(relative),data,*expected));
    }
    Ok(result)
}
#[cfg(not(target_os="windows"))]
fn compiled_r73_derived_payloads()->Result<Vec<(PathBuf,Vec<u8>,&'static str)>,String>{
    Err("R73 派生模型仅用于 Windows 桌面".into())
}
fn write_r73_derived_payloads(pack_root:&Path)->Result<(),String>{
    use std::io::Write;
    for (relative,data,hash) in compiled_r73_derived_payloads()?{
        let dst=scoped_install_path(pack_root,relative.to_str().ok_or("派生模型路径编码无效")?)?;
        if let Some(parent)=dst.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;}
        let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&dst).map_err(|e|e.to_string())?;
        file.write_all(&data).map_err(|e|e.to_string())?;file.sync_all().map_err(|e|e.to_string())?;drop(file);
        if !verify_pack_sha256(&dst,hash).unwrap_or(false){return Err("派生模型/许可部署后摘要不符".into());}
    }
    Ok(())
}

fn compose_r73_dml_runtime(pack_root:&Path)->Result<(),String>{
    // All top-level downloads were checked against independent publisher pins,
    // and extracted in separate fresh subtrees. The nested wheel and each
    // exact derived runtime member are independently checked again here.
    let source=pack_root.join("r73-inputs");
    let target=pack_root.join("vapoursynth");
    if target.exists(){return Err("R73部署目标非空，拒绝合并既有运行目录".into());}
    let wheel=scoped_install_path(pack_root,R73_WHEEL)?;
    if !verify_pack_sha256(&wheel,R73_WHEEL_SHA256).unwrap_or(false){
        return Err("R73嵌套ABI3 wheel摘要与官方固定归档不符".into());
    }
    extract_archive_to(&wheel,&source.join("wheel"))?;
    let entries:Vec<DerivedR73File>=serde_json::from_str(include_str!("vpy/r73_runtime_layout.json"))
        .map_err(|e|format!("内置R73派生清单无效: {e}"))?;
    if entries.is_empty()||entries.len()>128{return Err("R73派生清单数量无效".into());}
    std::fs::create_dir(&target).map_err(|e|e.to_string())?;
    let mut destinations=std::collections::HashSet::new();
    for entry in entries{
        if !entry.to.starts_with("vapoursynth/")||!valid_sha256(&entry.sha256)||!destinations.insert(entry.to.to_uppercase()){
            return Err("R73派生清单包含不安全或重复目标".into());
        }
        let src=scoped_install_path(pack_root,&entry.from)?;
        let dst=scoped_install_path(pack_root,&entry.to)?;
        let m=std::fs::symlink_metadata(&src).map_err(|e|e.to_string())?;
        if !m.is_file()||unsafe_link(&m)||m.len()!=entry.bytes||!verify_pack_sha256(&src,&entry.sha256).unwrap_or(false){
            return Err(format!("R73派生成员来源校验失败: {}",entry.from));
        }
        if let Some(parent)=dst.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;}
        if dst.exists(){return Err("R73派生目标冲突".into());}
        std::fs::copy(&src,&dst).map_err(|e|e.to_string())?;
        if !verify_pack_sha256(&dst,&entry.sha256).unwrap_or(false){return Err("R73派生成员复制后摘要不符".into());}
    }
    // Match tested embedded Python isolation, no pip, no registry, no user site.
    std::fs::write(target.join("python312._pth"),b"python312.zip\r\n.\r\nLib\\site-packages\r\n").map_err(|e|e.to_string())?;
    std::fs::create_dir_all(target.join("vs-coreplugins")).map_err(|e|e.to_string())?;
    std::fs::create_dir_all(target.join("vs-plugins")).map_err(|e|e.to_string())?;
    std::fs::create_dir_all(target.join("licenses")).map_err(|e|e.to_string())?;
    std::fs::write(target.join("licenses/vs-mlrt-GPL3.txt"),include_bytes!("vpy/vsmlrt-GPL3.txt")).map_err(|e|e.to_string())?;
    std::fs::write(target.join("licenses/BIRO_MODEL_PROVENANCE.txt"),concat!(
        "APISR x2: Xenova/2x_APISR_RRDB_GAN_generator-onnx commit 6361f81701564a71fe9aed63b1f1a150e0340e8f, upstream model card GPL-3.0 (FLOAT32 pixel_values input, internal FP16 model).\n",
        "RIFE4.26 Heavy: AmusementClub/vs-mlrt external-models fixed archive, Practical-RIFE original models MIT, both rife/rife_v2 versions. Not RIFE4.25 Lite.\n",
        "VapourSynth R73 LGPL; Python3.12.10 PSF; VSORT v15.16 GPL3 with ORT/DirectML dependencies. Downloaded publisher assets remain individually licensed; no unknown CUDA provider, no AnimeJaNai NC model in general pack.\n"
    )).map_err(|e|e.to_string())?;
    let scripts=pack_root.join("scripts");
    std::fs::write(scripts.join("sr_l4_apisr.vpy"),generate_r73_l4_vpy(pack_root)).map_err(|e|e.to_string())?;
    std::fs::write(scripts.join("rife_v4_26_heavy.vpy"),generate_r73_heavy_vpy(pack_root)).map_err(|e|e.to_string())?;
    write_r73_derived_payloads(pack_root)?;
    for (model,script) in ARTCNN_DML_ASSETS{
        let name=Path::new(model).file_name().and_then(|n|n.to_str()).ok_or("ArtCNN model name")?;
        let pack=serde_json::to_string(&pack_root.to_string_lossy().replace('\\',"/")).map_err(|e|e.to_string())?;
        let code=include_str!("vpy/artcnn_luma_r73.vpy").replace("__PACK_DIR_JSON__",&pack)
            .replace("__MODEL_NAME_JSON__",&serde_json::to_string(name).map_err(|e|e.to_string())?);
        std::fs::write(scoped_install_path(pack_root,script)?,code).map_err(|e|e.to_string())?;
    }
    std::fs::write(scripts.join("sr_l4_span_nomosuni.vpy"),generate_r73_span_vpy(pack_root)).map_err(|e|e.to_string())?;
    std::fs::write(scripts.join("rife_v4_25_lite.vpy"),generate_r73_lite_vpy(pack_root)).map_err(|e|e.to_string())?;
    // Drop only the explicitly owned temporary input subtree inside this
    // generation after canonical-path containment, never older user caches.
    let verified_source=source.canonicalize().map_err(|e|e.to_string())?;
    let verified_root=pack_root.canonicalize().map_err(|e|e.to_string())?;
    if verified_source.parent()!=Some(verified_root.as_path())||unsafe_link(&std::fs::symlink_metadata(&source).map_err(|e|e.to_string())?){
        return Err("R73临时归档目录范围不符".into());
    }
    clear_readonly_recursive(&verified_source);
    std::fs::remove_dir_all(verified_source).map_err(|e|format!("清理本次R73派生临时目录失败: {e}"))?;
    Ok(())
}

fn generate_r73_lite_vpy(root:&Path)->String{
    let pack=root.to_string_lossy().replace('\\',"/");
    // Exact packed third-party adapter requires default VSMLRT input and explicit v2
    // path; external pad128, full flow only. The existing Heavy script is unchanged.
    include_str!("vpy/rife_r73_selectable.vpy")
        .replace("__PACK_DIR_JSON__",&serde_json::to_string(&pack).expect("pack path"))
        .replace("__RIFE_MODEL_JSON__","\"v4_25_lite\"")
        .replace("__RIFE_FLOW_SCALE__","1.0")
        .replace("(64 - w % 64) % 64","(128 - w % 128) % 128")
        .replace("(64 - h % 64) % 64","(128 - h % 128) % 128")
        .replace("video_player=True)","video_player=True, _implementation=2)")
}
fn generate_r73_span_vpy(root:&Path)->String{
    let pack=root.to_string_lossy().replace('\\',"/");
    include_str!("vpy/l4_sr_r73.vpy")
        .replace("__PACK_DIR_JSON__",&serde_json::to_string(&pack).expect("pack path"))
        .replace("__MODEL_FILENAME_JSON__","\"span_nomosuni_x2_fp32.onnx\"")
        .replace("__LABEL__","Phips NomosUni SPAN x2 (Biro derived ONNX, CC BY 4.0)")
}
fn generate_r73_heavy_vpy(root:&Path)->String{
    let pack=root.to_string_lossy().replace('\\',"/");
    include_str!("vpy/rife_r73_selectable.vpy")
        .replace("__PACK_DIR_JSON__",&serde_json::to_string(&pack).expect("pack path"))
        .replace("__RIFE_MODEL_JSON__","\"v4_26_heavy\"")
        .replace("__RIFE_FLOW_SCALE__","1.0")
}
fn generate_r73_l4_vpy(root:&Path)->String{
    let pack=root.to_string_lossy().replace('\\',"/");
    include_str!("vpy/l4_sr_r73.vpy")
        .replace("__PACK_DIR_JSON__",&serde_json::to_string(&pack).expect("pack path"))
        .replace("__MODEL_FILENAME_JSON__","\"apisr_rrdb_gan_x2_fp16.onnx\"")
        .replace("__LABEL__","APISR RRDB-GAN x2")
}

fn normalize_vapoursynth_layout(pack_root: &Path) {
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
            description: "内置 mpv GPU-Next 硬解内核与 Anime4K / ArtCNN / FSR 着色器，启用后解锁影院与动漫超分。".into(),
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
                    expected_sha256: Some("2d89a9d53a96156c6c9f9653073260bd20355e55a28d743c1a715aebcb7bca56".into()),
                    extract_to: Some("mpv".into()),
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Clamp_Highlights.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Restore/Anime4K_Clamp_Highlights.glsl".into(),
                    approx_bytes: 1_300,
                    min_bytes: 400,
                    expected_sha256: Some("a2a9bf7fbc1d75d09660ca2e701e4d7fb0cf5457b94da47e1825032fa2b3671a".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Restore_CNN_S.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Restore/Anime4K_Restore_CNN_S.glsl".into(),
                    approx_bytes: 4_800,
                    min_bytes: 1_500,
                    expected_sha256: Some("97c24dc370ab300c108bfaa09db7f175aeff343674842c299cf3940a3d330427".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Restore_CNN_M.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Restore/Anime4K_Restore_CNN_M.glsl".into(),
                    approx_bytes: 10_300,
                    min_bytes: 4_000,
                    expected_sha256: Some("67ea3ed26539e8de3b7d307688535d2ff17e8d147e11dda0247da7770dbecf41".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Restore_CNN_L.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Restore/Anime4K_Restore_CNN_L.glsl".into(),
                    approx_bytes: 22_800,
                    min_bytes: 8_000,
                    expected_sha256: Some("d6efe215e6ee8af1ec560478a91afc1df83fac4ba43b2c806ee61ca2267ed674".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Upscale_CNN_x2_S.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Upscale/Anime4K_Upscale_CNN_x2_S.glsl".into(),
                    approx_bytes: 5_200,
                    min_bytes: 1_500,
                    expected_sha256: Some("4c53ec2e287908f7ee7bcb266b0170421626d663576468b7d7dafc62962649a4".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Upscale_CNN_x2_M.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Upscale/Anime4K_Upscale_CNN_x2_M.glsl".into(),
                    approx_bytes: 12_400,
                    min_bytes: 4_000,
                    expected_sha256: Some("716e02098a68f0d648761f2b96b4dd139e1cb09b174bb369fca3aa34328fff7e".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/Anime4K_Upscale_CNN_x2_L.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Upscale/Anime4K_Upscale_CNN_x2_L.glsl".into(),
                    approx_bytes: 23_800,
                    min_bytes: 8_000,
                    expected_sha256: Some("db1fedf7be82f6fd9034e6bf39b64daf2b7576988bb584ec38f24f5236b1cd97".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/ArtCNN_C4F16.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/ArtCNN_C4F16.glsl".into(),
                    approx_bytes: 52_000,
                    min_bytes: 10_000,
                    expected_sha256: Some("03d0b3d31cb82c898a94a46663021a3e8f02c5a21d69c5cfdf0208de4bfd453e".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "shaders/ArtCNN_C4F32.glsl".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/ArtCNN_C4F32.glsl".into(),
                    approx_bytes: 138_000,
                    min_bytes: 20_000,
                    expected_sha256: Some("f773bce6cf5fe7e5e5d599a695edd40df5cd7a20c3d08c4d164d07591d5bead3".into()),
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "ai-sr-rife-dml".into(),
            name: "AI 超分与补帧包（R73 / APISR / SPAN / RIFE）".into(),
            version: R73_DML_VERSION.into(),
            category: "AI 超分补帧".into(),
            description: "包含 VapourSynth DirectML、SPAN ×2、APISR ×2、ArtCNN ONNX 与 RIFE 4.25/4.26 60帧补帧模型。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 4096,
            approx_total_bytes: 114521118,
            generate_vpy: true,
            assets: vec![
                PackAssetSpec {
                    rel_path: "models/ArtCNN_C4F16.onnx".into(), source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@0837e5326e710f49e2ab0a8d995da0708047442e/ONNX/ArtCNN_C4F16.onnx".into(),
                    approx_bytes:51559, min_bytes:51559,expected_sha256:Some("7a6436299b8c757dbb7084ac39a25c310db1941133e73d1ee3e74c8b3bddc1ca".into()),extract_to:None,
                },
                PackAssetSpec {
                    rel_path: "models/ArtCNN_C4F32.onnx".into(), source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@0837e5326e710f49e2ab0a8d995da0708047442e/ONNX/ArtCNN_C4F32.onnx".into(),
                    approx_bytes:193085, min_bytes:193085,expected_sha256:Some("b1a1130469a0538d4484fc3d6ca39854ef3906a3a01df8799997b6ed0408f6ea".into()),extract_to:None,
                },
                PackAssetSpec {
                    rel_path: "licenses/ArtCNN-MIT.txt".into(), source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "Artoriuz/ArtCNN@0837e5326e710f49e2ab0a8d995da0708047442e/LICENSE".into(),
                    approx_bytes:1075, min_bytes:1075,expected_sha256:Some("285055c4b8b8bcb891685ca9cc6047baf25a8c1cf56e8ab2cbcdecaea0437c0b".into()),extract_to:None,
                },
                PackAssetSpec {
                    rel_path: "downloads/python-3.12.10-embed-amd64.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip".into(),
                    approx_bytes: 11133606,
                    min_bytes: 5000000,
                    expected_sha256: Some("4acbed6dd1c744b0376e3b1cf57ce906f9dc9e95e68824584c8099a63025a3c3".into()),
                    extract_to: Some("r73-inputs/python".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/VapourSynth64-Portable-R73.zip".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/vapoursynth/vapoursynth/releases/download/R73/VapourSynth64-Portable-R73.zip".into(),
                    approx_bytes: 13580181,
                    min_bytes: 5000000,
                    expected_sha256: Some("3326f10d0fdcdec45649a474cbc9810795ab3da422634d0f134bca6089afbb91".into()),
                    extract_to: Some("r73-inputs/r73".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/VSORT-Windows-x64.v15.16.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/VSORT-Windows-x64.v15.16.7z".into(),
                    approx_bytes: 59149293,
                    min_bytes: 5000000,
                    expected_sha256: Some("cf515d852b5b61445ddedc53d4275a372d71edbed7ba7a2c64c8c3fbb5e95a89".into()),
                    extract_to: Some("r73-inputs/vsort".into()),
                },
                PackAssetSpec {
                    rel_path: "downloads/rife_v4.26_heavy.7z".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/external-models/rife_v4.26_heavy.7z".into(),
                    approx_bytes: 21261063,
                    min_bytes: 5000000,
                    expected_sha256: Some("1e472e3f0309902440c2c9a6cb006ff44307248ace58c30a0ce87834c3670776".into()),
                    extract_to: Some("r73-inputs/rife".into()),
                },
                PackAssetSpec {
                    rel_path: "models/apisr_rrdb_gan_x2_fp16.onnx".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://huggingface.co/Xenova/2x_APISR_RRDB_GAN_generator-onnx/resolve/6361f81701564a71fe9aed63b1f1a150e0340e8f/onnx/model_fp16.onnx".into(),
                    approx_bytes: 9034931,
                    min_bytes: 3000000,
                    expected_sha256: Some("658eb8808a80e4904f1e3c6845b1917cf1e88b6a0594e2013b583741a6f8aa79".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "scripts/vsmlrt.py".into(),
                    source_kind: AssetSourceKind::GithubRepoFile,
                    source_spec: "AmusementClub/vs-mlrt@885e8bb827fc431fce8e3109e7d60b0c38aa2035/scripts/vsmlrt.py".into(),
                    approx_bytes: 116325,
                    min_bytes: 5000,
                    expected_sha256: Some("a9bff9b859e5813dca5e2d466e6c13050cca4383d2a2623d53916bc34045058b".into()),
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "nvidia-tensorrt-pro".into(),
            name: "NVIDIA TensorRT FP16 旗舰加速包（N 卡发烧专享 · 约 2.5GB）".into(),
            version: "15.16-trt".into(),
            category: "TensorRT 加速".into(),
            description: "NVIDIA RTX 显卡 FP16 TensorRT 加速引擎，配合 AI 超分与补帧包提升高分辨率推理帧率。".into(),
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
                    expected_sha256: Some("9fe674f62b9d33a369e7bd6584052986af4c81b12a82b75e5d82aad7c06733cb".into()),
                    extract_to: None,
                },
                PackAssetSpec {
                    rel_path: "downloads/vsmlrt-windows-x64-tensorrt.v15.16.7z.002".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://github.com/AmusementClub/vs-mlrt/releases/download/v15.16/vsmlrt-windows-x64-tensorrt.v15.16.7z.002".into(),
                    approx_bytes: 528_530_525,
                    min_bytes: 100_000_000,
                    expected_sha256: Some("387b295726bd159f5b4965d0ee8d55bb377f1d8a2add7f623324c60cece44a16".into()),
                    extract_to: None,
                },
            ],
        },
        PackDefinition {
            id: "ffmpeg-core".into(),
            name: "全能解码与无损转封装包（FFmpeg GPL x64）".into(),
            version: "2026.12.27-gpl".into(),
            category: "解码兼容".into(),
            description: "完整 FFmpeg GPL 工具集，提供全格式转封装、兼容转码、去水印导出与 AI 字幕音频提取。".into(),
            install_target: "enhancer".into(),
            min_vram_mb: 0,
            approx_total_bytes: 208_029_571,
            generate_vpy: false,
            assets: vec![PackAssetSpec {
                rel_path: "downloads/ffmpeg-N-130976-g4bb3912254-win64-gpl.zip".into(),
                source_kind: AssetSourceKind::DirectUrl,
                source_spec: "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-27-12-42/ffmpeg-N-130976-g4bb3912254-win64-gpl.zip".into(),
                approx_bytes: 208_029_571,
                min_bytes: 20_000_000,
                expected_sha256: Some("ae909812df796c5df57ada303423e672dae82475b28d04a63663f03925b14a71".into()),
                extract_to: Some("ffmpeg".into()),
            }],
        },
        PackDefinition {
            id: "whisper-ai-sub".into(),
            name: "Whisper 本地 AI 实时字幕与翻译包（large-v3-turbo）".into(),
            version: "1.8.4-turbo".into(),
            category: "AI 字幕".into(),
            description: "本地 whisper.cpp 引擎与 large-v3-turbo 模型，离线高精度识别片源语音并自动挂载字幕。".into(),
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
                    expected_sha256: Some("d85e60bdba2dcb35cf42fd07c0cd1481ef6ca631f81872c1f2204ea8cdb7d001".into()),
                    extract_to: Some("whisper".into()),
                },
                PackAssetSpec {
                    rel_path: "models/ggml-large-v3-turbo-q5_0.bin".into(),
                    source_kind: AssetSourceKind::DirectUrl,
                    source_spec: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin".into(),
                    approx_bytes: 574_041_195,
                    min_bytes: 100_000_000,
                    expected_sha256: Some("394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2".into()),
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
    fn trusted_download_urls_never_expose_mutable_or_unofficial_mirrors() {
        let mut asset=PackAssetSpec{
            rel_path:"shaders/Anime4K_Restore_CNN_S.glsl".into(),
            source_kind:AssetSourceKind::GithubRepoFile,
            source_spec:"bloc97/Anime4K@v4.0.1/glsl/Restore/Anime4K_Restore_CNN_S.glsl".into(),
            approx_bytes:4000,min_bytes:500,expected_sha256:Some("a".repeat(64)),extract_to:None,
        };
        assert!(trusted_asset_urls(&asset).is_empty());
        asset.source_spec="bloc97/Anime4K@4029bf701ecaa15f163cdc49cffe5501c1acf410/glsl/Restore/Anime4K_Restore_CNN_S.glsl".into();
        let routes=trusted_asset_urls(&asset);
        assert_eq!(routes.len(),1);
        assert!(routes[0].1.starts_with("https://raw.githubusercontent.com/bloc97/Anime4K/4029bf701ecaa15f163cdc49cffe5501c1acf410/"));
        asset.source_kind=AssetSourceKind::HuggingFaceFile;
        asset.source_spec="t9749/rife-4.25-lite-onnx/rife_v425lite.onnx".into();
        assert!(trusted_asset_urls(&asset).is_empty());
        asset.source_kind=AssetSourceKind::DirectUrl;
        for url in ["https://gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip","http://github.com/release/file.zip","https://github.com/user/repo/releases/latest/download/file.zip","https://huggingface.co/user/repo/resolve/main/model.onnx","https://evil.invalid/file.zip","https://github.com@evil.invalid/file.zip"]{
            asset.source_spec=url.into();assert!(trusted_asset_urls(&asset).is_empty(),"accepted {url}");
        }
        let ff=builtin_pack_definitions().into_iter().find(|p|p.id=="ffmpeg-core").unwrap();
        assert_eq!(trusted_asset_urls(&ff.assets[0]).len(),1);
        assert!(trusted_asset_urls(&ff.assets[0])[0].1.contains("autobuild-2026-12-27-12-42"));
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
        assert_eq!(ok_rep.trust_status, "invalid");
        assert_eq!(ok_rep.verified_files, 0);
        assert_eq!(ok_rep.integrity_verified_files, 0);
        assert_eq!(ok_rep.mismatched_files.len(),whisper_pack.assets.len());

        // Corrupt one file and ensure verification catches it
        let first_path = dir.join(&whisper_pack.assets[0].rel_path);
        std::fs::write(&first_path, b"corrupted").unwrap();
        let bad_rep = mgr.verify_pack("whisper-ai-sub").unwrap();
        assert!(!bad_rep.ok);
        assert_eq!(bad_rep.mismatched_files.len(),whisper_pack.assets.len());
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
        assert!(!l4.assets.iter().any(|a| a.rel_path == "models/span_x2_fp16.onnx"),"unverified SPAN not in general trusted pack");
        assert!(l4.assets.iter().any(|a| a.rel_path == "models/apisr_rrdb_gan_x2_fp16.onnx"));
        assert!(!l4.assets.iter().any(|a| a.rel_path == "downloads/contrib-models.v15.16.7z"),"NC model not default");
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/rife_v4.26_heavy.7z"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/python-3.12.10-embed-amd64.zip"));
        assert!(l4.assets.iter().any(|a| a.rel_path == "downloads/VapourSynth64-Portable-R73.zip"));
        assert!(validate_trusted_definition(l4).is_ok());
        let heavy=generate_r73_heavy_vpy(Path::new("E:/synthetic"));
        assert!(heavy.contains("v4_26_heavy")&&heavy.contains("multi=ratio")&&heavy.contains("video_player=True")&&heavy.contains("_DLL_DIR_HANDLES")&&heavy.contains("PlaneStats"));
        assert!(!heavy.contains("factor_num="));
        let apisr=generate_r73_l4_vpy(Path::new("E:/synthetic"));
        assert!(apisr.contains("apisr_rrdb_gan_x2_fp16.onnx")&&apisr.contains("input_name=input_name")&&apisr.contains("range_in_s"));

        let trt = defs.iter().find(|p| p.id == "nvidia-tensorrt-pro").expect("nvidia-tensorrt-pro pack");
        assert_eq!(trt.assets.len(), 2);
        assert!(trt.assets[0].rel_path.ends_with(".7z.001"));
        assert!(trt.assets[1].rel_path.ends_with(".7z.002"));

        let tmp_dir = std::env::temp_dir().join(format!("biro-l4-pack-test-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(tmp_dir.clone(), None);
        // Bundled FSR.glsl & cas.glsl must be auto-seeded into shaders_dir
        let fsr_path = mgr.shaders_dir().join("FSR.glsl");
        assert!(fsr_path.is_file(), "FSR.glsl should be seeded on PackManager startup");
        assert!(verify_pack_sha256(&fsr_path,NATIVE_FSR_DERIVED_SHA).unwrap());
        assert!(verify_pack_sha256(&mgr.shaders_dir().join(NATIVE_DERIVED_LICENSE_ROOT).join("FSR-AMD-MIT-LICENSE.txt"),"db089274ce766da70f5b7d791029c3486f9f9e27c8c79c652689603d3192e802").unwrap());
        let fsr_body = std::fs::read_to_string(&fsr_path).unwrap();
        assert!(fsr_body.contains("//!PARAM fsr_strength") && fsr_body.contains("Biro FSR EASU (12-tap)") && fsr_body.contains("//!WIDTH OUTPUT.w") && fsr_body.contains("not stock RCAS"));
        let cas_path = mgr.shaders_dir().join("cas.glsl");
        assert!(cas_path.is_file(), "cas.glsl should be seeded on PackManager startup");
        assert!(verify_pack_sha256(&cas_path,NATIVE_CAS_DERIVED_SHA).unwrap());
        let cas_body=std::fs::read_to_string(&cas_path).unwrap();
        assert!(cas_body.contains("//!HOOK LINEAR")&&cas_body.contains("//!HOOK SCALED")&&cas_body.contains("Biro CAS linear source-reference"));
        assert!(verify_pack_sha256(&mgr.shaders_dir().join(NATIVE_CAS_LICENSE_ROOT).join("manifest.json"),"e80dd469127f15f8be6d68b344009219e1cab0cdf518b2910e4f1ca365452a9e").unwrap());
        assert!(verify_pack_sha256(&mgr.shaders_dir().join("Biro_Anime_Source.glsl"),NATIVE_ANIME_SOURCE_SHA).unwrap());
        assert!(verify_pack_sha256(&mgr.shaders_dir().join("Biro_Anime_Envelope.glsl"),NATIVE_ANIME_ENVELOPE_SHA).unwrap());
        assert!(verify_pack_sha256(&mgr.shaders_dir().join(NATIVE_ANIME_LICENSE_ROOT).join("LICENSE-BIRO-ANIME-ENVELOPE-MIT.txt"),"4ad6030d1aea630d2204d811ce300babdafd12defc975e5ea95d398600fe5b06").unwrap());
        for (name,hash) in [("Biro_Anime4K_S_Guarded.glsl",NATIVE_ANIME_COMPOSITE_S_SHA),("Biro_Anime4K_M_Guarded.glsl",NATIVE_ANIME_COMPOSITE_M_SHA),("Biro_Anime4K_L_Guarded.glsl",NATIVE_ANIME_COMPOSITE_L_SHA)]{
            assert!(verify_pack_sha256(&mgr.shaders_dir().join(name),hash).unwrap());
        }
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
        assert!(mgr.find_l4_span_model().is_none(),"legacy cannot establish provenance");
        assert!(mgr.find_l4_realesrgan_model().is_none());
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
        assert!(!mgr.has_vapoursynth_runtime(),"legacy runtime is never activated");
        assert!(!vs_dir.join("portable.vs").is_file(),"legacy tree must not be normalized");
        assert!(mgr.find_l4_animejanai_model().is_none());
        assert!(mgr.find_l4_span_script().is_none());
        assert!(mgr.find_l4_realesrgan_script().is_none());
        assert!(mgr.find_l4_animejanai_script().is_none());

        let rife_vpy_src=generate_rife_60fps_vpy(&enh);
        assert!(rife_vpy_src.contains("BIRO_VS_BACKEND"));
        assert!(rife_vpy_src.contains("BIRO_GPU_DEVICE_ID"));
        assert!(rife_vpy_src.contains("vsmlrt.Backend.TRT"));
        assert!(rife_vpy_src.contains("core.misc.SCDetect(clip, threshold=0.12)"));
        assert!(rife_vpy_src.contains("video_player=True"));
        assert!(rife_vpy_src.contains("pad_r = (64 - w % 64) % 64"));
        assert!(rife_vpy_src.contains("vs.YUV420P10"));
        assert!(!rife_vpy_src.contains("matrix_in_s='709'"));

        let esrgan_vpy_src=generate_l4_realesrgan_vpy(&enh);
        assert!(esrgan_vpy_src.contains("real_esrgan_x2.onnx"));
        assert!(esrgan_vpy_src.contains("BIRO_VS_BACKEND"));
        assert!(esrgan_vpy_src.contains("vs.YUV420P10"));
        assert!(!esrgan_vpy_src.contains("matrix_in_s='709'"));

        // TensorRT detection once vstrt.dll + trtexec.exe exist
        std::fs::create_dir_all(vs_dir.join("vs-plugins").join("vstrt")).unwrap();
        std::fs::write(vs_dir.join("vs-plugins").join("vstrt.dll"), b"trt").unwrap();
        std::fs::write(vs_dir.join("vs-plugins").join("vstrt").join("trtexec.exe"), b"exe").unwrap();
        assert!(!mgr.has_tensorrt_runtime(), "unknown new TensorRT runtime is not activated");
        assert!(!mgr.has_tensorrt_runtime(),"legacy or standalone TRT is not a verified composite");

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
        assert!(trt1.exists());
        assert!(vstrt.exists());
        assert!(cuda_dir.exists(), "disable must preserve user's previous runtime files");
        assert!(runtime_dir.exists(), "never sweep user legacy runtime on disable");
        assert!(stage_dir.exists(), "never sweep unowned stale directories");
        assert!(legacy_manifest.exists(), "legacy receipt can be preserved but is not trusted");
        assert!(!mgr.has_tensorrt_runtime());
        assert!(span.exists(), "ai-sr-rife-dml model must survive TensorRT uninstall");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn ffmpeg_pack_whisper_pack_and_dynamic_data_dir_work() {
        let defs = builtin_pack_definitions();
        assert!(defs.iter().all(|p| p.id != "ai-inpaint-pro"));
        let ff = defs.iter().find(|p| p.id == "ffmpeg-core").expect("ffmpeg-core pack");
        assert_eq!(ff.version, "2026.12.27-gpl");

        let dir_a = std::env::temp_dir().join(format!("biro-migan-a-{}", uuid::Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("biro-migan-b-{}", uuid::Uuid::new_v4()));
        let mgr = PackManager::new(dir_a.clone(), None);
        assert_eq!(mgr.data_dir(), dir_a);
        mgr.set_data_dir(dir_b.clone());
        assert_eq!(mgr.data_dir(), dir_b);
        let enh_b = mgr.enhancer_dir();

        std::fs::create_dir_all(enh_b.join("models")).unwrap();
        std::fs::write(enh_b.join("models/migan_512.onnx"), b"m512").unwrap();
        assert!(mgr.find_migan_model().is_none(),"legacy model never becomes trusted");

        let nested_bin = enh_b.join("ffmpeg/ffmpeg-master-latest-win64-gpl/bin");
        std::fs::create_dir_all(&nested_bin).unwrap();
        std::fs::write(nested_bin.join("ffmpeg.exe"), b"ff").unwrap();
        std::fs::write(nested_bin.join("ffprobe.exe"), b"fp").unwrap();
        post_extract_normalize("ffmpeg-core", &enh_b, &enh_b.join("ffmpeg"));
        assert_eq!(mgr.find_ffmpeg_exe(), None, "new unknown executable is not activated");
        // Simulate a subsequent legacy startup with files already present.
        let mgr = PackManager::new(dir_b.clone(), None);
        assert!(mgr.find_ffmpeg_exe().is_none(),"restart cannot trust legacy cache");
        assert!(!enh_b.join("ffmpeg/ffmpeg.exe").exists(),"normalizer must not clone publisher bin");
        assert_eq!(std::fs::read(nested_bin.join("ffmpeg.exe")).unwrap(),b"ff");

        // Whisper CLI + model discovery
        let nested_w = enh_b.join("whisper/Release");
        std::fs::create_dir_all(&nested_w).unwrap();
        std::fs::write(nested_w.join("whisper-cli.exe"), b"wcli").unwrap();
        std::fs::write(enh_b.join("models/ggml-large-v3-turbo-q5_0.bin"), b"wmodel").unwrap();
        post_extract_normalize("whisper-ai-sub", &enh_b, &enh_b.join("whisper"));
        assert_eq!(mgr.find_whisper_cli(), None);
        let mgr = PackManager::new(dir_b.clone(), None);
        assert!(mgr.find_whisper_cli().is_none());
        assert!(mgr.find_whisper_model().is_none());
        assert!(!enh_b.join("whisper/whisper-cli.exe").exists());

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
        let shared_vs = enh.join("downloads/VapourSynth64-Portable-R73.zip");
        let shared_span = enh.join("models/apisr_rrdb_gan_x2_fp16.onnx");
        std::fs::write(&shared_vs, b"shared-vs-zip").unwrap();
        std::fs::write(&shared_span, b"shared-span-model").unwrap();
        let h = compute_file_sha256(&shared_vs).unwrap();
        std::fs::write(
            enh.join(manifest_filename("ai-sr-rife-dml")),
            format!("{h}  downloads/VapourSynth64-Portable-R73.zip\n"),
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
        let actual = validate_archive_listing("./dir/\r\n./dir/test.bin\r\n",
            b"drwxr-xr-x 0 0 0 0 12\xd4\xc2 25 20:26 ./dir/\r\n-rw-r--r-- 0 0 0 2 12\xd4\xc2 25 20:26 ./dir/test.bin\r\n").unwrap();
        assert_eq!(actual.files.get("dir/test.bin"), Some(&2));
        assert!(actual.dirs.contains("dir"));
        assert!(validate_archive_listing("../escape\n", b"-rw-r--r-- 0 0 0 0 Jan 1 00:00 ../escape\n").is_err());
        assert!(validate_archive_listing("safe/path\n", b"lrwxrwxrwx 0 0 0 0 Jan 1 00:00 safe/path -> ../escape\n").is_err());
        assert!(validate_archive_listing("safe/path\n", b"hrw-r--r-- 0 0 0 0 Jan 1 00:00 safe/path\n").is_err());
        assert!(validate_archive_listing("file\n", b"-rw-r--r-- 0 0 0 0 Jan 1 00:00 other\n").is_err());
        assert!(validate_archive_listing("file\n", b"-rw-r--r-- 0 0 0 0 Jan 1 00:00 file\n-rw-r--r-- 0 0 0 0 Jan 1 00:00 extra\n").is_err());
        assert!(validate_archive_listing("a\nA\n", b"-rw-r--r-- 0 0 0 0 Jan 1 00:00 a\n-rw-r--r-- 0 0 0 0 Jan 1 00:00 A\n").is_err());
        assert!(validate_archive_listing("file\nfile/child\n", b"-rw-r--r-- 0 0 0 0 Jan 1 00:00 file\n-rw-r--r-- 0 0 0 0 Jan 1 00:00 file/child\n").is_err());
        assert!(validate_archive_listing("huge\n", b"-rw-r--r-- 0 0 0 8589934593 Jan 1 00:00 huge\n").is_err());
        assert!(validate_archive_listing("one\ntwo\nthree\nfour\n", b"-rw-r--r-- 0 0 0 8589934592 Jan 1 00:00 one\n-rw-r--r-- 0 0 0 8589934592 Jan 1 00:00 two\n-rw-r--r-- 0 0 0 8589934592 Jan 1 00:00 three\n-rw-r--r-- 0 0 0 1 Jan 1 00:00 four\n").is_err());
        assert!(validate_archive_listing("normal\n", b"-rw-r--r-- root/root 123 2026-01-01 00:00 normal\n").is_ok());
        assert!(!safe_relative_path("CONIN$.exe"));
        assert!(!safe_relative_path("LPT\u{00b2}.exe"));
    }
    #[test]
    fn archive_extracted_tree_must_match_manifest_exactly() {
        let root = std::env::temp_dir().join(format!("biro-archive-manifest-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("folder")).unwrap();
        let expected = validate_archive_listing("folder/file\n", b"-rw-r--r-- 0 0 0 2 Jan 1 00:00 folder/file\n").unwrap();
        std::fs::write(root.join("folder/file"),b"ok").unwrap();
        assert!(verify_extracted_archive(&root,&expected).is_ok());
        std::fs::write(root.join("extra.dll"),b"x").unwrap();
        assert!(verify_extracted_archive(&root,&expected).is_err());
        std::fs::remove_file(root.join("extra.dll")).unwrap();
        std::fs::write(root.join("folder/file"),b"wrong").unwrap();
        assert!(verify_extracted_archive(&root,&expected).is_err());
        std::fs::remove_file(root.join("folder/file")).unwrap();
        assert!(verify_extracted_archive(&root,&expected).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_digest_or_mutable_source_is_not_installable() {
        let mut def=builtin_pack_definitions().into_iter().find(|d|d.id=="ai-sr-rife-dml").unwrap();
        assert!(validate_trusted_definition(&def).is_ok());
        def.assets[0].expected_sha256=None;
        assert!(validate_trusted_definition(&def).is_err());
        def.assets[0].expected_sha256=Some("a".repeat(64));
        def.assets[0].source_kind=AssetSourceKind::HuggingFaceFile;
        def.assets[0].source_spec="example/model/file.onnx".into();
        assert!(validate_trusted_definition(&def).is_err());
        def.assets[0].source_kind=AssetSourceKind::DirectUrl;
        def.assets[0].source_spec="https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip".into();
        assert!(validate_trusted_definition(&def).is_ok(),"syntax-only fixture, never execution");
        def.assets[0].rel_path="../escape.exe".into();
        assert!(validate_trusted_definition(&def).is_err());
    }

    #[test]
    fn parallel_pack_gate_and_instant_cancel_update() {
        let root = std::env::temp_dir().join(format!("biro-pack-parallel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mgr = PackManager::new(root.clone(), None);
        // Must allow at least 4 concurrent pack installs simultaneously.
        assert_eq!(mgr.install_gate.available_permits(), 4);
        let flag = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(tokio::sync::Notify::new());
        mgr.cancels.write().unwrap().insert("ffmpeg-core".into(), flag.clone());
        mgr.cancel_notifiers.write().unwrap().insert("ffmpeg-core".into(), notify);
        mgr.set_progress(PackInstallProgress {
            pack_id: "ffmpeg-core".into(),
            status: "downloading".into(),
            current_file: "test.zip".into(),
            active_mirror: "GH-Proxy".into(),
            files_done: 0,
            files_total: 1,
            downloaded_bytes: 0,
            total_bytes: 100,
            speed_bps: 0,
            message: "downloading".into(),
            error: None,
        });
        assert!(mgr.cancel_install("ffmpeg-core"));
        assert!(flag.load(Ordering::SeqCst));
        let prog = mgr.progress.read().unwrap().get("ffmpeg-core").cloned().unwrap();
        assert_eq!(prog.status, "cancelled");
        // Late tick from a cancelled task must never resurrect "downloading".
        mgr.set_progress_if_not_cancelled(PackInstallProgress {
            pack_id: "ffmpeg-core".into(),
            status: "downloading".into(),
            current_file: "test.zip".into(),
            active_mirror: "GH-Proxy".into(),
            files_done: 0,
            files_total: 1,
            downloaded_bytes: 50,
            total_bytes: 100,
            speed_bps: 10,
            message: "late tick".into(),
            error: None,
        }, &flag);
        assert_eq!(mgr.progress.read().unwrap().get("ffmpeg-core").unwrap().status, "cancelled");
        // Mirror candidate ordering respects preferred mirror and keeps official fallback.
        let ff = builtin_pack_definitions().into_iter().find(|d| d.id == "ffmpeg-core").unwrap();
        let mut cfg = PackDownloadConfig::default();
        cfg.preferred_mirror = "gh_proxy".into();
        let urls = build_download_candidates(&ff.assets[0], &cfg, &[]);
        assert!(urls.len() >= 2);
        assert!(urls[0].1.starts_with("https://gh-proxy.com/"));
        assert!(urls.last().unwrap().1.starts_with("https://github.com/"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn compiled_r73_derived_payloads_verify_ok() {
        let payloads = compiled_r73_derived_payloads().expect("compiled_r73_derived_payloads must match pins");
        assert_eq!(payloads.len(), 5);
    }

    #[test]
    fn prune_superseded_generations_clears_readonly_old_and_keeps_active_and_siblings() {
        let root = std::env::temp_dir().join(format!("biro-prune-gen-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mgr = PackManager::new(root.clone(), None);
        let base = mgr.verified_runtime_base();

        let old_gen = mgr.clean_generation("nvidia-tensorrt-pro").unwrap();
        let old_nested = old_gen.join("vapoursynth");
        std::fs::create_dir_all(&old_nested).unwrap();
        let old_file = old_nested.join("vstrt.dll");
        std::fs::write(&old_file, b"old-sealed-binary").unwrap();
        let mut perms = std::fs::metadata(&old_file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&old_file, perms).unwrap();

        let active_gen = mgr.clean_generation("nvidia-tensorrt-pro").unwrap();
        std::fs::write(active_gen.join("marker.txt"), b"active").unwrap();
        let other_pack_gen = mgr.clean_generation("ffmpeg-core").unwrap();
        let active_json = mgr.restore_intent_path("nvidia-tensorrt-pro");
        std::fs::write(&active_json, b"{}").unwrap();
        let unrelated_dir = base.join("nvidia-tensorrt-pro-not-a-uuid");
        std::fs::create_dir_all(&unrelated_dir).unwrap();

        mgr.prune_superseded_generations("nvidia-tensorrt-pro", &active_gen);

        assert!(!old_gen.exists(), "superseded read-only generation must be pruned");
        assert!(active_gen.is_dir(), "active generation must be preserved");
        assert!(other_pack_gen.is_dir(), "other pack generation must be untouched");
        assert!(active_json.is_file(), "active intent json must be untouched");
        assert!(unrelated_dir.is_dir(), "non-UUID directory must be untouched");

        // Simulate restart: ensure_bundled_shaders should prune superseded bundled-shaders-* generations.
        let stale_shaders = mgr.clean_generation("bundled-shaders").unwrap();
        mgr.clear_runtime_trust();
        mgr.ensure_bundled_shaders();
        assert!(!stale_shaders.exists(), "stale bundled-shaders generation must be pruned");
        let shader_dirs = std::fs::read_dir(&base).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("bundled-shaders-"))
            .count();
        assert_eq!(shader_dirs, 1, "only the active bundled-shaders generation should remain");

        clear_readonly_recursive(&root);
        let _ = std::fs::remove_dir_all(&root);
    }
}
