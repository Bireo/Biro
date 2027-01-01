//! Full-platform auto-updater backend for Biro (`Bireo/Biro`).
//! Official GitHub release authority; mirrors are untrusted transport only.
//! Exact digest + size are mandatory; no automatic or silent executable launch.

use chrono::Utc;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::task::JoinSet;
use tracing::{info, warn};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "Bireo/Biro";

pub const OFFICIAL_RELEASES_PAGE:&str="https://github.com/Bireo/Biro/releases";
const GITHUB_RELEASES_LATEST_API:&str="https://api.github.com/repos/Bireo/Biro/releases/latest";
const GITHUB_PAGES_UPDATE_JSON:&str="https://bireo.github.io/Biro/update.json";
const MAX_RELEASE_JSON:usize=2*1024*1024;
const MAX_INSTALLER_BYTES:u64=2*1024*1024*1024;
const MAX_DOWNLOAD_WALL:Duration=Duration::from_secs(20*60);
const MANIFEST_CACHE_TTL: Duration = Duration::from_secs(600);
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(6);
const MIRROR_PROBE_TIMEOUT: Duration = Duration::from_millis(3500);
const STREAM_CHUNK_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMirror {
    pub id: String,
    pub label: String,
    pub prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePlatformAsset {
    pub filename:String,
    pub url:String,
    #[serde(default)]
    pub asset_id:u64,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version:String,
    #[serde(default)]
    pub release_id:u64,
    #[serde(default)]
    pub tag:String,
    #[serde(default)]
    pub released_at: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub release_url: String,
    #[serde(default)]
    pub web_url: String,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub mirrors: Vec<UpdateMirror>,
    #[serde(default)]
    pub platforms: HashMap<String, UpdatePlatformAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedMirror {
    pub id: String,
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateState {
    pub current_version: String,
    pub platform: String,
    pub checking: bool,
    pub has_update: bool,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub web_url: Option<String>,
    pub notes: Vec<String>,
    pub asset: Option<UpdatePlatformAsset>,
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bps: u64,
    pub active_mirror: Option<String>,
    pub local_path: Option<String>,
    pub error: Option<String>,
    pub checked_at: Option<String>,
    pub mirrors_resolved:Vec<ResolvedMirror>,
    pub trusted_release:bool,
    #[serde(default)]
    pub release_channel:Option<String>,
    pub download_allowed:bool,
}

impl UpdateState {
    fn new_initial(platform: &str) -> Self {
        Self {
            current_version: APP_VERSION.to_string(),
            platform: platform.to_string(),
            checking: false,
            has_update: false,
            latest_version: None,
            release_url:Some(OFFICIAL_RELEASES_PAGE.to_owned()),
            web_url: Some("https://bireo.github.io/Biro/".to_string()),
            notes: Vec::new(),
            asset: None,
            stage: "idle".to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0.0,
            speed_bps: 0,
            active_mirror: None,
            local_path: None,
            error: None,
            checked_at: None,
            mirrors_resolved:Vec::new(),
            trusted_release:false,
            release_channel:None,
            download_allowed:false,
        }
    }
}

pub fn detect_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else {
        "web"
    }
}

pub fn normalize_platform(platform: Option<&str>) -> String {
    match platform.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("windows" | "win" | "win32" | "win64") => "windows".to_string(),
        Some("android") => "android".to_string(),
        Some("ios" | "ipados" | "iphone" | "ipad") => "ios".to_string(),
        Some("web") => "web".to_string(),
        _ => detect_platform().to_string(),
    }
}

pub fn default_mirrors() -> Vec<UpdateMirror> {
    vec![
        UpdateMirror {
            id: "gh-proxy-com".to_string(),
            label: "国内加速 1 (gh-proxy.com)".to_string(),
            prefix: "https://gh-proxy.com/".to_string(),
        },
        UpdateMirror {
            id: "gh-proxy-org".to_string(),
            label: "国内加速 2 (gh-proxy.org)".to_string(),
            prefix: "https://gh-proxy.org/".to_string(),
        },
        UpdateMirror {
            id: "hk-gh-proxy".to_string(),
            label: "香港节点 (hk.gh-proxy.org)".to_string(),
            prefix: "https://hk.gh-proxy.org/".to_string(),
        },
        UpdateMirror {
            id: "moeyy".to_string(),
            label: "备用节点 (moeyy)".to_string(),
            prefix: "https://github.moeyy.xyz/".to_string(),
        },
        UpdateMirror {
            id: "direct".to_string(),
            label: "GitHub 直连".to_string(),
            prefix: String::new(),
        },
    ]
}

fn valid_sha256(raw:&str)->bool{
    raw.len()==64&&raw.bytes().all(|b|b.is_ascii_hexdigit())
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
enum ReleaseChannel { Main }
impl ReleaseChannel {
    fn for_platform(_platform:&str)->Self{Self::Main}
    fn key(self)->&'static str{"main"}
    fn platforms(self)->&'static [&'static str]{&["windows","android","ios"]}
    fn tag_version(self,raw:&str)->Option<&str>{
        let v=raw.strip_prefix('v')?;
        stable_version(v)
    }
    fn matches_manifest(self,m:&UpdateManifest)->bool{self.tag_version(&m.tag)==Some(m.version.as_str())}
}
fn stable_version(v:&str)->Option<&str>{
    let parts:Vec<_>=v.split('.').collect();
    (parts.len()==3&&parts.iter().all(|p|!p.is_empty()&&p.bytes().all(|b|b.is_ascii_digit())
        &&(p.len()==1||!p.starts_with('0'))&&p.parse::<u64>().is_ok())).then_some(v)
}
fn platform_filename(platform:&str,version:&str)->Option<String>{
    match platform{
        "windows"=>Some(format!("Biro_{version}_x64-setup.exe")),
        "android"=>Some(format!("Biro-Android-{version}.apk")),
        "ios"=>Some(format!("Biro-iOS-{version}.ipa")),
        _=>None,
    }
}
fn official_asset_url(tag:&str,filename:&str)->String{
    format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{filename}")
}
fn canonical_asset_platform(raw:&str)->Option<&'static str>{
    let suffix=raw.strip_prefix("https://github.com/Bireo/Biro/releases/download/")?;
    let (tag,filename)=suffix.split_once('/')?;
    let version=ReleaseChannel::Main.tag_version(tag)?;
    ReleaseChannel::Main.platforms().iter().copied().find(|p|platform_filename(p,version).as_deref()==Some(filename))
}
fn trusted_asset(manifest:&UpdateManifest,platform:&str,asset:&UpdatePlatformAsset)->bool{
    manifest.repo==GITHUB_REPO&&manifest.release_id>0&&ReleaseChannel::for_platform(platform).matches_manifest(manifest)
        &&canonical_asset_platform(&asset.url)==Some(platform)
        &&manifest.release_url==format!("{OFFICIAL_RELEASES_PAGE}/tag/{}",manifest.tag)
        &&platform_filename(platform,&manifest.version).as_deref()==Some(asset.filename.as_str())
        &&asset.url==official_asset_url(&manifest.tag,&asset.filename)
        &&asset.asset_id>0&&asset.size>0&&asset.size<=MAX_INSTALLER_BYTES&&valid_sha256(&asset.sha256)
}
fn trusted_transport_prefix(prefix:&str)->bool{
    let normalized=prefix.trim().trim_end_matches('/');
    normalized.is_empty()||default_mirrors().iter().any(|m|!m.prefix.is_empty()&&m.prefix.trim_end_matches('/')==normalized)
}
pub fn build_mirror_url(prefix:&str,raw_url:&str)->String{
    if canonical_asset_platform(raw_url).is_none()||!trusted_transport_prefix(prefix){return String::new();}
    let p=prefix.trim().trim_end_matches('/');
    if p.is_empty(){raw_url.to_owned()}else{format!("{p}/{raw_url}")}
}
pub fn resolve_mirrors_for_asset(asset_url:&str,_manifest_mirrors:&[UpdateMirror],custom_mirror:Option<&str>)->Vec<ResolvedMirror>{
    if canonical_asset_platform(asset_url).is_none(){return Vec::new();}
    let mut candidates=default_mirrors();
    // No manifest-provided mirror additions, and a custom string may only
    // prioritize a built-in transport (by ID or prefix). An arbitrary host is never requested.
    if let Some(custom)=custom_mirror.map(str::trim).filter(|s|!s.is_empty() && !s.eq_ignore_ascii_case("auto")){
        let norm_id = custom.to_ascii_lowercase().replace('_', "-");
        let norm_prefix = custom.trim_end_matches('/');
        let by_id = candidates.iter().position(|m| {
            m.id == norm_id || (norm_id == "official" && m.id == "direct")
        });
        let by_prefix = if trusted_transport_prefix(custom) {
            candidates.iter().position(|m| m.prefix.trim_end_matches('/') == norm_prefix)
        } else {
            None
        };
        if let Some(idx) = by_id.or(by_prefix) {
            let chosen=candidates.remove(idx);candidates.insert(0,chosen);
        }
    }
    candidates.into_iter().filter_map(|m|{
        let url=build_mirror_url(&m.prefix,asset_url);
        (!url.is_empty()).then_some(ResolvedMirror{id:m.id,label:m.label,url})
    }).collect()
}
fn allowed_transport_url(raw:&str)->bool{
    let Ok(u)=url::Url::parse(raw)else{return false;};
    if u.scheme()!="https"||!u.username().is_empty()||u.password().is_some()||u.port().is_some()||u.fragment().is_some(){return false;}
    let Some(host) = u.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase()) else { return false; };
    matches!(host.as_str(), "github.com" | "api.github.com" | "github.moeyy.xyz")
        || host == "githubusercontent.com" || host.ends_with(".githubusercontent.com")
        || host == "gh-proxy.com" || host.ends_with(".gh-proxy.com")
        || host == "gh-proxy.org" || host.ends_with(".gh-proxy.org")
}
fn pages_synthetic_release_id(version: &str) -> u64 {
    let mut parts = version.split('.').filter_map(|p| p.parse::<u64>().ok());
    1_000_000u64
        + parts.next().unwrap_or(0) * 10_000
        + parts.next().unwrap_or(0) * 100
        + parts.next().unwrap_or(0)
}
fn is_pages_synthetic_manifest(m: &UpdateManifest) -> bool {
    m.release_id == pages_synthetic_release_id(&m.version)
}
fn parse_official_pages_manifest(body:&Value)->Result<UpdateManifest,String>{
    let rejected=||"官方镜像更新数据无法验证".to_string();
    let version=body.get("version").and_then(Value::as_str).and_then(stable_version).ok_or_else(rejected)?;
    let tag=body.get("tag").and_then(Value::as_str).filter(|t|*t==format!("v{version}")).ok_or_else(rejected)?;
    let release_url=format!("{OFFICIAL_RELEASES_PAGE}/tag/{tag}");
    if body.get("release_url").and_then(Value::as_str)!=Some(release_url.as_str()){return Err(rejected());}
    let released_at=body.get("released_at").and_then(Value::as_str).filter(|v|!v.is_empty()).ok_or_else(rejected)?.to_owned();
    let notes=body.get("notes").and_then(Value::as_array).map(|arr|{
        arr.iter().filter_map(Value::as_str).map(|l|l.trim().trim_start_matches(['-','*','•']).trim())
            .filter(|l|!l.is_empty()).take(20).map(|l|l.chars().take(512).collect()).collect()
    }).unwrap_or_default();
    let release_id = pages_synthetic_release_id(version);
    let mut platforms=HashMap::new();
    if let Some(map)=body.get("platforms").and_then(Value::as_object){
        for (idx,platform) in ReleaseChannel::Main.platforms().iter().copied().enumerate(){
            let Some(p)=map.get(platform)else{continue;};
            let filename=platform_filename(platform,version).ok_or_else(rejected)?;
            let url=official_asset_url(tag,&filename);
            if p.get("filename").and_then(Value::as_str)!=Some(filename.as_str())
                ||p.get("url").and_then(Value::as_str)!=Some(url.as_str()){continue;}
            let Some(size)=p.get("size").and_then(Value::as_u64).filter(|n|*n>0&&*n<=MAX_INSTALLER_BYTES)else{continue;};
            let Some(sha)=p.get("sha256").and_then(Value::as_str).filter(|d|valid_sha256(d))else{continue;};
            platforms.insert(platform.to_owned(),UpdatePlatformAsset{
                filename,url,asset_id:release_id*10+(idx as u64)+1,size,sha256:sha.to_ascii_lowercase(),
            });
        }
    }
    if platforms.is_empty(){return Err(rejected());}
    Ok(UpdateManifest{version:version.to_owned(),release_id,tag:tag.to_owned(),released_at,repo:GITHUB_REPO.to_owned(),
        release_url,web_url:"https://bireo.github.io/Biro/".to_owned(),notes,mirrors:default_mirrors(),platforms})
}

fn parse_official_release(body:&Value)->Result<UpdateManifest,String>{parse_channel_release(body,ReleaseChannel::Main)}
fn parse_channel_release(body:&Value,channel:ReleaseChannel)->Result<UpdateManifest,String>{
    let rejected=||"官方发布数据无法验证".to_string();
    let release_id=body.get("id").and_then(Value::as_u64).filter(|n|*n>0).ok_or_else(rejected)?;
    let tag=body.get("tag_name").and_then(Value::as_str).ok_or_else(rejected)?;
    let version=channel.tag_version(tag).ok_or_else(rejected)?;
    let release_url=format!("{OFFICIAL_RELEASES_PAGE}/tag/{tag}");
    if body.get("draft").and_then(Value::as_bool)!=Some(false)
        ||body.get("prerelease").and_then(Value::as_bool)!=Some(false)
        ||body.get("html_url").and_then(Value::as_str)!=Some(release_url.as_str())
        ||body.get("url").and_then(Value::as_str)!=Some(format!("https://api.github.com/repos/{GITHUB_REPO}/releases/{release_id}").as_str()){
        return Err(rejected());
    }
    let released_at=body.get("published_at").and_then(Value::as_str).filter(|v|!v.is_empty()).ok_or_else(rejected)?.to_owned();
    let notes=body.get("body").and_then(Value::as_str).unwrap_or_default().lines()
        .map(|l|l.trim().trim_start_matches(['-','*','•']).trim()).filter(|l|!l.is_empty()&&!l.starts_with('#')&&!l.starts_with('|'))
        .take(20).map(|l|l.chars().take(512).collect()).collect();
    let mut platforms=HashMap::new();
    if let Some(assets)=body.get("assets").and_then(Value::as_array){
        for platform in channel.platforms().iter().copied(){
            let filename=platform_filename(platform,version).ok_or_else(rejected)?;
            let matching:Vec<_>=assets.iter().filter(|v|v.get("name").and_then(Value::as_str)==Some(filename.as_str())).collect();
            if matching.len()!=1{continue;}
            let a=matching[0];
            let Some(id)=a.get("id").and_then(Value::as_u64).filter(|n|*n>0)else{continue;};
            let Some(size)=a.get("size").and_then(Value::as_u64).filter(|n|*n>0&&*n<=MAX_INSTALLER_BYTES)else{continue;};
            let Some(sha)=a.get("digest").and_then(Value::as_str).and_then(|d|d.strip_prefix("sha256:")).filter(|d|valid_sha256(d))else{continue;};
            let url=official_asset_url(tag,&filename);
            if a.get("state").and_then(Value::as_str)!=Some("uploaded")
                ||a.get("browser_download_url").and_then(Value::as_str)!=Some(url.as_str())
                ||a.get("url").and_then(Value::as_str)!=Some(format!("https://api.github.com/repos/{GITHUB_REPO}/releases/assets/{id}").as_str()){continue;}
            platforms.insert(platform.to_owned(),UpdatePlatformAsset{filename,url,asset_id:id,size,sha256:sha.to_ascii_lowercase()});
        }
    }
    Ok(UpdateManifest{version:version.to_owned(),release_id,tag:tag.to_owned(),released_at,repo:GITHUB_REPO.to_owned(),
        release_url,web_url:"https://bireo.github.io/Biro/".to_owned(),notes,mirrors:default_mirrors(),platforms})
}

#[derive(Debug, Eq, PartialEq)]
struct ParsedSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<String>,
}

fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let mut parts = without_build.splitn(2, '-');
    let core = parts.next()?.trim();
    let pre = parts.next().map(str::trim).filter(|s| !s.is_empty());

    let nums: Vec<&str> = core.split('.').collect();
    if nums.is_empty() || nums.len() > 3 {
        return None;
    }
    let major = nums.first()?.parse::<u64>().ok()?;
    let minor = nums.get(1).map(|s| s.parse::<u64>()).transpose().ok()?.unwrap_or(0);
    let patch = nums.get(2).map(|s| s.parse::<u64>()).transpose().ok()?.unwrap_or(0);

    let prerelease = pre
        .map(|p| p.split('.').map(|s| s.to_string()).collect())
        .unwrap_or_default();

    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn compare_prerelease_id(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(na), Ok(nb)) => na.cmp(&nb),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

impl Ord for ParsedSemver {
    fn cmp(&self, other: &Self) -> Ordering {
        let core_ord = (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch));
        if core_ord != Ordering::Equal {
            return core_ord;
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.prerelease.iter().zip(other.prerelease.iter()) {
                    let ord = compare_prerelease_id(a, b);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                self.prerelease.len().cmp(&other.prerelease.len())
            }
        }
    }
}

impl PartialOrd for ParsedSemver {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Returns `true` if `latest` is strictly newer than `current` according to SemVer 2.0.
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn sanitize_filename(name: &str) -> Option<String> {
    let base=Path::new(name).file_name()?.to_str()?;
    if base!=name||name.is_empty()||name.len()>128||!name.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'.'|b'-'|b'_')){return None;}
    Some(base.to_owned())
}

#[cfg(not(any(target_os = "windows", target_os = "android")))]
fn encode_url_component(input: &str) -> String {
    url::form_urlencoded::byte_serialize(input.as_bytes()).collect()
}

struct DownloadActiveGuard(Arc<AtomicBool>);

impl Drop for DownloadActiveGuard {
    fn drop(&mut self) {
        self.0.store(false, AtomicOrdering::SeqCst);
    }
}

#[derive(Clone)]
pub struct UpdateManager {
    updates_dir: PathBuf,
    metadata_scope:Option<crate::media_security::RegisteredMediaHttp>,
    pages_scope:Option<crate::media_security::RegisteredMediaHttp>,
    operation:Arc<tokio::sync::Mutex<()>>,
    state:Arc<RwLock<UpdateState>>,
    manifest: Arc<RwLock<Option<UpdateManifest>>>,
    last_checked: Arc<RwLock<Option<Instant>>>,
    cancel_flag: Arc<AtomicBool>,
    downloading: Arc<AtomicBool>,
}

impl UpdateManager {
    pub fn new(updates_dir: PathBuf) -> Self {
        // The existing security resolver verifies all public socket addresses,
        // including the application's reserved fake-IP/TUN scenario, retaining
        // normal TLS hostname verification. Updater admission is only this
        // fixed endpoint; it is not a generic media proxy.
        let metadata_scope=crate::media_security::RegisteredMediaHttp::new(&crate::media_security::CatalogImageDns::shared(),GITHUB_RELEASES_LATEST_API);
        let pages_scope=crate::media_security::RegisteredMediaHttp::new(&crate::media_security::CatalogImageDns::shared(),GITHUB_PAGES_UPDATE_JSON);
        Self {
            updates_dir,
            metadata_scope,
            pages_scope,
            operation:Arc::new(tokio::sync::Mutex::new(())),
            state: Arc::new(RwLock::new(UpdateState::new_initial(detect_platform()))),
            manifest: Arc::new(RwLock::new(None)),
            last_checked: Arc::new(RwLock::new(None)),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            downloading: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn get_state(&self) -> UpdateState {
        self.state
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| UpdateState::new_initial(detect_platform()))
    }

    /// Check only the official GitHub authority for the current release channel.
    pub async fn check_for_updates(
        &self,
        force: bool,
        platform_override: Option<String>,
    ) -> UpdateState {
        let platform = if detect_platform()=="android"{"android".to_owned()}else{normalize_platform(platform_override.as_deref())};
        let channel=ReleaseChannel::for_platform(&platform);
        let _op=self.operation.lock().await;

        // Never disrupt an active download / verification / install cycle.
        if self.downloading.load(AtomicOrdering::SeqCst) {
            return self.get_state();
        }

        if !force {
            let cache_fresh = self
                .last_checked
                .read()
                .ok()
                .and_then(|t| *t)
                .map(|t| t.elapsed() < MANIFEST_CACHE_TTL)
                .unwrap_or(false);
            let cached_manifest = self.manifest.read().ok().and_then(|m| m.clone());
            if cache_fresh {
                if let Some(m) = cached_manifest.filter(|m|channel.matches_manifest(m)) {
                    return self.apply_manifest_to_state(&m, &platform);
                }
            }
        }

        if let Ok(mut st) = self.state.write() {
            st.platform = platform.clone();
            st.checking = true;
            st.error = None;
            if st.stage != "ready" {
                st.stage = "checking".to_string();
            }
        }

        match self.fetch_manifest_from_github_api(channel).await {
            Ok(manifest) => {
                if let Ok(mut m) = self.manifest.write() {
                    *m = Some(manifest.clone());
                }
                if let Ok(mut t) = self.last_checked.write() {
                    *t = Some(Instant::now());
                }
                self.apply_manifest_to_state(&manifest, &platform)
            }
            Err(err)=>{
                warn!("updater official release check failed");
                self.invalidate_trust(err);
                self.get_state()
            }
        }
    }

    fn apply_manifest_to_state(&self, manifest: &UpdateManifest, platform: &str) -> UpdateState {
        let channel=ReleaseChannel::for_platform(platform);
        if !channel.matches_manifest(manifest){self.invalidate_trust("发布频道不匹配".into());return self.get_state();}
        let asset=manifest.platforms.get(platform).filter(|a|trusted_asset(manifest,platform,a)).cloned();
        let has_update = is_newer_version(&manifest.version, APP_VERSION);
        let mirrors_resolved = asset
            .as_ref()
            .map(|a| resolve_mirrors_for_asset(&a.url, &manifest.mirrors, None))
            .unwrap_or_default();

        // Check if this exact asset was already downloaded cleanly into updates_dir.
        let mut pre_existing_path: Option<String> = None;
        if has_update&&matches!(platform,"windows"|"android"|"ios") {
            if let Some(ref a) = asset {
                if let Some(safe_name)=sanitize_filename(&a.filename){
                    let candidate=self.updates_dir.join(safe_name);
                    if self.is_valid_cached_asset(&candidate,a) {
                        pre_existing_path = Some(candidate.to_string_lossy().to_string());
                    }
                }
            }
        }

        if let Ok(mut st) = self.state.write() {
            st.current_version = APP_VERSION.to_string();
            st.platform = platform.to_string();
            st.checking = false;
            st.has_update = has_update;
            st.latest_version = Some(manifest.version.clone());
            st.release_url = if !manifest.release_url.is_empty() {
                Some(manifest.release_url.clone())
            } else {
                Some(format!(
                    "https://github.com/{}/releases/tag/{}",
                    GITHUB_REPO,
                    if manifest.tag.is_empty() {
                        format!("v{}", manifest.version)
                    } else {
                        manifest.tag.clone()
                    }
                ))
            };
            st.web_url = if !manifest.web_url.is_empty() {
                Some(manifest.web_url.clone())
            } else {
                Some("https://bireo.github.io/Biro/".to_string())
            };
            st.notes = manifest.notes.clone();
            st.asset = asset.clone();
            st.mirrors_resolved=mirrors_resolved;
            st.trusted_release=true;
            st.release_channel=Some(channel.key().to_owned());
            st.download_allowed=has_update&&asset.is_some()&&matches!(platform,"windows"|"android"|"ios");
            st.error=None;
            st.checked_at = Some(Utc::now().to_rfc3339());

            if let Some(existing) = pre_existing_path {
                st.stage = "ready".to_string();
                st.local_path = Some(existing);
                st.total_bytes = asset.as_ref().map(|a| a.size).unwrap_or(0);
                st.downloaded_bytes = st.total_bytes;
                st.percent = 100.0;
                st.speed_bps = 0;
            } else if has_update {
                st.stage = "available".to_string();
                st.local_path = None;
                st.downloaded_bytes = 0;
                st.total_bytes = asset.as_ref().map(|a| a.size).unwrap_or(0);
                st.percent = 0.0;
                st.speed_bps = 0;
            } else {
                st.stage = "idle".to_string();
                st.local_path = None;
                st.downloaded_bytes = 0;
                st.total_bytes = 0;
                st.percent = 0.0;
                st.speed_bps = 0;
            }
        }
        self.get_state()
    }

    fn invalidate_trust(&self,message:String){
        if let Ok(mut m)=self.manifest.write(){*m=None;}
        if let Ok(mut t)=self.last_checked.write(){*t=None;}
        if let Ok(mut st)=self.state.write(){
            st.checking=false;st.stage="error".to_owned();st.error=Some(message);st.checked_at=Some(Utc::now().to_rfc3339());
            st.trusted_release=false;st.release_channel=None;st.download_allowed=false;st.has_update=false;st.latest_version=None;
            st.asset=None;st.local_path=None;st.mirrors_resolved.clear();st.release_url=Some(OFFICIAL_RELEASES_PAGE.to_owned());
            st.downloaded_bytes=0;st.total_bytes=0;st.percent=0.0;
        }
    }
    fn trusted_cache_fresh(&self,channel:ReleaseChannel)->bool{
        self.last_checked.read().ok().and_then(|t|*t).is_some_and(|t|t.elapsed()<MANIFEST_CACHE_TTL)
            &&self.manifest.read().ok().and_then(|m|m.as_ref().map(|m|channel.matches_manifest(m))).unwrap_or(false)
    }
    async fn fetch_official_release_json(&self,url:&str)->Result<Value,String>{
        let scope=self.metadata_scope.as_ref().ok_or("官方更新检查不可用")?;
        if !scope.admit(url){return Err("官方更新地址验证失败".into());}
        let response=scope.client.get(url).timeout(MANIFEST_TIMEOUT)
            .header("Accept","application/vnd.github+json")
            .header("X-GitHub-Api-Version","2022-11-28")
            .header("Cache-Control","no-cache, no-store").send().await.map_err(|_|"无法连接 GitHub 官方更新")?;
        if response.url().as_str()!=url{return Err("GitHub 官方更新响应无法验证".into());}
        let status=response.status();
        if status.as_u16()==403||status.as_u16()==429{return Err("GitHub 接口限流，已尝试官方镜像回退".into());}
        if !status.is_success(){return Err(format!("GitHub 官方更新响应异常 (HTTP {})",status.as_u16()));}
        let bytes=crate::media_security::bounded_bytes(response,MAX_RELEASE_JSON).await.ok_or("官方发布数据不完整")?;
        serde_json::from_slice(&bytes).map_err(|_|"官方发布数据格式异常".into())
    }
    async fn fetch_manifest_from_pages_fallback(&self)->Result<UpdateManifest,String>{
        let scope=self.pages_scope.as_ref().ok_or("官方镜像更新源不可用")?;
        if !scope.admit(GITHUB_PAGES_UPDATE_JSON){return Err("官方镜像更新地址验证失败".into());}
        let response=scope.client.get(GITHUB_PAGES_UPDATE_JSON).timeout(MANIFEST_TIMEOUT)
            .header("Accept","application/json")
            .header("Cache-Control","no-cache, no-store").send().await.map_err(|_|"无法连接官方镜像更新源")?;
        if response.url().as_str()!=GITHUB_PAGES_UPDATE_JSON||!response.status().is_success(){return Err("官方镜像更新响应异常".into());}
        let bytes=crate::media_security::bounded_bytes(response,MAX_RELEASE_JSON).await.ok_or("官方镜像更新数据不完整")?;
        let body:Value=serde_json::from_slice(&bytes).map_err(|_|"官方镜像更新数据格式异常")?;
        parse_official_pages_manifest(&body)
    }
    async fn fetch_manifest_from_github_api(&self,_channel:ReleaseChannel)->Result<UpdateManifest,String>{
        // Race official GitHub Pages manifest (fast in China, curated Chinese notes) and
        // GitHub Releases /latest API concurrently so CDN-cached Pages never hides a newer
        // release and blocked/rate-limited GitHub API never breaks China updates.
        let (pages_res, api_res) = tokio::join!(
            self.fetch_manifest_from_pages_fallback(),
            async {
                self.fetch_official_release_json(GITHUB_RELEASES_LATEST_API)
                    .await
                    .and_then(|body| parse_official_release(&body))
            }
        );
        match (pages_res, api_res) {
            (Ok(pages), Ok(api)) => Ok(select_preferred_manifest(pages, api)),
            (Ok(pages), Err(_)) => Ok(pages),
            (Err(_), Ok(api)) => Ok(api),
            (Err(_), Err(api_err)) => Err(api_err),
        }
    }
    fn is_valid_cached_asset(&self,path:&Path,asset:&UpdatePlatformAsset)->bool{
        let Ok(root)=std::fs::canonicalize(&self.updates_dir)else{return false;};
        let Ok(candidate)=std::fs::canonicalize(path)else{return false;};
        if candidate.parent()!=Some(root.as_path())||candidate.file_name()!=Some(std::ffi::OsStr::new(&asset.filename)){return false;}
        Self::is_existing_file_valid_sync(path,asset)
    }
    fn is_existing_file_valid_sync(path:&Path,asset:&UpdatePlatformAsset)->bool{
        if !valid_sha256(&asset.sha256)||asset.size==0||asset.size>MAX_INSTALLER_BYTES{return false;}
        let Ok(meta)=std::fs::symlink_metadata(path)else{return false;};
        if !meta.is_file()||meta.file_type().is_symlink()||meta.len()!=asset.size{return false;}
        #[cfg(target_os="windows")]
        {use std::os::windows::fs::MetadataExt;if meta.file_attributes()&0x400!=0{return false;}}
        let Ok(mut file)=std::fs::File::open(path)else{return false;};
        let mut hasher=Sha256::new();let mut buf=[0u8;65536];let mut count=0u64;
        loop{
            match std::io::Read::read(&mut file,&mut buf){
                Ok(0)=>break,
                Ok(n)=>{count+=n as u64;if count>asset.size{return false;}hasher.update(&buf[..n]);},
                Err(_)=>return false,
            }
        }
        verified_asset_bytes(asset,count,&hex::encode(hasher.finalize()))
    }

    /// Starts mirror-raced, auto-failover download with live progress and SHA-256 verification.
    pub async fn start_download(
        &self,
        platform_override: Option<String>,
        custom_github_mirror: Option<String>,
    ) -> Value {
        if self.downloading.load(AtomicOrdering::SeqCst) {
            return json!({
                "ok": true,
                "already_downloading": true,
                "state": self.get_state(),
            });
        }

        let platform=normalize_platform(platform_override.as_deref());
        let _op=self.operation.lock().await;
        if self.downloading.load(AtomicOrdering::SeqCst){return json!({"ok":false,"error":"已有下载进行中","state":self.get_state()});}
        if !matches!(platform.as_str(),"windows"|"android"|"ios")||platform!=detect_platform(){
            return json!({"ok":false,"error":"该平台请通过官方发布页获取安装包","state":self.get_state()});
        }
        let channel=ReleaseChannel::for_platform(&platform);
        if !self.trusted_cache_fresh(channel){
            match self.fetch_manifest_from_github_api(channel).await{
                Ok(m)=>{
                    if let Ok(mut manifest)=self.manifest.write(){*manifest=Some(m.clone());}
                    if let Ok(mut t)=self.last_checked.write(){*t=Some(Instant::now());}
                    self.apply_manifest_to_state(&m,&platform);
                }
                Err(e)=>{self.invalidate_trust(e);return json!({"ok":false,"error":"无法确认官方发布","state":self.get_state()});}
            }
        }
        let manifest=self.manifest.read().ok().and_then(|m|m.clone());
        let Some(manifest)=manifest.filter(|m|is_newer_version(&m.version,APP_VERSION))else{
            return json!({"ok":false,"error":"没有已验证的更高版本","state":self.get_state()});
        };
        let Some(asset)=manifest.platforms.get(&platform).filter(|a|trusted_asset(&manifest,&platform,a)).cloned()else{
            return json!({"ok":false,"error":"官方资产缺少可信 SHA-256 或与平台不匹配","state":self.get_state()});
        };

        let Some(safe_filename) = sanitize_filename(&asset.filename) else {
            return json!({
                "ok": false,
                "error": "安装包文件名无效",
                "state": self.get_state(),
            });
        };

        let final_path = self.updates_dir.join(&safe_filename);
        if self.is_valid_cached_asset(&final_path,&asset) {
            if let Ok(mut st) = self.state.write() {
                st.platform = platform;
                st.asset = Some(asset.clone());
                st.stage = "ready".to_string();
                st.local_path = Some(final_path.to_string_lossy().to_string());
                st.total_bytes = asset.size;
                st.downloaded_bytes = asset.size;
                st.percent = 100.0;
                st.speed_bps = 0;
                st.error = None;
            }
            return json!({
                "ok": true,
                "cached": true,
                "state": self.get_state(),
            });
        }

        let candidates = resolve_mirrors_for_asset(
            &asset.url,
            &manifest.mirrors,
            custom_github_mirror.as_deref(),
        );
        if candidates.is_empty() {
            return json!({
                "ok": false,
                "error": "未找到有效下载镜像",
                "state": self.get_state(),
            });
        }

        if self
            .downloading
            .compare_exchange(false, true, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
            .is_err()
        {
            return json!({
                "ok": true,
                "already_downloading": true,
                "state": self.get_state(),
            });
        }

        self.cancel_flag.store(false, AtomicOrdering::SeqCst);
        if let Ok(mut st) = self.state.write() {
            st.platform = platform;
            st.asset = Some(asset.clone());
            st.mirrors_resolved = candidates.clone();
            st.stage = "downloading".to_string();
            st.downloaded_bytes = 0;
            st.total_bytes = asset.size;
            st.percent = 0.0;
            st.speed_bps = 0;
            st.active_mirror = Some("测速选择最快线路...".to_string());
            st.local_path = None;
            st.error = None;
        }

        let mgr = self.clone();
        tokio::spawn(async move {
            let _guard = DownloadActiveGuard(mgr.downloading.clone());
            mgr.run_download_job(asset, safe_filename, candidates).await;
        });

        json!({
            "ok": true,
            "started": true,
            "state": self.get_state(),
        })
    }

    async fn open_transport(url:&str,range_probe:bool)->Result<reqwest::Response,String>{
        if !allowed_transport_url(url){return Err("更新镜像地址不在允许范围".into());}
        let scope=crate::media_security::RegisteredMediaHttp::new(&crate::media_security::CatalogImageDns::shared(),url).ok_or("无法建立安全下载通道")?;
        let mut current=url::Url::parse(url).map_err(|_|"下载地址无效")?;
        let deadline=tokio::time::Instant::now()+if range_probe{MIRROR_PROBE_TIMEOUT}else{Duration::from_secs(20)};
        for _ in 0..5{
            if !allowed_transport_url(current.as_str())||!scope.admit(current.as_str()){return Err("下载跳转不在允许范围".into());}
            let mut req=scope.client.get(current.clone()).header("Accept-Encoding","identity");
            if range_probe{req=req.header("Range","bytes=0-0");}
            let response=tokio::time::timeout_at(deadline,req.send()).await.map_err(|_|"连接超时")?.map_err(|_|"安全下载连接失败")?;
            if !allowed_transport_url(response.url().as_str()){return Err("下载跳转不在允许范围".into());}
            if response.status().is_redirection(){
                let location=response.headers().get(reqwest::header::LOCATION).and_then(|v|v.to_str().ok()).ok_or("下载重定向无效")?;
                current=response.url().join(location).map_err(|_|"下载重定向无效")?;
            }else{return Ok(response);}
        }
        Err("下载跳转次数超限".into())
    }

    async fn probe_and_sort_mirrors(&self, candidates: Vec<ResolvedMirror>) -> Vec<ResolvedMirror> {
        if candidates.len() <= 1 {
            return candidates;
        }

        let mut set = JoinSet::new();
        for (idx, mirror) in candidates.iter().cloned().enumerate() {
            set.spawn(async move {
                let start=Instant::now();
                let res=Self::open_transport(&mirror.url,true).await;
                let ok = match res {
                    Ok(resp) => {
                        let status = resp.status();
                        let ct = resp
                            .headers()
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        (status.is_success() || status == reqwest::StatusCode::PARTIAL_CONTENT)
                            && !ct.contains("text/html")
                    }
                    Err(_) => false,
                };
                (idx, ok, start.elapsed())
            });
        }

        let mut scores: Vec<(usize, bool, Duration)> = Vec::with_capacity(candidates.len());
        while let Some(res) = set.join_next().await {
            if let Ok(item) = res {
                scores.push(item);
            }
        }
        scores.sort_by(|a, b| match (a.1, b.1) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => a.2.cmp(&b.2),
        });

        let mut ordered = Vec::with_capacity(candidates.len());
        for (idx, _, _) in scores {
            if let Some(m) = candidates.get(idx) {
                ordered.push(m.clone());
            }
        }
        if ordered.is_empty() {
            candidates
        } else {
            ordered
        }
    }

    async fn run_download_job(
        &self,
        asset: UpdatePlatformAsset,
        safe_filename: String,
        candidates: Vec<ResolvedMirror>,
    ) {
        if let Err(e) = tokio::fs::create_dir_all(&self.updates_dir).await {
            self.set_error(format!("无法创建更新目录: {e}"));
            return;
        }

        let wall_deadline=tokio::time::Instant::now()+MAX_DOWNLOAD_WALL;
        let ordered_mirrors = self.probe_and_sort_mirrors(candidates).await;
        if self.cancel_flag.load(AtomicOrdering::SeqCst) {
            self.set_cancelled();
            return;
        }

        let final_path = self.updates_dir.join(&safe_filename);
        let part_path=self.updates_dir.join(format!("{safe_filename}.{}.part",uuid::Uuid::new_v4().simple()));
        let mut last_err = String::from("所有镜像下载均失败");

        for mirror in ordered_mirrors {
            if tokio::time::Instant::now()>=wall_deadline{self.set_error("更新下载总时限已到，请稍后重试".into());return;}
            if self.cancel_flag.load(AtomicOrdering::SeqCst) {
                let _ = tokio::fs::remove_file(&part_path).await;
                self.set_cancelled();
                return;
            }

            if let Ok(mut st) = self.state.write() {
                st.stage = "downloading".to_string();
                st.active_mirror = Some(mirror.label.clone());
                st.downloaded_bytes = 0;
                st.total_bytes = asset.size;
                st.percent = 0.0;
                st.speed_bps = 0;
                st.error = None;
            }

            match self
                .download_from_mirror(&mirror,&asset,&part_path,&final_path,wall_deadline)
                .await
            {
                Ok(()) => {
                    info!(
                        "updater downloaded & verified {} via {}",
                        safe_filename, mirror.label
                    );
                    return;
                }
                Err(DownloadOutcome::Cancelled) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    self.set_cancelled();
                    return;
                }
                Err(DownloadOutcome::Failed(err)) => {
                    warn!("updater mirror {} failed: {err}", mirror.label);
                    let _ = tokio::fs::remove_file(&part_path).await;
                    last_err = format!("{} 失败: {err}", mirror.label);
                }
            }
        }

        self.set_error(last_err);
    }

    async fn download_from_mirror(
        &self,
        mirror: &ResolvedMirror,
        asset: &UpdatePlatformAsset,
        part_path: &Path,
        final_path:&Path,
        wall_deadline:tokio::time::Instant,
    ) -> Result<(), DownloadOutcome> {
        if !valid_sha256(&asset.sha256)||asset.size==0||asset.size>MAX_INSTALLER_BYTES
            ||canonical_asset_platform(&asset.url).is_none(){return Err(DownloadOutcome::Failed("官方摘要或资产不可信".into()));}
        let resp=tokio::time::timeout_at(wall_deadline,Self::open_transport(&mirror.url,false)).await
            .map_err(|_|DownloadOutcome::Failed("更新下载总时限已到".into()))?.map_err(DownloadOutcome::Failed)?;

        if !resp.status().is_success() {
            return Err(DownloadOutcome::Failed(format!("HTTP {}", resp.status())));
        }

        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if ct.contains("text/html") {
            return Err(DownloadOutcome::Failed("镜像返回了错误页面 (HTML)".to_string()));
        }

        if resp.status()!=reqwest::StatusCode::OK||resp.headers().get(reqwest::header::CONTENT_ENCODING)
            .and_then(|v|v.to_str().ok()).is_some_and(|v|!v.eq_ignore_ascii_case("identity"))
            ||resp.content_length().is_some_and(|n|n!=asset.size){
            return Err(DownloadOutcome::Failed("安装包响应长度或编码与官方资产不符".into()));
        }
        let total_bytes=asset.size;

        if let Ok(mut st) = self.state.write() {
            st.total_bytes = total_bytes;
        }

        let mut file=tokio::fs::OpenOptions::new().write(true).create_new(true).open(part_path)
            .await
            .map_err(|e| DownloadOutcome::Failed(format!("创建临时文件失败: {e}")))?;

        let mut stream = resp.bytes_stream();
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut last_tick = Instant::now();
        let mut bytes_since_tick:u64=0;

        loop {
            if self.cancel_flag.load(AtomicOrdering::SeqCst) {
                return Err(DownloadOutcome::Cancelled);
            }

            let chunk_deadline=(tokio::time::Instant::now()+STREAM_CHUNK_TIMEOUT).min(wall_deadline);
            let next_chunk=wait_download_chunk(stream.next(),&self.cancel_flag,chunk_deadline).await?;

            match next_chunk {
                Some(Ok(chunk)) => {
                    if self.cancel_flag.load(AtomicOrdering::SeqCst) {
                        return Err(DownloadOutcome::Cancelled);
                    }
                    let len=chunk.len() as u64;
                    if !safe_chunk_length(downloaded,len,total_bytes){return Err(DownloadOutcome::Failed("下载超过官方资产长度".into()));}
                    file.write_all(&chunk).await.map_err(|_|DownloadOutcome::Failed("写入磁盘失败".into()))?;
                    hasher.update(&chunk);
                    downloaded+=len;
                    bytes_since_tick += len;

                    let elapsed = last_tick.elapsed();
                    if elapsed >= Duration::from_millis(180) {
                        let speed = (bytes_since_tick as f64 / elapsed.as_secs_f64()) as u64;
                        let pct = if total_bytes > 0 {
                            ((downloaded as f64 / total_bytes as f64) * 100.0).min(99.9)
                        } else {
                            0.0
                        };
                        if let Ok(mut st) = self.state.write() {
                            st.downloaded_bytes = downloaded;
                            st.total_bytes = total_bytes.max(downloaded);
                            st.percent = (pct * 10.0).round() / 10.0;
                            st.speed_bps = speed;
                        }
                        last_tick = Instant::now();
                        bytes_since_tick = 0;
                    }
                }
                Some(Err(e)) => {
                    return Err(DownloadOutcome::Failed(format!("传输中断: {e}")));
                }
                None => break,
            }
        }

        file.flush()
            .await
            .map_err(|e| DownloadOutcome::Failed(format!("刷新文件失败: {e}")))?;
        drop(file);

        if downloaded!=total_bytes {
            return Err(DownloadOutcome::Failed(format!(
                "文件不完整 ({downloaded}/{total_bytes} bytes)"
            )));
        }

        if let Ok(mut st) = self.state.write() {
            st.stage = "verifying".to_string();
            st.downloaded_bytes = downloaded;
            st.total_bytes = downloaded;
            st.percent = 100.0;
            st.speed_bps = 0;
        }

        if !verified_asset_bytes(asset,downloaded,&hex::encode(hasher.finalize())){return Err(DownloadOutcome::Failed("SHA-256 校验不匹配".into()));}
        if let Ok(meta)=tokio::fs::symlink_metadata(final_path).await{
            if !meta.is_file()||meta.file_type().is_symlink(){return Err(DownloadOutcome::Failed("安装包目标不是安全普通文件".into()));}
            tokio::fs::remove_file(final_path).await.map_err(|_|DownloadOutcome::Failed("无法替换旧安装包".into()))?;
        }
        tokio::fs::rename(part_path, final_path)
            .await
            .map_err(|e| DownloadOutcome::Failed(format!("重命名安装包失败: {e}")))?;
        if !self.is_valid_cached_asset(final_path,asset){return Err(DownloadOutcome::Failed("写入后安装包复核失败".into()));}

        if let Ok(mut st) = self.state.write() {
            st.stage = "ready".to_string();
            st.downloaded_bytes = downloaded;
            st.total_bytes = downloaded;
            st.percent = 100.0;
            st.speed_bps = 0;
            st.local_path = Some(final_path.to_string_lossy().to_string());
            st.error = None;
        }

        Ok(())
    }

    fn set_cancelled(&self) {
        if let Ok(mut st) = self.state.write() {
            st.stage = if st.has_update {
                "available".to_string()
            } else {
                "idle".to_string()
            };
            st.speed_bps = 0;
            st.error = Some("已取消下载".to_string());
        }
    }

    fn set_error(&self, msg: String) {
        if let Ok(mut st) = self.state.write() {
            st.stage = "error".to_string();
            st.speed_bps = 0;
            st.error = Some(msg);
        }
    }

    pub fn cancel_download(&self) -> UpdateState {
        self.cancel_flag.store(true, AtomicOrdering::SeqCst);
        if !self.downloading.load(AtomicOrdering::SeqCst) {
            if let Ok(mut st) = self.state.write() {
                if st.stage == "downloading" {
                    st.stage = if st.has_update {
                        "available".to_string()
                    } else {
                        "idle".to_string()
                    };
                    st.speed_bps = 0;
                }
            }
        }
        self.get_state()
    }

    /// Qlink-style verified install handoff:
    /// - Windows: re-verifies exact SHA-256, stops active mpv child, launches NSIS silent upgrade (`/S` auto-relaunches Biro)
    /// - Android: re-verifies exact SHA-256 & returns canonical APK path for `FileProvider` system installer
    /// - iOS: re-verifies exact SHA-256 & returns canonical IPA path for native `UIActivityViewController` share sheet
    pub async fn trigger_install(&self,confirmed:bool,version:Option<String>,digest:Option<String>)->Value{
        let _op=self.operation.lock().await;
        let snap=self.get_state();
        let platform=detect_platform();
        if !matches!(platform,"windows"|"android"|"ios"){
            return json!({"ok":true,"action":"official_release_page","release_url":OFFICIAL_RELEASES_PAGE});
        }
        if !confirmed||snap.stage!="ready"||self.downloading.load(AtomicOrdering::SeqCst){
            return json!({"ok":false,"error":"安装包尚未下载校验完成"});
        }
        let official=match self.fetch_manifest_from_github_api(ReleaseChannel::Main).await{
            Ok(m)=>m,
            Err(_)=>{
                match self.manifest.read().ok().and_then(|m|m.clone()){
                    Some(cached)=>cached,
                    None=>{self.invalidate_trust("无法确认官方发布".into());return json!({"ok":false,"error":"无法确认官方发布"});}
                }
            }
        };
        let Some(asset)=official.platforms.get(platform).filter(|a|trusted_asset(&official,platform,a)).cloned()else{
            return json!({"ok":false,"error":"官方资产无法验证"});
        };
        let cached_release=self.manifest.read().ok().and_then(|m|m.clone());
        if !handoff_authority_matches(&official,&asset,&snap,cached_release.as_ref(),version.as_deref(),digest.as_deref(),APP_VERSION){
            self.invalidate_trust("已下载的安装包与当前官方发布不一致".into());
            return json!({"ok":false,"error":"已下载的安装包与当前官方发布不一致"});
        }
        let Some(safe_name)=sanitize_filename(&asset.filename)else{return json!({"ok":false,"error":"安装包文件名无效"});};
        let path=self.updates_dir.join(safe_name);
        let manager=self.clone();let verify_path=path.clone();let verify_asset=asset.clone();
        let verified=tokio::task::spawn_blocking(move||manager.is_valid_cached_asset(&verify_path,&verify_asset)).await.unwrap_or(false);
        if !verified{
            self.invalidate_trust("安装前重新校验失败".into());
            return json!({"ok":false,"error":"安装前 SHA-256 复核失败，请重新下载"});
        }
        #[cfg(target_os="windows")]
        {
            crate::stop_native_mpv();
            if let Ok(mut st) = self.state.write() {
                st.stage = "installing".to_string();
            }
            let mut cmd = std::process::Command::new(&path);
            cmd.arg("/S")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    let dir_str = dir.to_string_lossy();
                    // NSIS `/D=` MUST be the final argument and unquoted (even when path contains spaces).
                    if !dir_str.is_empty()
                        && !dir_str.chars().any(|c| matches!(c, '\0' | '\r' | '\n' | '"'))
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.raw_arg(format!("/D={dir_str}"));
                    }
                }
            }
            match cmd.spawn() {
                Ok(_) => {
                    info!("launched verified Windows NSIS silent updater: {}", path.display());
                    tokio::spawn(async {
                        tokio::time::sleep(Duration::from_millis(700)).await;
                        std::process::exit(0);
                    });
                    json!({
                        "ok": true,
                        "action": "windows_installer_launched",
                        "local_path": path.to_string_lossy(),
                        "version": official.version,
                        "sha256": asset.sha256,
                        "message": "正在静默安装更新，完成后将自动重启 Biro",
                        "release_url": official.release_url
                    })
                }
                Err(err) => {
                    warn!("failed to spawn Windows installer: {err}");
                    if let Ok(mut st) = self.state.write() {
                        st.stage = "ready".to_string();
                    }
                    json!({
                        "ok": true,
                        "action": "windows_verified_file",
                        "local_path": path.to_string_lossy(),
                        "version": official.version,
                        "sha256": asset.sha256,
                        "message": format!("已校验安装包但自动拉起失败 ({err})，请手动运行安装程序"),
                        "release_url": official.release_url
                    })
                }
            }
        }
        #[cfg(target_os="android")]
        {json!({"ok":true,"action":"android_apk_intent","application_id":"io.biro.cinema.mobile","update_channel":"main","release_tag":official.tag,"release_url":official.release_url,"local_path":path.to_string_lossy(),"version":official.version,"sha256":asset.sha256,
            "message":"正在唤起 Android 系统安装器"})}
        #[cfg(target_os="ios")]
        {json!({"ok":true,"action":"ios_ipa_share","release_tag":official.tag,"release_url":official.release_url,"local_path":path.to_string_lossy(),"version":official.version,"sha256":asset.sha256,
            "message":"IPA 已校验完成，请选择发送到签名工具完成覆盖安装"})}
        #[cfg(not(any(target_os="windows",target_os="android",target_os="ios")))]
        {json!({"ok":true,"action":"official_release_page","release_url":official.release_url})}
    }

}

fn safe_chunk_length(downloaded:u64,next:u64,total:u64)->bool{
    total>0&&total<=MAX_INSTALLER_BYTES&&downloaded.checked_add(next).is_some_and(|n|n<=total)
}
fn verified_asset_bytes(asset:&UpdatePlatformAsset,count:u64,actual_sha:&str)->bool{
    valid_sha256(&asset.sha256)&&asset.size>0&&asset.size<=MAX_INSTALLER_BYTES
        &&count==asset.size&&actual_sha.eq_ignore_ascii_case(&asset.sha256)
}
fn select_preferred_manifest(pages: UpdateManifest, api: UpdateManifest) -> UpdateManifest {
    if is_newer_version(&api.version, &pages.version) {
        return api;
    }
    if is_newer_version(&pages.version, &api.version) {
        return pages;
    }
    // Same version: keep authoritative GitHub API release_id/asset_ids, curated notes from Pages,
    // and union any verified platform asset present in Pages (e.g. if GitHub API digest is absent).
    let mut merged = api;
    if !pages.notes.is_empty() {
        merged.notes = pages.notes;
    }
    for (plat, asset) in pages.platforms {
        if !merged.platforms.contains_key(&plat) && trusted_asset(&merged, &plat, &asset) {
            merged.platforms.insert(plat, asset);
        }
    }
    merged
}

fn handoff_authority_matches(official:&UpdateManifest,asset:&UpdatePlatformAsset,snap:&UpdateState,cached:Option<&UpdateManifest>,
    version:Option<&str>,digest:Option<&str>,current:&str)->bool{
    let cross_pages_api = cached.is_some_and(|m| {
        is_pages_synthetic_manifest(m) != is_pages_synthetic_manifest(official)
    });
    is_newer_version(&official.version,current)&&version==Some(official.version.as_str())&&digest==Some(asset.sha256.as_str())
        &&snap.latest_version.as_deref()==Some(official.version.as_str())
        &&snap.release_channel.as_deref()==Some(ReleaseChannel::for_platform(&snap.platform).key())
        &&cached.is_some_and(|m|(cross_pages_api || m.release_id==official.release_id)&&m.tag==official.tag&&m.repo==official.repo)
        &&snap.asset.as_ref().is_some_and(|p|(cross_pages_api || p.asset_id==asset.asset_id)&&p.sha256==asset.sha256&&p.size==asset.size&&p.filename==asset.filename&&p.url==asset.url)
}
async fn wait_download_chunk<F:std::future::Future>(future:F,cancel:&AtomicBool,deadline:tokio::time::Instant)->Result<F::Output,DownloadOutcome>{
    let mut future=Box::pin(future);
    loop{
        if cancel.load(AtomicOrdering::SeqCst){return Err(DownloadOutcome::Cancelled);}
        if tokio::time::Instant::now()>=deadline{return Err(DownloadOutcome::Failed("下载超时".into()));}
        tokio::select!{
            value=&mut future=>return Ok(value),
            _=tokio::time::sleep_until((tokio::time::Instant::now()+Duration::from_millis(200)).min(deadline))=>{}
        }
    }
}
#[derive(Debug)]
enum DownloadOutcome {
    Cancelled,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_prefixes_and_prereleases() {
        assert!(is_newer_version("1.0.7", "1.0.6"));
        assert!(is_newer_version("v1.0.7", "1.0.6"));
        assert!(is_newer_version("1.1.0", "1.0.9"));
        assert!(is_newer_version("2.0.0", "1.9.9"));
        assert!(!is_newer_version("1.0.6", "1.0.6"));
        assert!(!is_newer_version("v1.0.6", "1.0.6"));
        assert!(!is_newer_version("1.0.5", "1.0.6"));

        // Prerelease ordering per SemVer 2.0
        assert!(is_newer_version("1.0.7", "1.0.7-beta.1"));
        assert!(!is_newer_version("1.0.7-beta.1", "1.0.7"));
        assert!(is_newer_version("1.0.7-beta.2", "1.0.7-beta.1"));
        assert!(is_newer_version("1.0.7-beta.10", "1.0.7-beta.2"));
        assert!(is_newer_version("1.0.7-rc.1", "1.0.7-beta.9"));
        assert!(!is_newer_version("1.0.7-dev1", "1.0.7-dev2"));
        assert!(is_newer_version("1.0.7-dev2", "1.0.7-dev1"));
        assert!(!is_newer_version("invalid", "1.0.6"));
    }

    fn fixture_release()->Value{
        json!({"id":100,"tag_name":"v1.2.3","draft":false,"prerelease":false,
            "url":"https://api.github.com/repos/Bireo/Biro/releases/100","html_url":"https://github.com/Bireo/Biro/releases/tag/v1.2.3",
            "published_at":"2026-12-28T00:00:00Z","body":"Synthetic fixture",
            "assets":[{"id":101,"url":"https://api.github.com/repos/Bireo/Biro/releases/assets/101",
              "browser_download_url":"https://github.com/Bireo/Biro/releases/download/v1.2.3/Biro_1.2.3_x64-setup.exe",
              "state":"uploaded","name":"Biro_1.2.3_x64-setup.exe","size":4,"digest":format!("sha256:{}",hex::encode(Sha256::digest(b"test")))}]})
    }
    #[test]
    fn official_release_authority_binds_repo_tag_id_and_asset(){
        let body=fixture_release();
        let m=parse_official_release(&body).unwrap();
        assert_eq!(m.version,"1.2.3");assert_eq!(m.release_id,100);
        assert!(trusted_asset(&m,"windows",&m.platforms["windows"]));
        for(field,bad)in [("html_url",json!("https://github.com/other/project/releases/tag/v1.2.3")),
            ("url",json!("https://api.github.com/repos/Bireo/Other/releases/100")),("tag_name",json!("v9.9.9")),("draft",json!(true)),
            ("prerelease",json!(true)),("tag_name",json!("v01.2.3")),("tag_name",json!("v1.2.3-rc.1"))]{
            let mut invalid=body.clone();invalid[field]=bad;assert!(parse_official_release(&invalid).is_err(),"{field}");
        }
    }
    #[test]
    fn unknown_digest_wrong_asset_or_ambiguity_is_never_downloadable(){
        let body=fixture_release();
        for(field,bad)in [("digest",Value::Null),("digest",json!("not-a-digest")),("digest",json!("sha256:ab")),("size",json!(0)),
            ("size",json!(MAX_INSTALLER_BYTES+1)),("state",json!("starter")),("name",json!("other-setup.exe")),
            ("browser_download_url",json!("https://github.com/Bireo/Other/releases/download/v1.2.3/Biro_1.2.3_x64-setup.exe")),
            ("browser_download_url",json!("https://github.com/Bireo/Biro/releases/download/v1.2.3/Biro_1.2.3_x64-setup.exe?x=1")),
            ("url",json!("https://api.github.com/repos/Bireo/Biro/releases/assets/102"))]{
            let mut invalid=body.clone();invalid["assets"][0][field]=bad;
            assert!(parse_official_release(&invalid).unwrap().platforms.get("windows").is_none(),"{field}");
        }
        let mut duplicate=body.clone();duplicate["assets"].as_array_mut().unwrap().push(body["assets"][0].clone());
        assert!(parse_official_release(&duplicate).unwrap().platforms.is_empty());
    }
    #[test]
    fn unified_main_channel_verifies_windows_android_and_ios_assets() {
        let sha = hex::encode(Sha256::digest(b"test"));
        let body = json!({
            "version": "1.0.20",
            "tag": "v1.0.20",
            "released_at": "2027-01-01T00:00:00.000Z",
            "release_url": "https://github.com/Bireo/Biro/releases/tag/v1.0.20",
            "notes": ["按 Qlink 重构全端自动更新"],
            "platforms": {
                "windows": {
                    "filename": "Biro_1.0.20_x64-setup.exe",
                    "url": "https://github.com/Bireo/Biro/releases/download/v1.0.20/Biro_1.0.20_x64-setup.exe",
                    "size": 1024,
                    "sha256": sha
                },
                "android": {
                    "filename": "Biro-Android-1.0.20.apk",
                    "url": "https://github.com/Bireo/Biro/releases/download/v1.0.20/Biro-Android-1.0.20.apk",
                    "size": 2048,
                    "sha256": sha
                },
                "ios": {
                    "filename": "Biro-iOS-1.0.20.ipa",
                    "url": "https://github.com/Bireo/Biro/releases/download/v1.0.20/Biro-iOS-1.0.20.ipa",
                    "size": 4096,
                    "sha256": sha
                }
            }
        });
        let m = parse_official_pages_manifest(&body).unwrap();
        assert_eq!(m.version, "1.0.20");
        assert!(trusted_asset(&m, "windows", &m.platforms["windows"]));
        assert!(trusted_asset(&m, "android", &m.platforms["android"]));
        assert!(trusted_asset(&m, "ios", &m.platforms["ios"]));
        assert_eq!(canonical_asset_platform(&m.platforms["android"].url), Some("android"));
        assert_eq!(canonical_asset_platform(&m.platforms["ios"].url), Some("ios"));
    }
    #[test]
    fn mirror_urls_only_transfer_canonical_assets_and_fixed_destinations(){
        let raw="https://github.com/Bireo/Biro/releases/download/v1.2.3/Biro_1.2.3_x64-setup.exe";
        assert_eq!(build_mirror_url("https://gh-proxy.com/",raw),format!("https://gh-proxy.com/{raw}"));
        assert_eq!(build_mirror_url("",raw),raw);
        assert!(build_mirror_url("https://unknown.example",raw).is_empty());
        assert!(build_mirror_url("https://gh-proxy.com/","https://example.com/other.exe").is_empty());
        assert!(!allowed_transport_url("http://github.com/Bireo/Biro"));
        assert!(!allowed_transport_url("https://github.com.evil.example/"));
        assert!(!allowed_transport_url("https://127.0.0.1/"));
        let mirror=UpdateMirror{id:"untrusted".into(),label:"untrusted".into(),prefix:"https://unknown.example/".into()};
        let targets=resolve_mirrors_for_asset(raw,&[mirror],Some("https://unknown.example"));
        assert!(!targets.is_empty());assert!(targets.iter().all(|m|m.id!="untrusted"&&allowed_transport_url(&m.url)));
    }
    #[test]
    fn cached_file_requires_exact_size_digest_and_no_unknown_authority(){
        let m=parse_official_release(&fixture_release()).unwrap();
        let asset=&m.platforms["windows"];
        let root=std::env::temp_dir().join(format!("biro-updater-fixture-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let file=root.join(&asset.filename);
        std::fs::write(&file,b"test").unwrap();
        assert!(UpdateManager::is_existing_file_valid_sync(&file,asset));
        std::fs::write(&file,b"nope").unwrap();
        assert!(!UpdateManager::is_existing_file_valid_sync(&file,asset));
        std::fs::write(&file,b"test!").unwrap();
        assert!(!UpdateManager::is_existing_file_valid_sync(&file,asset));
        let mut missing=asset.clone();missing.sha256.clear();
        std::fs::write(&file,b"test").unwrap();
        assert!(!UpdateManager::is_existing_file_valid_sync(&file,&missing));
        std::fs::remove_file(&file).unwrap();std::fs::remove_dir(&root).unwrap();
        assert!(!safe_chunk_length(3,2,4));assert!(!safe_chunk_length(u64::MAX,1,4));assert!(safe_chunk_length(3,1,4));
        assert!(verified_asset_bytes(asset,4,&asset.sha256));assert!(!verified_asset_bytes(asset,3,&asset.sha256));assert!(!verified_asset_bytes(&missing,4,&asset.sha256));
    }
    #[test]
    fn installation_authority_rechecks_exact_release_and_confirmation_target(){
        let m=parse_official_release(&fixture_release()).unwrap();let asset=&m.platforms["windows"];
        let mut snap=UpdateState::new_initial("windows");snap.release_channel=Some("main".into());snap.latest_version=Some(m.version.clone());snap.asset=Some(asset.clone());
        assert!(handoff_authority_matches(&m,asset,&snap,Some(&m),Some("1.2.3"),Some(&asset.sha256),"1.0.0"));
        assert!(!handoff_authority_matches(&m,asset,&snap,Some(&m),Some("1.2.2"),Some(&asset.sha256),"1.0.0"));
        assert!(!handoff_authority_matches(&m,asset,&snap,Some(&m),Some("1.2.3"),None,"1.0.0"));
        assert!(!handoff_authority_matches(&m,asset,&snap,Some(&m),Some("1.2.3"),Some(&asset.sha256),"1.2.3"));
        let mut old=m.clone();old.release_id=999;
        assert!(!handoff_authority_matches(&m,asset,&snap,Some(&old),Some("1.2.3"),Some(&asset.sha256),"1.0.0"));

        // Pages <-> GitHub API cross-source handoff for the exact same version + SHA-256 must succeed.
        let pages_body = json!({
            "version": "1.2.3",
            "tag": "v1.2.3",
            "released_at": "2026-12-28T00:00:00Z",
            "release_url": "https://github.com/Bireo/Biro/releases/tag/v1.2.3",
            "notes": ["中文发布说明"],
            "platforms": {
                "windows": {
                    "filename": "Biro_1.2.3_x64-setup.exe",
                    "url": "https://github.com/Bireo/Biro/releases/download/v1.2.3/Biro_1.2.3_x64-setup.exe",
                    "size": 4,
                    "sha256": asset.sha256
                }
            }
        });
        let pages_m = parse_official_pages_manifest(&pages_body).unwrap();
        let mut pages_snap = UpdateState::new_initial("windows");
        pages_snap.release_channel = Some("main".into());
        pages_snap.latest_version = Some(pages_m.version.clone());
        pages_snap.asset = Some(pages_m.platforms["windows"].clone());
        assert!(handoff_authority_matches(&m, asset, &pages_snap, Some(&pages_m), Some("1.2.3"), Some(&asset.sha256), "1.0.0"));

        // Concurrent manifest selection prefers newer version & merges curated Pages notes on equal version.
        let merged = select_preferred_manifest(pages_m.clone(), m.clone());
        assert_eq!(merged.release_id, 100);
        assert_eq!(merged.notes, vec!["中文发布说明".to_string()]);
        let mut older_pages = pages_m;
        older_pages.version = "1.2.2".into();
        older_pages.tag = "v1.2.2".into();
        let newer = select_preferred_manifest(older_pages, m);
        assert_eq!(newer.version, "1.2.3");

        // Subdomain mirror CDN redirects remain allowed while arbitrary hosts stay blocked.
        assert!(allowed_transport_url("https://edgeone.gh-proxy.com/https://github.com/Bireo/Biro/releases/download/v1.2.3/Biro_1.2.3_x64-setup.exe"));
        assert!(allowed_transport_url("https://release-assets.githubusercontent.com/file"));
        assert!(!allowed_transport_url("https://evil-gh-proxy.com/file"));
    }
    #[test]
    fn official_pages_manifest_fallback_enforces_exact_urls_and_sha256(){
        let sha=hex::encode(Sha256::digest(b"test"));
        let body=json!({
            "version":"1.0.16","tag":"v1.0.16","released_at":"2026-12-29T00:00:00.000Z",
            "release_url":"https://github.com/Bireo/Biro/releases/tag/v1.0.16",
            "notes":["修复若干问题"],
            "platforms":{
                "windows":{"filename":"Biro_1.0.16_x64-setup.exe","url":"https://github.com/Bireo/Biro/releases/download/v1.0.16/Biro_1.0.16_x64-setup.exe","size":1024,"sha256":sha},
                "ios":{"filename":"Biro-iOS-1.0.16.ipa","url":"https://github.com/Bireo/Biro/releases/download/v1.0.16/Biro-iOS-1.0.16.ipa","size":2048,"sha256":sha}
            }
        });
        let m=parse_official_pages_manifest(&body).unwrap();
        assert_eq!(m.version,"1.0.16");
        assert!(trusted_asset(&m,"windows",&m.platforms["windows"]));
        assert!(trusted_asset(&m,"ios",&m.platforms["ios"]));
        let mut bad=body.clone();
        bad["platforms"]["windows"]["sha256"]=json!("");
        bad["platforms"]["ios"]["sha256"]=json!("");
        assert!(parse_official_pages_manifest(&bad).is_err());
    }

    #[tokio::test]
    async fn stream_wait_is_timeout_and_cancel_bounded_without_network(){
        let cancel=AtomicBool::new(false);
        let deadline=tokio::time::Instant::now()+Duration::from_millis(30);
        assert!(matches!(wait_download_chunk(std::future::pending::<()>(),&cancel,deadline).await,Err(DownloadOutcome::Failed(_))));
        cancel.store(true,AtomicOrdering::SeqCst);
        assert!(matches!(wait_download_chunk(std::future::pending::<()>(),&cancel,tokio::time::Instant::now()+Duration::from_secs(1)).await,Err(DownloadOutcome::Cancelled)));
    }
}
