//! Shared domain types across all Cinema Core crates.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Supported runtime operating systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformOs {
    Windows,
    Android,
    Ios,
    MacOs,
    Linux,
}

/// GPU vendor classification used for hardware-adaptive policies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Qualcomm,
    ArmMali,
    Unknown,
}

impl GpuVendor {
    pub fn from_pci_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            0x106B => Self::Apple,
            0x5143 => Self::Qualcomm,
            0x13B5 => Self::ArmMali,
            _ => Self::Unknown,
        }
    }
}

/// Thermal pressure levels normalized across desktop, Android ADPF, and iOS ProcessInfo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalState {
    Nominal,
    Fair,
    Moderate,
    Serious,
    Critical,
}

/// Current network transport type to govern prefetch/preload limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    Ethernet,
    Wifi,
    Cellular,
    Offline,
    Unknown,
}

/// Hardware performance tier derived dynamically from live hardware probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareTier {
    MobileTierB,
    MobileTierA,
    DesktopTierB,
    DesktopTierA,
    DesktopTierS,
}

/// Live hardware & display capabilities detected on any host machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os: PlatformOs,
    pub gpu_name: String,
    pub gpu_vendor: GpuVendor,
    pub is_discrete_gpu: bool,
    pub vram_mb: u64,
    pub system_ram_mb: u64,
    pub supports_rtx_video: bool,
    pub supports_vulkan: bool,
    pub supports_d3d11: bool,
    pub supports_metal: bool,
    pub display_width: u32,
    pub display_height: u32,
    pub display_refresh_hz: u32,
    pub display_hdr_enabled: bool,
    pub display_max_luminance_nits: f32,
    pub vrr_enabled: bool,
    pub on_battery: bool,
    pub battery_percent: Option<u8>,
    pub thermal_state: ThermalState,
    pub network_kind: NetworkKind,
}

impl Default for HardwareProfile {
    fn default() -> Self {
        Self {
            os: PlatformOs::Windows,
            gpu_name: "Unknown GPU".into(),
            gpu_vendor: GpuVendor::Unknown,
            is_discrete_gpu: false,
            vram_mb: 0,
            system_ram_mb: 8192,
            supports_rtx_video: false,
            supports_vulkan: true,
            supports_d3d11: false,
            supports_metal: false,
            display_width: 1920,
            display_height: 1080,
            display_refresh_hz: 60,
            display_hdr_enabled: false,
            display_max_luminance_nits: 250.0,
            vrr_enabled: false,
            on_battery: false,
            battery_percent: None,
            thermal_state: ThermalState::Nominal,
            network_kind: NetworkKind::Wifi,
        }
    }
}

/// Primary media category for automatic classification and enhancement hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Movie,
    Series,
    Anime,
    Variety,
    Documentary,
    Unknown,
}

/// Dynamic range metadata extracted from filename, media server, or addon specs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DynamicRange {
    Sdr,
    Hdr10,
    Hdr10Plus,
    Hlg,
    DolbyVision,
}

/// Cross-database external IDs for accurate scraping, Sync, and Danmaku matching.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalIds {
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<u64>,
    pub bangumi_id: Option<u64>,
    pub douban_id: Option<String>,
    pub trakt_id: Option<u64>,
}

/// Technical video/audio stream specs used for UI badges & adaptive heuristics.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSpecs {
    pub resolution: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f32>,
    pub dynamic_range: Vec<DynamicRange>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub container: Option<String>,
    pub has_embedded_ass: bool,
}

impl MediaSpecs {
    pub fn is_hdr(&self) -> bool {
        self.dynamic_range
            .iter()
            .any(|dr| !matches!(dr, DynamicRange::Sdr))
    }

    pub fn is_4k(&self) -> bool {
        self.height.is_some_and(|h| h >= 2000)
            || self
                .resolution
                .as_deref()
                .is_some_and(|r| r.contains("2160") || r.eq_ignore_ascii_case("4k"))
    }
}

/// Intro/outro/recap segment for automatic skip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkipSegment {
    pub kind: SkipKind,
    pub start_sec: f64,
    pub end_sec: f64,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipKind {
    Intro,
    Outro,
    Recap,
    Preview,
}

/// Artwork URLs and BlurHash placeholders for zero-flicker poster walls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtworkSet {
    pub poster_url: Option<String>,
    pub poster_blurhash: Option<String>,
    pub backdrop_url: Option<String>,
    pub backdrop_blurhash: Option<String>,
    pub clear_logo_url: Option<String>,
    pub accent_hex: Option<String>,
}

/// Canonical media item stored in SQLite and rendered in the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    pub kind: MediaKind,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u16>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub rating: Option<f32>,
    pub external_ids: ExternalIds,
    pub artwork: ArtworkSet,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub runtime_sec: Option<u64>,
    pub source_id: String,
    pub source_path: String,
    pub updated_at: DateTime<Utc>,
}

/// Origin type for any playable stream candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Local,
    Smb,
    WebDav,
    Alist,
    Jellyfin,
    Emby,
    StremioAddon,
}

/// External subtitle track attached to a stream candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub id: String,
    pub lang: String,
    pub label: String,
    pub url: String,
    pub format: Option<String>,
    pub is_bilingual: bool,
}

/// Danmaku source hint provided by addon or Dandanplay matcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DanmakuRef {
    pub url: Option<String>,
    pub dandan_episode_id: Option<u64>,
}

/// A concrete playable stream candidate returned by any MediaSource or Addon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamCandidate {
    pub id: String,
    pub source_id: String,
    pub source_kind: SourceKind,
    pub label: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub specs: MediaSpecs,
    pub subtitles: Vec<SubtitleTrack>,
    pub danmaku: Option<DanmakuRef>,
    pub skip_segments: Vec<SkipSegment>,
    pub measured_ttfb_ms: Option<u32>,
}

/// Watch progress state synchronized across devices and Jellyfin/Emby/Trakt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchProgress {
    pub media_id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
    pub selected_audio_track: Option<String>,
    pub selected_subtitle_track: Option<String>,
    pub updated_at: DateTime<Utc>,
}

/// Hybrid Logical Clock timestamp for conflict-free multi-device oplog merging.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlcTimestamp {
    pub physical_ms: u64,
    pub logical: u32,
    pub device_id: String,
}

impl HlcTimestamp {
    pub fn now(device_id: impl Into<String>, last: Option<&HlcTimestamp>) -> Self {
        let now_ms = Utc::now().timestamp_millis().max(0) as u64;
        match last {
            Some(prev) if prev.physical_ms >= now_ms => Self {
                physical_ms: prev.physical_ms,
                logical: prev.logical.saturating_add(1),
                device_id: device_id.into(),
            },
            _ => Self {
                physical_ms: now_ms,
                logical: 0,
                device_id: device_id.into(),
            },
        }
    }
}

/// Atomic append-only oplog record persisted per device for WebDAV incremental sync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OplogEntry {
    pub op_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub field: String,
    pub value: serde_json::Value,
    pub hlc: HlcTimestamp,
    pub deleted: bool,
}

/// Super-resolution mode selectable by user (never forced on).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuperResMode {
    Off,
    CasLight,
    /// Edge-adaptive spatial upsampling; not the same algorithm as CAS sharpening.
    FsrEasu,
    Anime4kSmall,
    Anime4kMedium,
    Anime4kLarge,
    #[serde(alias = "artcnn_dml_c4f16")]
    ArtCnnC4F16,
    #[serde(alias = "artcnn_dml_c4f32")]
    ArtCnnC4F32,
    RtxVsr,
    /// L4 Real-World SPAN x2 ONNX (DirectML / VapourSynth)
    SpanOnnx,
    /// L4 APISR ×2 ONNX (historical identifier; not the original Real-ESRGAN network).
    #[serde(rename = "real_esrgan_onnx", alias = "apisr_onnx")]
    RealEsrganOnnx,
    /// L4 Anime 2x-AnimeJaNai / Real-CUGAN ONNX (DirectML / VapourSynth)
    #[serde(rename = "animejanai_onnx", alias = "anime_janai_onnx")]
    AnimeJanaiOnnx,
}

/// HDR & "Zhencai" color rendering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrColorMode {
    AutoPassthrough,
    PlaceboToneMap,
    PlaceboInverseHdr,
    RtxVideoHdr,
}

/// Frame interpolation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterpMode {
    Off,
    #[serde(alias = "display_resample")]
    TemporalSmooth,
    RifeLiteHalfScale,
    #[serde(alias = "rife_v4_25_lite")]
    RifeLiteFull,
    #[serde(alias = "rife_v4_26_heavy")]
    RifeHighFull,
}

/// Built-in color LUT preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LutPreset {
    None,
    CinemaVivid,
    AnimeClear,
    FilmDark,
    NightWarm,
}

/// Audio DSP enhancement profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioDspProfile {
    Native,
    SpatialHrtf,
    NightDialogueBoost,
    SpatialNightCombo,
    BitstreamPassthrough,
}

/// In-frame hard-text / watermark lossless purification mode (never blurs clean video).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkPurifyMode {
    /// Only Level 1 (M3U8 ad slice removal) + Level 2 (lossless letterbox bar clean).
    Off,
    /// Level 3: Auto-detect top scrolling marquees & corner logos; stroke-level temporal borrowing & alpha unblend.
    AutoTemporal,
    /// Explicit alpha-matte editing request, separate from automatic temporal restoration.
    /// A verified, authorized matte is required by the execution adapter.
    AlphaDeblend,
    /// Level 4 (Windows RTX): Auto-detect + local ROI TensorRT FP16 inpainting for opaque static marks.
    AutoAiInpaint,
}

impl Default for WatermarkPurifyMode {
    fn default() -> Self {
        Self::Off
    }
}

/// Secondary fallback manual ROI rect normalized to actual video viewport (0.0..1.0), max 2.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRoiRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormalizedRoiRect {
    pub fn clamped(self) -> Self {
        let x = self.x.clamp(0.0, 0.98);
        let y = self.y.clamp(0.0, 0.98);
        let w = self.w.clamp(0.02, 1.0 - x);
        let h = self.h.clamp(0.02, 1.0 - y);
        Self { x, y, w, h }
    }
}

fn default_true() -> bool {
    true
}

fn default_sr_strength() -> f32 {
    1.0
}

/// Tiered lossless purification settings (L1+L2 default ON; L3/L4 default OFF & remembered per series).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoPurifyConfig {
    #[serde(default = "default_true")]
    pub clean_hls_ads: bool,
    #[serde(default = "default_true")]
    pub clean_letterbox_ads: bool,
    pub watermark_mode: WatermarkPurifyMode,
    #[serde(default = "default_true")]
    pub protect_bottom_subtitles: bool,
    pub fallback_rois: Vec<NormalizedRoiRect>,
}

impl Default for VideoPurifyConfig {
    fn default() -> Self {
        Self {
            clean_hls_ads: true,
            clean_letterbox_ads: true,
            watermark_mode: WatermarkPurifyMode::Off,
            protect_bottom_subtitles: true,
            fallback_rois: Vec::new(),
        }
    }
}

/// Active player enhancement configuration (defaults strictly off/native per UX policy).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnhancementConfig {
    pub super_res: SuperResMode,
    #[serde(default = "default_sr_strength")]
    pub sr_strength: f32,
    pub hdr_mode: HdrColorMode,
    pub lut: LutPreset,
    pub deband: bool,
    pub interp: InterpMode,
    pub audio_dsp: AudioDspProfile,
    pub split_compare_ratio: Option<f32>,
    pub purify: VideoPurifyConfig,
}

impl Default for EnhancementConfig {
    fn default() -> Self {
        Self {
            super_res: SuperResMode::Off,
            sr_strength: 1.0,
            hdr_mode: HdrColorMode::AutoPassthrough,
            lut: LutPreset::None,
            deband: false,
            interp: InterpMode::Off,
            audio_dsp: AudioDspProfile::Native,
            split_compare_ratio: None,
            purify: VideoPurifyConfig::default(),
        }
    }
}

/// Real-time telemetry emitted by the playback engine for adaptive watchdog & geek OSD.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackTelemetry {
    pub hw_decoder: Option<String>,
    pub video_fps: f32,
    pub display_fps: f32,
    pub frame_render_ms: f32,
    pub dropped_frames_window: u32,
    pub total_frames_window: u32,
    pub vram_used_ratio: Option<f32>,
    pub cache_speed_kbps: u32,
    pub thermal_state: Option<ThermalState>,
}

/// Non-intrusive one-shot capsule hint shown only when hardware & media match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnhancementHint {
    pub hint_key: String,
    pub title: String,
    pub action_label: String,
    pub recommended_super_res: Option<SuperResMode>,
    pub recommended_hdr: Option<HdrColorMode>,
    pub recommended_lut: Option<LutPreset>,
    pub recommended_audio: Option<AudioDspProfile>,
}

/// Global/per-library automation flags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationPolicy {
    pub auto_scrape: bool,
    pub auto_match_subtitles: bool,
    pub auto_match_danmaku: bool,
    pub auto_skip_intro_outro: bool,
    pub preload_next_episode: bool,
    pub limit_preload_on_cellular: bool,
    pub auto_source_failover: bool,
    pub show_oneshot_enhancement_hints: bool,
}

impl Default for AutomationPolicy {
    fn default() -> Self {
        Self {
            auto_scrape: true,
            auto_match_subtitles: true,
            auto_match_danmaku: true,
            auto_skip_intro_outro: true,
            preload_next_episode: true,
            limit_preload_on_cellular: true,
            auto_source_failover: true,
            show_oneshot_enhancement_hints: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hlc_monotonically_advances() {
        let t1 = HlcTimestamp::now("win-1", None);
        let t2 = HlcTimestamp::now("win-1", Some(&t1));
        assert!(t2 > t1);
    }

    #[test]
    fn default_enhancements_stay_unintrusive() {
        let cfg = EnhancementConfig::default();
        assert_eq!(cfg.super_res, SuperResMode::Off);
        assert_eq!(cfg.interp, InterpMode::Off);
        assert_eq!(cfg.lut, LutPreset::None);
        assert_eq!(cfg.audio_dsp, AudioDspProfile::Native);
    }
}

#[cfg(test)]
mod enhancement_wire_compatibility_tests {
    use super::*;

    #[test]
    fn accepts_browser_enhancement_modes_without_breaking_legacy_serialization() {
        let cfg: EnhancementConfig = serde_json::from_value(serde_json::json!({
            "super_res": "fsr_easu",
            "purify": {"watermark_mode": "alpha_deblend"}
        })).unwrap();
        assert_eq!(cfg.super_res, SuperResMode::FsrEasu);
        assert_eq!(cfg.purify.watermark_mode, WatermarkPurifyMode::AlphaDeblend);
        let legacy: EnhancementConfig = serde_json::from_value(serde_json::json!({
            "super_res": "cas_light",
            "purify": {"watermark_mode": "auto_temporal"}
        })).unwrap();
        assert_eq!(legacy.super_res, SuperResMode::CasLight);
        assert_eq!(legacy.purify.watermark_mode, WatermarkPurifyMode::AutoTemporal);
        assert_ne!(cfg, legacy);
        assert_eq!(serde_json::to_value(&cfg).unwrap()["super_res"], "fsr_easu");
        assert_eq!(serde_json::to_value(&cfg).unwrap()["purify"]["watermark_mode"], "alpha_deblend");
        let r73: EnhancementConfig = serde_json::from_value(serde_json::json!({
            "super_res": "artcnn_dml_c4f16",
            "interp": "rife_v4_25_lite"
        })).unwrap();
        assert_eq!(r73.super_res, SuperResMode::ArtCnnC4F16);
        assert_eq!(r73.interp, InterpMode::RifeLiteFull);
        let r73_heavy: EnhancementConfig = serde_json::from_value(serde_json::json!({
            "super_res": "artcnn_dml_c4f32",
            "interp": "rife_v4_26_heavy"
        })).unwrap();
        assert_eq!(r73_heavy.super_res, SuperResMode::ArtCnnC4F32);
        assert_eq!(r73_heavy.interp, InterpMode::RifeHighFull);
        let ds: InterpMode = serde_json::from_value(serde_json::json!("display_resample")).unwrap();
        assert_eq!(ds, InterpMode::TemporalSmooth);
        assert!(serde_json::from_value::<SuperResMode>(serde_json::json!("invalid")).is_err());
    }
}
