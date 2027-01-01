use serde::{Deserialize, Serialize};
use std::time::Instant;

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
    /// Optional Bearer API token for PanSou instances with `AUTH_ENABLED=true`.
    #[serde(default)]
    pub api_token: String,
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
            api_token: String::new(),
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
    /// Optional Debrid provider (`"realdebrid" | "alldebrid" | "torbox"`) for instant cached 4K HTTP magnet playback on all platforms.
    #[serde(default)]
    pub debrid_provider: String,
    /// Optional Debrid API token/key.
    #[serde(default)]
    pub debrid_api_key: String,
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
            debrid_provider: String::new(),
            debrid_api_key: String::new(),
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

pub(super) fn default_true() -> bool {
    true
}

pub(super) fn default_temp_dir_name() -> String {
    "BiroTempCache".to_string()
}

pub(super) fn default_rqbit_url() -> String {
    "http://127.0.0.1:3030".to_string()
}

pub(super) fn default_priority_policy() -> String {
    "4k_first".to_string()
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn mask_secret(s: &str) -> String {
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
    pub(super) observed:Instant,
}
