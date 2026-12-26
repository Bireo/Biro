//! Full-platform auto-updater backend for Biro (`Bireo/Biro`).
//! Supports zero-VPN China-accessible manifest racing, GitHub Releases API fallback,
//! concurrent mirror probing & failover streaming downloads, SHA-256 verification,
//! Windows NSIS silent in-place upgrade, Android APK FileProvider handoff, and iOS/Web mirror links.

use chrono::Utc;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::task::JoinSet;
use tracing::{info, warn};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "Bireo/Biro";

const MANIFEST_URLS: &[&str] = &[
    "https://bireo.github.io/Biro/update.json",
    "https://gh-proxy.org/https://raw.githubusercontent.com/Bireo/Biro/main/docs/update.json",
    "https://gh-proxy.com/https://raw.githubusercontent.com/Bireo/Biro/main/docs/update.json",
    "https://hk.gh-proxy.org/https://raw.githubusercontent.com/Bireo/Biro/main/docs/update.json",
    "https://cdn.jsdelivr.net/gh/Bireo/Biro@main/docs/update.json",
    "https://raw.githubusercontent.com/Bireo/Biro/main/docs/update.json",
];

const GITHUB_RELEASES_LATEST_API: &str = "https://api.github.com/repos/Bireo/Biro/releases/latest";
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
    pub filename: String,
    pub url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub tag: String,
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
    pub mirrors_resolved: Vec<ResolvedMirror>,
}

impl UpdateState {
    fn new_initial(platform: &str) -> Self {
        Self {
            current_version: APP_VERSION.to_string(),
            platform: platform.to_string(),
            checking: false,
            has_update: false,
            latest_version: None,
            release_url: Some(format!("https://github.com/{}/releases", GITHUB_REPO)),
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
            mirrors_resolved: Vec::new(),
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

fn is_github_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://github.com/")
        || lower.starts_with("https://objects.githubusercontent.com/")
        || lower.starts_with("https://release-assets.githubusercontent.com/")
        || lower.starts_with("https://raw.githubusercontent.com/")
}

pub fn build_mirror_url(prefix: &str, raw_url: &str) -> String {
    let trimmed_url = raw_url.trim();
    let trimmed_prefix = prefix.trim();
    if trimmed_prefix.is_empty() || !is_github_url(trimmed_url) {
        return trimmed_url.to_string();
    }
    if trimmed_url.starts_with(trimmed_prefix) {
        return trimmed_url.to_string();
    }
    if trimmed_prefix.ends_with('/') || trimmed_prefix.ends_with('=') {
        format!("{trimmed_prefix}{trimmed_url}")
    } else {
        format!("{trimmed_prefix}/{trimmed_url}")
    }
}

pub fn resolve_mirrors_for_asset(
    asset_url: &str,
    manifest_mirrors: &[UpdateMirror],
    custom_mirror: Option<&str>,
) -> Vec<ResolvedMirror> {
    let mut combined: Vec<UpdateMirror> = Vec::new();
    if let Some(cm) = custom_mirror.map(str::trim).filter(|s| !s.is_empty()) {
        combined.push(UpdateMirror {
            id: "custom".to_string(),
            label: "自定义加速镜像".to_string(),
            prefix: cm.to_string(),
        });
    }
    combined.extend(manifest_mirrors.iter().cloned());
    combined.extend(default_mirrors());

    let mut seen_urls = HashSet::new();
    let mut out = Vec::new();
    for m in combined {
        let resolved_url = build_mirror_url(&m.prefix, asset_url);
        if seen_urls.insert(resolved_url.clone()) {
            out.push(ResolvedMirror {
                id: m.id,
                label: m.label,
                url: resolved_url,
            });
        }
    }
    out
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
    let base = Path::new(name).file_name()?.to_str()?.trim();
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }
    Some(base.to_string())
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
    client: Client,
    state: Arc<RwLock<UpdateState>>,
    manifest: Arc<RwLock<Option<UpdateManifest>>>,
    last_checked: Arc<RwLock<Option<Instant>>>,
    cancel_flag: Arc<AtomicBool>,
    downloading: Arc<AtomicBool>,
}

impl UpdateManager {
    pub fn new(updates_dir: PathBuf) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .user_agent(format!("Biro/{APP_VERSION}"))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            updates_dir,
            client,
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

    /// Checks for updates using fast China-accessible manifest URLs raced concurrently,
    /// falling back to GitHub Releases API if all static endpoints fail.
    pub async fn check_for_updates(
        &self,
        force: bool,
        platform_override: Option<String>,
    ) -> UpdateState {
        let platform = normalize_platform(platform_override.as_deref());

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
                if let Some(m) = cached_manifest {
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

        match self.fetch_manifest_raced().await {
            Ok(manifest) => {
                if let Ok(mut m) = self.manifest.write() {
                    *m = Some(manifest.clone());
                }
                if let Ok(mut t) = self.last_checked.write() {
                    *t = Some(Instant::now());
                }
                self.apply_manifest_to_state(&manifest, &platform)
            }
            Err(err) => {
                warn!("updater check failed: {err}");
                if let Ok(mut st) = self.state.write() {
                    st.checking = false;
                    st.stage = "error".to_string();
                    st.error = Some(err);
                    st.checked_at = Some(Utc::now().to_rfc3339());
                }
                self.get_state()
            }
        }
    }

    fn apply_manifest_to_state(&self, manifest: &UpdateManifest, platform: &str) -> UpdateState {
        let has_update = is_newer_version(&manifest.version, APP_VERSION);
        let asset = manifest.platforms.get(platform).cloned();
        let mirrors_resolved = asset
            .as_ref()
            .map(|a| resolve_mirrors_for_asset(&a.url, &manifest.mirrors, None))
            .unwrap_or_default();

        // Check if this exact asset was already downloaded cleanly into updates_dir.
        let mut pre_existing_path: Option<String> = None;
        if has_update {
            if let Some(ref a) = asset {
                if let Some(safe_name) = sanitize_filename(&a.filename) {
                    let candidate = self.updates_dir.join(safe_name);
                    if Self::is_existing_file_valid_sync(&candidate, a) {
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
            st.mirrors_resolved = mirrors_resolved;
            st.error = None;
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

    async fn fetch_manifest_raced(&self) -> Result<UpdateManifest, String> {
        let bust = Utc::now().timestamp();
        let mut set = JoinSet::new();
        for &url in MANIFEST_URLS {
            let client = self.client.clone();
            // Cache-bust GitHub Pages & raw/proxy URLs so stale edge POPs never mask fresh releases.
            // (jsDelivr rejects arbitrary query params on some POPs, so rely on Cache-Control there.)
            let u = if url.contains("jsdelivr.net") {
                url.to_string()
            } else {
                format!("{url}?_t={bust}")
            };
            set.spawn(async move {
                let resp = client
                    .get(&u)
                    .timeout(MANIFEST_TIMEOUT)
                    .header("Accept", "application/json")
                    .header("Cache-Control", "no-cache, no-store, max-age=0")
                    .header("Pragma", "no-cache")
                    .send()
                    .await
                    .map_err(|e| format!("{u}: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("{u}: HTTP {}", resp.status()));
                }
                let manifest: UpdateManifest = resp
                    .json()
                    .await
                    .map_err(|e| format!("{u}: invalid json ({e})"))?;
                if manifest.version.trim().is_empty() {
                    return Err(format!("{u}: empty version"));
                }
                Ok::<(String, UpdateManifest), String>((u, manifest))
            });
        }

        let mut last_err = String::from("所有更新源均不可达");
        let mut best: Option<(String, UpdateManifest)> = None;
        let mut grace_deadline: Option<tokio::time::Instant> = None;

        // Pick the highest semver across live mirrors so a fast stale CDN edge
        // never masks a freshly published release on GitHub Pages / gh-proxy!
        loop {
            let next_res = if let Some(deadline) = grace_deadline {
                match tokio::time::timeout_at(deadline, set.join_next()).await {
                    Ok(opt) => opt,
                    Err(_) => break,
                }
            } else {
                set.join_next().await
            };
            let Some(res) = next_res else {
                break;
            };
            match res {
                Ok(Ok((src, manifest))) => {
                    let is_better = match &best {
                        None => true,
                        Some((_, cur)) => is_newer_version(&manifest.version, &cur.version),
                    };
                    if is_better {
                        best = Some((src, manifest));
                    }
                    if let Some((_, cur)) = &best {
                        if is_newer_version(&cur.version, APP_VERSION) {
                            // Fresh newer version confirmed; wait at most 400ms for any even-newer mirror
                            let soon = tokio::time::Instant::now() + Duration::from_millis(400);
                            grace_deadline = Some(match grace_deadline {
                                Some(d) => d.min(soon),
                                None => soon,
                            });
                        } else if grace_deadline.is_none() {
                            // First responder matched/trailed current version — wait up to 4.0s for fresher mirrors!
                            grace_deadline =
                                Some(tokio::time::Instant::now() + Duration::from_millis(4000));
                        }
                    }
                }
                Ok(Err(e)) => last_err = e,
                Err(e) => last_err = format!("join error: {e}"),
            }
        }
        set.abort_all();

        // If static mirrors only returned <= APP_VERSION, double-check GitHub Releases API once
        // so freshly published tags are discovered even if every CDN edge is lagging.
        if let Some((src, manifest)) = best {
            if !is_newer_version(&manifest.version, APP_VERSION) {
                if let Ok(api_manifest) = self.fetch_manifest_from_github_api().await {
                    if is_newer_version(&api_manifest.version, &manifest.version) {
                        info!(
                            "updater manifest upgraded from GitHub Releases API (v{} > stale {} v{})",
                            api_manifest.version, src, manifest.version
                        );
                        return Ok(api_manifest);
                    }
                }
            }
            info!("updater manifest loaded from {src} (v{})", manifest.version);
            return Ok(manifest);
        }

        // All static CDN/proxy URLs failed — synthesize manifest from GitHub Releases API.
        self.fetch_manifest_from_github_api()
            .await
            .map_err(|api_err| format!("检查更新失败：{last_err}; GitHub API: {api_err}"))
    }

    async fn fetch_manifest_from_github_api(&self) -> Result<UpdateManifest, String> {
        let resp = self
            .client
            .get(GITHUB_RELEASES_LATEST_API)
            .timeout(MANIFEST_TIMEOUT)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
        let tag = body
            .get("tag_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let version = tag.trim_start_matches(['v', 'V']).to_string();
        if version.is_empty() {
            return Err("empty tag_name in GitHub release".to_string());
        }

        let released_at = body
            .get("published_at")
            .or_else(|| body.get("created_at"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let release_url = body
            .get("html_url")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"));
        let notes: Vec<String> = body
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().trim_start_matches(['-', '*', '•']).trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .take(20)
            .map(ToString::to_string)
            .collect();

        let mut platforms: HashMap<String, UpdatePlatformAsset> = HashMap::new();
        if let Some(assets) = body.get("assets").and_then(Value::as_array) {
            for item in assets {
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let Some(dl_url) = item.get("browser_download_url").and_then(Value::as_str) else {
                    continue;
                };
                let size = item.get("size").and_then(Value::as_u64).unwrap_or(0);
                let sha256 = item
                    .get("digest")
                    .and_then(Value::as_str)
                    .map(|d| d.trim_start_matches("sha256:").to_string())
                    .unwrap_or_default();

                let lower = name.to_ascii_lowercase();
                let key = if lower.ends_with("-setup.exe") {
                    Some("windows")
                } else if lower.ends_with(".apk") {
                    Some("android")
                } else if lower.ends_with(".ipa") {
                    Some("ios")
                } else {
                    None
                };

                if let Some(k) = key {
                    platforms.insert(
                        k.to_string(),
                        UpdatePlatformAsset {
                            filename: name.to_string(),
                            url: dl_url.to_string(),
                            size,
                            sha256,
                        },
                    );
                }
            }
        }

        Ok(UpdateManifest {
            version,
            tag,
            released_at,
            repo: GITHUB_REPO.to_string(),
            release_url,
            web_url: "https://bireo.github.io/Biro/".to_string(),
            notes,
            mirrors: default_mirrors(),
            platforms,
        })
    }

    fn is_existing_file_valid_sync(path: &Path, asset: &UpdatePlatformAsset) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if !meta.is_file() || meta.len() == 0 {
            return false;
        }
        if !asset.sha256.trim().is_empty() {
            let Ok(mut file) = std::fs::File::open(path) else {
                return false;
            };
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 65536];
            loop {
                match std::io::Read::read(&mut file, &mut buf) {
                    Ok(0) => break,
                    Ok(n) => hasher.update(&buf[..n]),
                    Err(_) => return false,
                }
            }
            let got = hex::encode(hasher.finalize());
            got.eq_ignore_ascii_case(asset.sha256.trim())
        } else if asset.size > 0 {
            meta.len() == asset.size
        } else {
            true
        }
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

        let platform = normalize_platform(platform_override.as_deref());

        // Ensure manifest is available.
        let manifest = match self.manifest.read().ok().and_then(|m| m.clone()) {
            Some(m) => m,
            None => {
                let _ = self
                    .check_for_updates(true, Some(platform.clone()))
                    .await;
                match self.manifest.read().ok().and_then(|m| m.clone()) {
                    Some(m) => m,
                    None => {
                        return json!({
                            "ok": false,
                            "error": self.get_state().error.unwrap_or_else(|| "无法获取更新清单".to_string()),
                            "state": self.get_state(),
                        });
                    }
                }
            }
        };

        let Some(asset) = manifest.platforms.get(&platform).cloned() else {
            return json!({
                "ok": false,
                "error": format!("当前平台 ({platform}) 暂无可用安装包"),
                "state": self.get_state(),
            });
        };

        let Some(safe_filename) = sanitize_filename(&asset.filename) else {
            return json!({
                "ok": false,
                "error": "安装包文件名无效",
                "state": self.get_state(),
            });
        };

        let final_path = self.updates_dir.join(&safe_filename);
        if Self::is_existing_file_valid_sync(&final_path, &asset) {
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

    async fn probe_and_sort_mirrors(&self, candidates: Vec<ResolvedMirror>) -> Vec<ResolvedMirror> {
        if candidates.len() <= 1 {
            return candidates;
        }

        let mut set = JoinSet::new();
        for (idx, mirror) in candidates.iter().cloned().enumerate() {
            let client = self.client.clone();
            set.spawn(async move {
                let start = Instant::now();
                let res = client
                    .get(&mirror.url)
                    .timeout(MIRROR_PROBE_TIMEOUT)
                    .header("Range", "bytes=0-0")
                    .send()
                    .await;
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

        let ordered_mirrors = self.probe_and_sort_mirrors(candidates).await;
        if self.cancel_flag.load(AtomicOrdering::SeqCst) {
            self.set_cancelled();
            return;
        }

        let final_path = self.updates_dir.join(&safe_filename);
        let part_path = self.updates_dir.join(format!("{safe_filename}.part"));
        let mut last_err = String::from("所有镜像下载均失败");

        for mirror in ordered_mirrors {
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
                .download_from_mirror(&mirror, &asset, &part_path, &final_path)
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
        final_path: &Path,
    ) -> Result<(), DownloadOutcome> {
        let resp = tokio::time::timeout(Duration::from_secs(15), self.client.get(&mirror.url).send())
            .await
            .map_err(|_| DownloadOutcome::Failed("连接超时".to_string()))?
            .map_err(|e| DownloadOutcome::Failed(e.to_string()))?;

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

        let total_bytes = resp
            .content_length()
            .filter(|&n| n > 0)
            .or_else(|| (asset.size > 0).then_some(asset.size))
            .unwrap_or(0);

        if let Ok(mut st) = self.state.write() {
            st.total_bytes = total_bytes;
        }

        let mut file = tokio::fs::File::create(part_path)
            .await
            .map_err(|e| DownloadOutcome::Failed(format!("创建临时文件失败: {e}")))?;

        let mut stream = resp.bytes_stream();
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut last_tick = Instant::now();
        let mut bytes_since_tick: u64 = 0;

        loop {
            if self.cancel_flag.load(AtomicOrdering::SeqCst) {
                return Err(DownloadOutcome::Cancelled);
            }

            let next_chunk = tokio::time::timeout(STREAM_CHUNK_TIMEOUT, stream.next())
                .await
                .map_err(|_| DownloadOutcome::Failed("下载流停滞超时".to_string()))?;

            match next_chunk {
                Some(Ok(chunk)) => {
                    if self.cancel_flag.load(AtomicOrdering::SeqCst) {
                        return Err(DownloadOutcome::Cancelled);
                    }
                    file.write_all(&chunk)
                        .await
                        .map_err(|e| DownloadOutcome::Failed(format!("写入磁盘失败: {e}")))?;
                    hasher.update(&chunk);
                    let len = chunk.len() as u64;
                    downloaded += len;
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

        if downloaded == 0 || (total_bytes > 0 && downloaded < total_bytes) {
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

        let expected_sha = asset.sha256.trim();
        if !expected_sha.is_empty() {
            let actual_sha = hex::encode(hasher.finalize());
            if !actual_sha.eq_ignore_ascii_case(expected_sha) {
                return Err(DownloadOutcome::Failed(format!(
                    "SHA-256 校验不匹配 (got {}, expected {})",
                    &actual_sha[..actual_sha.len().min(12)],
                    &expected_sha[..expected_sha.len().min(12)]
                )));
            }
        }

        if final_path.exists() {
            let _ = tokio::fs::remove_file(final_path).await;
        }
        tokio::fs::rename(part_path, final_path)
            .await
            .map_err(|e| DownloadOutcome::Failed(format!("重命名安装包失败: {e}")))?;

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

    /// Triggers platform-appropriate installation for the downloaded (or remote iOS) package.
    pub fn trigger_install(&self) -> Value {
        let snap = self.get_state();

        #[cfg(target_os = "windows")]
        {
            let Some(local_path) = snap.local_path.as_deref() else {
                return json!({
                    "ok": false,
                    "error": "安装包尚未下载完成",
                });
            };
            let path = Path::new(local_path);
            if !path.is_file() || !local_path.to_ascii_lowercase().ends_with(".exe") {
                return json!({
                    "ok": false,
                    "error": "Windows 安装程序文件无效或不存在",
                });
            }

            if let Ok(mut st) = self.state.write() {
                st.stage = "installing".to_string();
                st.error = None;
            }

            match std::process::Command::new(path).arg("/S").spawn() {
                Ok(_) => json!({
                    "ok": true,
                    "action": "windows_silent_installer",
                    "exiting": true,
                }),
                Err(e) => {
                    self.set_error(format!("启动静默安装程序失败: {e}"));
                    json!({
                        "ok": false,
                        "error": format!("启动静默安装程序失败: {e}"),
                    })
                }
            }
        }

        #[cfg(target_os = "android")]
        {
            let Some(local_path) = snap.local_path.as_deref() else {
                return json!({
                    "ok": false,
                    "error": "APK 安装包尚未下载完成",
                });
            };
            let path = Path::new(local_path);
            if !path.is_file() || !local_path.to_ascii_lowercase().ends_with(".apk") {
                return json!({
                    "ok": false,
                    "error": "Android APK 文件无效或不存在",
                });
            }

            if let Ok(mut st) = self.state.write() {
                st.stage = "installing".to_string();
                st.error = None;
            }

            json!({
                "ok": true,
                "action": "android_apk_intent",
                "local_path": local_path,
            })
        }

        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        {
            let download_url = snap
                .mirrors_resolved
                .first()
                .map(|m| m.url.clone())
                .or_else(|| snap.asset.as_ref().map(|a| a.url.clone()))
                .or_else(|| snap.release_url.clone())
                .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases"));
            let release_url = snap
                .release_url
                .clone()
                .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases"));
            let encoded = encode_url_component(&download_url);
            let altstore_url = format!("altstore://install?url={encoded}");
            let sidestore_url = format!("sidestore://install?url={encoded}");

            json!({
                "ok": true,
                "action": "ios_external_url",
                "download_url": download_url,
                "altstore_url": altstore_url,
                "sidestore_url": sidestore_url,
                "release_url": release_url,
            })
        }
    }
}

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

    #[test]
    fn mirror_url_construction_and_deduplication() {
        let raw = "https://github.com/Bireo/Biro/releases/download/v1.0.7/Biro_1.0.7_x64-setup.exe";
        assert_eq!(
            build_mirror_url("https://gh-proxy.com/", raw),
            format!("https://gh-proxy.com/{raw}")
        );
        assert_eq!(
            build_mirror_url("https://gh-proxy.com", raw),
            format!("https://gh-proxy.com/{raw}")
        );
        assert_eq!(build_mirror_url("", raw), raw);

        // Non-GitHub URLs should remain untouched even when a GitHub proxy prefix is supplied.
        let cdn = "https://cdn.example.com/Biro_1.0.7_x64-setup.exe";
        assert_eq!(build_mirror_url("https://gh-proxy.com/", cdn), cdn);

        let resolved = resolve_mirrors_for_asset(
            raw,
            &[UpdateMirror {
                id: "m1".into(),
                label: "Mirror 1".into(),
                prefix: "https://gh-proxy.com/".into(),
            }],
            Some("https://my-proxy.example.com"),
        );
        assert_eq!(resolved[0].id, "custom");
        assert_eq!(
            resolved[0].url,
            format!("https://my-proxy.example.com/{raw}")
        );
        // Deduplicated gh-proxy.com entry should appear only once.
        let gh_com_count = resolved
            .iter()
            .filter(|m| m.url == format!("https://gh-proxy.com/{raw}"))
            .count();
        assert_eq!(gh_com_count, 1);
        assert!(resolved.iter().any(|m| m.url == raw));
    }
}
