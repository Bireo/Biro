//! Hardware-agnostic capability probing, adaptive tier classification,
//! runtime watchdog degradation, and one-shot non-intrusive enhancement hints.

#[cfg(target_os = "windows")]
mod probe_windows;

#[cfg(target_os = "windows")]
pub use probe_windows::{pack_luid, probe_preferred_dxgi_adapter, unpack_luid, DxgiAdapterAffinity};

use core_domain::{
    AudioDspProfile, EnhancementConfig, EnhancementHint, GpuVendor, HardwareProfile, HardwareTier,
    HdrColorMode, InterpMode, LutPreset, MediaKind, MediaSpecs, NetworkKind, PlatformOs,
    PlaybackTelemetry, SuperResMode, ThermalState, WatermarkPurifyMode,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::OnceLock;

/// Per-codec hardware decode resolution tier support (1080P / 2K / 4K / 8K).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodecTierSupport {
    pub p1080: bool,
    pub p2k: bool,
    pub p4k: bool,
    pub p8k: bool,
}

impl CodecTierSupport {
    pub fn merge(self, other: Self) -> Self {
        Self {
            p1080: self.p1080 || other.p1080,
            p2k: self.p2k || other.p2k,
            p4k: self.p4k || other.p4k,
            p8k: self.p8k || other.p8k,
        }
    }
}

/// Verified hardware video decode matrix across H.264 / HEVC / VP9 / AV1 and 1080P–8K tiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareDecodeMatrix {
    pub probed: bool,
    pub backend: String,
    pub gpu_name: String,
    pub max_hw_tier: String,
    pub h264: CodecTierSupport,
    pub hevc_8bit: CodecTierSupport,
    pub hevc_10bit: CodecTierSupport,
    pub vp9: CodecTierSupport,
    pub av1: CodecTierSupport,
}

/// Computes the highest hardware decode resolution tier (`"8K"|"4K"|"2K"|"1080P"|"SW"`) across all codecs.
pub fn compute_max_hw_tier(
    h264: CodecTierSupport,
    hevc_8bit: CodecTierSupport,
    hevc_10bit: CodecTierSupport,
    vp9: CodecTierSupport,
    av1: CodecTierSupport,
) -> String {
    let all = [h264, hevc_8bit, hevc_10bit, vp9, av1];
    if all.iter().any(|c| c.p8k) {
        "8K".to_string()
    } else if all.iter().any(|c| c.p4k) {
        "4K".to_string()
    } else if all.iter().any(|c| c.p2k) {
        "2K".to_string()
    } else if all.iter().any(|c| c.p1080) {
        "1080P".to_string()
    } else {
        "SW".to_string()
    }
}

/// Probes and caches the local GPU's authentic hardware decode capabilities (D3D11VA on Windows).
/// Subsequent calls hit the `OnceLock` cache in < 1 microsecond and never stall playback.
pub fn probe_hardware_decode_matrix() -> HardwareDecodeMatrix {
    static CACHE: OnceLock<HardwareDecodeMatrix> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            #[cfg(target_os = "windows")]
            {
                probe_windows::probe_windows_decode_matrix()
            }
            #[cfg(not(target_os = "windows"))]
            {
                HardwareDecodeMatrix {
                    probed: false,
                    backend: "unsupported".to_string(),
                    gpu_name: String::new(),
                    max_hw_tier: "SW".to_string(),
                    h264: CodecTierSupport::default(),
                    hevc_8bit: CodecTierSupport::default(),
                    hevc_10bit: CodecTierSupport::default(),
                    vp9: CodecTierSupport::default(),
                    av1: CodecTierSupport::default(),
                }
            }
        })
        .clone()
}

/// Safe maximum capabilities authorized for a given hardware profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareCapabilities {
    pub tier: HardwareTier,
    pub max_super_res: SuperResMode,
    pub allow_rtx_vsr: bool,
    pub allow_rtx_video_hdr: bool,
    pub allow_placebo_inverse_hdr: bool,
    pub max_interp_1080p: InterpMode,
    pub max_interp_4k: InterpMode,
    pub rife_vram_guard_scale_half: bool,
    pub allow_roi_ai_inpaint: bool,
    pub allow_next_episode_preload: bool,
}

/// Action returned by the runtime watchdog when telemetry breaches safety limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DegradeDecision {
    pub degraded: bool,
    pub reason: Option<String>,
    pub updated_config: EnhancementConfig,
}

/// Probes local machine hardware natively where supported (e.g. Windows DXGI 1.6),
/// or falls back to a safe baseline when awaiting a mobile platform snapshot.
pub fn probe_local_hardware() -> HardwareProfile {
    #[cfg(target_os = "windows")]
    {
        probe_windows::probe_windows_hardware()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let os = if cfg!(target_os = "android") {
            PlatformOs::Android
        } else if cfg!(target_os = "ios") {
            PlatformOs::Ios
        } else if cfg!(target_os = "macos") {
            PlatformOs::MacOs
        } else {
            PlatformOs::Linux
        };
        HardwareProfile {
            os,
            supports_metal: matches!(os, PlatformOs::Ios | PlatformOs::MacOs),
            supports_vulkan: !matches!(os, PlatformOs::Ios | PlatformOs::MacOs),
            ..HardwareProfile::default()
        }
    }
}

/// Classifies any hardware profile into a universal performance tier.
pub fn classify_tier(profile: &HardwareProfile) -> HardwareTier {
    match profile.os {
        PlatformOs::Ios => {
            if profile.system_ram_mb >= 6000 || profile.display_refresh_hz >= 120 {
                HardwareTier::MobileTierA
            } else {
                HardwareTier::MobileTierB
            }
        }
        PlatformOs::Android => {
            let flagship_gpu = matches!(profile.gpu_vendor, GpuVendor::Qualcomm | GpuVendor::ArmMali)
                && profile.system_ram_mb >= 8000;
            if flagship_gpu {
                HardwareTier::MobileTierA
            } else {
                HardwareTier::MobileTierB
            }
        }
        PlatformOs::Windows | PlatformOs::MacOs | PlatformOs::Linux => {
            if profile.is_discrete_gpu && profile.vram_mb >= 11_000 {
                HardwareTier::DesktopTierS
            } else if profile.is_discrete_gpu && profile.vram_mb >= 5_500 {
                HardwareTier::DesktopTierA
            } else if profile.gpu_vendor == GpuVendor::Apple && profile.system_ram_mb >= 16_000 {
                HardwareTier::DesktopTierA
            } else {
                HardwareTier::DesktopTierB
            }
        }
    }
}

/// Derives safe upper bounds across every GPU, VRAM, battery, thermal, and network profile.
pub fn compute_capabilities(profile: &HardwareProfile) -> HardwareCapabilities {
    let tier = classify_tier(profile);
    let low_battery = profile.on_battery && profile.battery_percent.is_some_and(|p| p < 20);
    let thermally_constrained = profile.thermal_state >= ThermalState::Moderate;
    let allow_preload = !matches!(
        profile.network_kind,
        NetworkKind::Cellular | NetworkKind::Offline
    );

    if low_battery || thermally_constrained {
        return HardwareCapabilities {
            tier,
            max_super_res: SuperResMode::CasLight,
            allow_rtx_vsr: false,
            allow_rtx_video_hdr: false,
            allow_placebo_inverse_hdr: false,
            max_interp_1080p: InterpMode::Off,
            max_interp_4k: InterpMode::Off,
            rife_vram_guard_scale_half: true,
            allow_roi_ai_inpaint: false,
            allow_next_episode_preload: allow_preload,
        };
    }

    let rtx_ready = profile.os == PlatformOs::Windows
        && profile.supports_rtx_video
        && !profile.on_battery;

    match tier {
        HardwareTier::DesktopTierS => HardwareCapabilities {
            tier,
            max_super_res: if rtx_ready {
                SuperResMode::RtxVsr
            } else {
                SuperResMode::ArtCnnC4F32
            },
            allow_rtx_vsr: rtx_ready,
            allow_rtx_video_hdr: rtx_ready,
            allow_placebo_inverse_hdr: true,
            max_interp_1080p: InterpMode::RifeHighFull,
            max_interp_4k: InterpMode::RifeLiteFull,
            rife_vram_guard_scale_half: false,
            allow_roi_ai_inpaint: !profile.on_battery,
            allow_next_episode_preload: allow_preload,
        },
        HardwareTier::DesktopTierA => {
            // 6GB-8GB VRAM discrete GPUs (including RTX 3060 Laptop 6GB) enable VRAM half-scale guard.
            let tight_vram = profile.vram_mb < 7_500;
            HardwareCapabilities {
                tier,
                max_super_res: if rtx_ready {
                    SuperResMode::RtxVsr
                } else {
                    SuperResMode::ArtCnnC4F16
                },
                allow_rtx_vsr: rtx_ready,
                allow_rtx_video_hdr: rtx_ready,
                allow_placebo_inverse_hdr: true,
                max_interp_1080p: if tight_vram {
                    InterpMode::RifeLiteHalfScale
                } else {
                    InterpMode::RifeLiteFull
                },
                max_interp_4k: InterpMode::TemporalSmooth,
                rife_vram_guard_scale_half: tight_vram,
                allow_roi_ai_inpaint: !profile.on_battery,
                allow_next_episode_preload: allow_preload,
            }
        }
        HardwareTier::DesktopTierB => HardwareCapabilities {
            tier,
            max_super_res: SuperResMode::Anime4kMedium,
            allow_rtx_vsr: false,
            allow_rtx_video_hdr: false,
            allow_placebo_inverse_hdr: !profile.on_battery,
            max_interp_1080p: InterpMode::TemporalSmooth,
            max_interp_4k: InterpMode::TemporalSmooth,
            rife_vram_guard_scale_half: true,
            allow_roi_ai_inpaint: false,
            allow_next_episode_preload: allow_preload,
        },
        HardwareTier::MobileTierA => HardwareCapabilities {
            tier,
            max_super_res: SuperResMode::Anime4kSmall,
            allow_rtx_vsr: false,
            allow_rtx_video_hdr: false,
            allow_placebo_inverse_hdr: false,
            max_interp_1080p: InterpMode::TemporalSmooth,
            max_interp_4k: InterpMode::Off,
            rife_vram_guard_scale_half: true,
            allow_roi_ai_inpaint: false,
            allow_next_episode_preload: allow_preload,
        },
        HardwareTier::MobileTierB => HardwareCapabilities {
            tier,
            max_super_res: SuperResMode::CasLight,
            allow_rtx_vsr: false,
            allow_rtx_video_hdr: false,
            allow_placebo_inverse_hdr: false,
            max_interp_1080p: InterpMode::Off,
            max_interp_4k: InterpMode::Off,
            rife_vram_guard_scale_half: true,
            allow_roi_ai_inpaint: false,
            allow_next_episode_preload: allow_preload,
        },
    }
}

/// Clamps any requested enhancement configuration to what the current hardware can safely run,
/// and enforces mutual exclusion (e.g., RTX VSR vs GLSL, RTX Video HDR vs placebo ITM).
pub fn clamp_enhancement_config(
    requested: &EnhancementConfig,
    profile: &HardwareProfile,
    specs: &MediaSpecs,
) -> EnhancementConfig {
    let caps = compute_capabilities(profile);
    let mut cfg = requested.clone();

    // Enforce L4 ONNX hardware unlock: require Windows 6GB-class discrete GPU (DXGI can expose ~5994 MB; threshold matches native engine).
    let low_battery = profile.on_battery && profile.battery_percent.is_some_and(|p| p < 20);
    let thermally_constrained = profile.thermal_state >= ThermalState::Moderate;
    let is_l4_requested = matches!(
        cfg.super_res,
        SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx | SuperResMode::AnimeJanaiOnnx
    );
    let l4_hw_eligible = profile.os == PlatformOs::Windows
        && profile.is_discrete_gpu
        && profile.vram_mb >= 5600
        && !low_battery
        && !thermally_constrained;
    let mut l4_clamped_fallback = false;

    if is_l4_requested {
        if low_battery || thermally_constrained {
            cfg.super_res = SuperResMode::CasLight;
        } else if !l4_hw_eligible {
            let is_mobile = matches!(
                caps.tier,
                HardwareTier::MobileTierA | HardwareTier::MobileTierB
            );
            cfg.super_res = match cfg.super_res {
                SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx => {
                    if is_mobile {
                        SuperResMode::CasLight
                    } else {
                        SuperResMode::ArtCnnC4F16
                    }
                }
                SuperResMode::AnimeJanaiOnnx => {
                    if is_mobile {
                        SuperResMode::Anime4kSmall
                    } else {
                        SuperResMode::Anime4kMedium
                    }
                }
                other => other,
            };
            l4_clamped_fallback = true;
        }
    }

    // Enforce RTX VSR availability.
    if cfg.super_res == SuperResMode::RtxVsr && !caps.allow_rtx_vsr {
        cfg.super_res = match caps.tier {
            HardwareTier::DesktopTierS | HardwareTier::DesktopTierA => SuperResMode::ArtCnnC4F16,
            HardwareTier::DesktopTierB => SuperResMode::Anime4kSmall,
            HardwareTier::MobileTierA | HardwareTier::MobileTierB => SuperResMode::CasLight,
        };
    }

    // Clamp heavy shaders strictly against both hardware tier AND thermal/battery caps
    // (skip overwriting explicitly unlocked L4 modes and their smooth desktop/mobile fallbacks).
    if !(is_l4_requested && (l4_hw_eligible || l4_clamped_fallback)) {
        if super_res_rank(cfg.super_res) > super_res_rank(caps.max_super_res) {
            cfg.super_res = caps.max_super_res;
        }
        cfg.super_res = match (caps.tier, cfg.super_res) {
            (HardwareTier::MobileTierB, SuperResMode::Off | SuperResMode::CasLight | SuperResMode::FsrEasu) => cfg.super_res,
            (HardwareTier::MobileTierB, _) => SuperResMode::CasLight,
            (
                HardwareTier::MobileTierA,
                SuperResMode::Anime4kLarge | SuperResMode::ArtCnnC4F16 | SuperResMode::ArtCnnC4F32,
            ) => SuperResMode::Anime4kSmall,
            (HardwareTier::DesktopTierB, SuperResMode::ArtCnnC4F32) => SuperResMode::Anime4kMedium,
            _ => cfg.super_res,
        };
    }

    // Enforce RTX Video HDR availability & prevent double inverse tone mapping.
    if cfg.hdr_mode == HdrColorMode::RtxVideoHdr && !caps.allow_rtx_video_hdr {
        cfg.hdr_mode = if caps.allow_placebo_inverse_hdr && profile.display_hdr_enabled {
            HdrColorMode::PlaceboInverseHdr
        } else {
            HdrColorMode::AutoPassthrough
        };
    }
    if cfg.hdr_mode == HdrColorMode::PlaceboInverseHdr && !caps.allow_placebo_inverse_hdr {
        cfg.hdr_mode = HdrColorMode::AutoPassthrough;
    }

    // Clamp super-resolution strength & purification fallback ROIs.
    cfg.sr_strength = cfg.sr_strength.clamp(0.5, 1.5);
    cfg.purify.fallback_rois.truncate(2);
    for roi in &mut cfg.purify.fallback_rois {
        *roi = roi.clamped();
    }

    // Smoothly fall back from TensorRT ROI inpaint to zero-VRAM temporal purification if unsupported.
    if cfg.purify.watermark_mode == WatermarkPurifyMode::AutoAiInpaint && !caps.allow_roi_ai_inpaint {
        cfg.purify.watermark_mode = WatermarkPurifyMode::AutoTemporal;
    }

    // Clamp interpolation by source resolution and VRAM tier.
    let mut max_interp = if specs.is_4k() {
        caps.max_interp_4k
    } else {
        caps.max_interp_1080p
    };
    // 6GB VRAM coordination (RTX 3060 Laptop): when AI Watermark + Heavy SuperRes + RIFE run concurrently,
    // prioritize Watermark + SuperRes and clamp RIFE to TemporalSmooth to stay safely below 82% VRAM.
    if caps.tier == HardwareTier::DesktopTierA
        && caps.rife_vram_guard_scale_half
        && cfg.purify.watermark_mode == WatermarkPurifyMode::AutoAiInpaint
    {
        let heavy_sr = matches!(
            cfg.super_res,
            SuperResMode::RtxVsr
                | SuperResMode::ArtCnnC4F16
                | SuperResMode::ArtCnnC4F32
                | SuperResMode::SpanOnnx
                | SuperResMode::RealEsrganOnnx
                | SuperResMode::AnimeJanaiOnnx
        );
        max_interp = if heavy_sr {
            InterpMode::TemporalSmooth
        } else {
            InterpMode::RifeLiteHalfScale
        };
    }
    cfg.interp = clamp_interp(cfg.interp, max_interp);

    // L4 ONNX + RIFE VRAM Mutual Exclusion: require >= 10GB (10240 MB) VRAM for concurrent L4 + RIFE.
    if matches!(
        cfg.super_res,
        SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx | SuperResMode::AnimeJanaiOnnx
    ) && matches!(
        cfg.interp,
        InterpMode::RifeLiteHalfScale | InterpMode::RifeLiteFull | InterpMode::RifeHighFull
    ) && profile.vram_mb < 10_240
    {
        cfg.interp = InterpMode::TemporalSmooth;
    }

    // Clamp split compare ratio to [0.05, 0.95] when enabled.
    if let Some(r) = cfg.split_compare_ratio {
        cfg.split_compare_ratio = Some(r.clamp(0.05, 0.95));
    }

    cfg
}

fn super_res_rank(mode: SuperResMode) -> u8 {
    match mode {
        SuperResMode::Off => 0,
        SuperResMode::CasLight | SuperResMode::FsrEasu => 1,
        SuperResMode::Anime4kSmall => 2,
        SuperResMode::Anime4kMedium => 3,
        SuperResMode::Anime4kLarge => 4,
        SuperResMode::ArtCnnC4F16 => 5,
        SuperResMode::ArtCnnC4F32 => 6,
        SuperResMode::RtxVsr => 7,
        SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx | SuperResMode::AnimeJanaiOnnx => 8,
    }
}

fn interp_rank(mode: InterpMode) -> u8 {
    match mode {
        InterpMode::Off => 0,
        InterpMode::TemporalSmooth => 1,
        InterpMode::RifeLiteHalfScale => 2,
        InterpMode::RifeLiteFull => 3,
        InterpMode::RifeHighFull => 4,
    }
}

fn clamp_interp(requested: InterpMode, limit: InterpMode) -> InterpMode {
    if interp_rank(requested) <= interp_rank(limit) {
        requested
    } else {
        limit
    }
}

/// Runtime watchdog that smoothly degrades enhancements one step at a time
/// when dropped frames, render frame time, VRAM pressure, or thermal pressure spike.
#[derive(Debug, Default)]
pub struct AdaptiveWatchdog {
    consecutive_breaches: u8,
}

impl AdaptiveWatchdog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evaluate(
        &mut self,
        current: &EnhancementConfig,
        telemetry: &PlaybackTelemetry,
        profile: &HardwareProfile,
    ) -> DegradeDecision {
        let thermal = telemetry.thermal_state.unwrap_or(profile.thermal_state);
        let drop_ratio = if telemetry.total_frames_window >= 30 {
            telemetry.dropped_frames_window as f32 / telemetry.total_frames_window as f32
        } else {
            0.0
        };
        let target_frame_budget_ms = if telemetry.display_fps > 1.0 {
            (1000.0 / telemetry.display_fps) * 0.90
        } else {
            15.0
        };

        let vram_pressure = telemetry.vram_used_ratio.is_some_and(|r| r >= 0.86);
        let thermal_breach = thermal >= ThermalState::Moderate;
        let perf_breach = drop_ratio >= 0.035 || telemetry.frame_render_ms > target_frame_budget_ms;

        if !(vram_pressure || thermal_breach || perf_breach) {
            self.consecutive_breaches = 0;
            return DegradeDecision {
                degraded: false,
                reason: None,
                updated_config: current.clone(),
            };
        }

        // Immediate degradation on VRAM/thermal pressure; require 2 windows for transient frame jitter.
        self.consecutive_breaches = self.consecutive_breaches.saturating_add(1);
        if !vram_pressure && !thermal_breach && self.consecutive_breaches < 2 {
            return DegradeDecision {
                degraded: false,
                reason: None,
                updated_config: current.clone(),
            };
        }

        self.consecutive_breaches = 0;
        let mut next = current.clone();

        // Step 1: Step down AI frame interpolation first (heaviest GPU/VRAM consumer).
        let stepped_interp = match next.interp {
            InterpMode::RifeHighFull => Some(InterpMode::RifeLiteFull),
            InterpMode::RifeLiteFull => Some(InterpMode::RifeLiteHalfScale),
            InterpMode::RifeLiteHalfScale => Some(InterpMode::TemporalSmooth),
            InterpMode::TemporalSmooth if thermal_breach => Some(InterpMode::Off),
            _ => None,
        };
        if let Some(lower) = stepped_interp {
            next.interp = lower;
            return DegradeDecision {
                degraded: true,
                reason: Some(format!(
                    "硬件负载/温度较高，已自动平滑降级补帧至 {lower:?} 以确保音画稳定"
                )),
                updated_config: next,
            };
        }

        // Step 2: Smoothly switch AI ROI watermark inpaint to zero-VRAM temporal borrowing
        // (NEVER abruptly disable purification so watermarks never flash back during playback).
        if next.purify.watermark_mode == WatermarkPurifyMode::AutoAiInpaint {
            next.purify.watermark_mode = WatermarkPurifyMode::AutoTemporal;
            return DegradeDecision {
                degraded: true,
                reason: Some("显存/负载偏高，已将 AI 去水印无感切至零显存时域真背景搬运".into()),
                updated_config: next,
            };
        }

        // Step 3: Step down heavy super-resolution shader.
        let stepped_sr = match next.super_res {
            SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx => Some(SuperResMode::ArtCnnC4F32),
            SuperResMode::AnimeJanaiOnnx => Some(SuperResMode::Anime4kLarge),
            SuperResMode::ArtCnnC4F32 => Some(SuperResMode::ArtCnnC4F16),
            SuperResMode::Anime4kLarge => Some(SuperResMode::Anime4kMedium),
            SuperResMode::ArtCnnC4F16 | SuperResMode::Anime4kMedium => Some(SuperResMode::Anime4kSmall),
            SuperResMode::Anime4kSmall | SuperResMode::RtxVsr => Some(SuperResMode::CasLight),
            SuperResMode::CasLight | SuperResMode::FsrEasu if thermal >= ThermalState::Serious => Some(SuperResMode::Off),
            _ => None,
        };
        if let Some(lower) = stepped_sr {
            next.super_res = lower;
            return DegradeDecision {
                degraded: true,
                reason: Some(format!(
                    "检测到高负载/热保护，已自动将超分平滑调整为 {lower:?}"
                )),
                updated_config: next,
            };
        }

        // Step 3: Turn off inverse HDR / deband under serious thermal pressure.
        if thermal >= ThermalState::Serious
            && (next.hdr_mode == HdrColorMode::PlaceboInverseHdr || next.deband)
        {
            next.hdr_mode = HdrColorMode::AutoPassthrough;
            next.deband = false;
            return DegradeDecision {
                degraded: true,
                reason: Some("设备温度偏高，已切回原生低功耗直出路径".into()),
                updated_config: next,
            };
        }

        DegradeDecision {
            degraded: false,
            reason: None,
            updated_config: current.clone(),
        }
    }
}

/// Non-intrusive one-shot capsule advisor.
/// Never forces settings on and never repeats dismissed hints.
#[derive(Debug, Default)]
pub struct OneShotHintAdvisor {
    dismissed_or_shown: HashSet<String>,
}

impl OneShotHintAdvisor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_dismissed(keys: impl IntoIterator<Item = String>) -> Self {
        Self {
            dismissed_or_shown: keys.into_iter().collect(),
        }
    }

    pub fn mark_dismissed(&mut self, hint_key: impl Into<String>) {
        self.dismissed_or_shown.insert(hint_key.into());
    }

    pub fn dismissed_keys(&self) -> Vec<String> {
        self.dismissed_or_shown.iter().cloned().collect()
    }

    /// Evaluates whether a single high-value, low-noise capsule suggestion should be offered.
    pub fn suggest(
        &mut self,
        profile: &HardwareProfile,
        kind: MediaKind,
        specs: &MediaSpecs,
        current: &EnhancementConfig,
    ) -> Option<EnhancementHint> {
        let caps = compute_capabilities(profile);
        if profile.thermal_state >= ThermalState::Moderate
            || (profile.on_battery && profile.battery_percent.is_some_and(|p| p < 30))
        {
            return None;
        }

        // 1. Anime 720p/1080p on capable GPU with SuperRes off -> suggest Anime4K.
        if kind == MediaKind::Anime
            && !specs.is_4k()
            && current.super_res == SuperResMode::Off
            && !matches!(caps.max_super_res, SuperResMode::Off | SuperResMode::CasLight)
        {
            let key = "hint:anime_superres";
            if !self.dismissed_or_shown.contains(key) {
                self.dismissed_or_shown.insert(key.into());
                let target = match caps.tier {
                    HardwareTier::DesktopTierS | HardwareTier::DesktopTierA => {
                        SuperResMode::Anime4kMedium
                    }
                    _ => SuperResMode::Anime4kSmall,
                };
                return Some(EnhancementHint {
                    hint_key: key.into(),
                    title: "检测到动漫片源 · 可开启 Anime4K 线条超分".into(),
                    action_label: "一键开启".into(),
                    recommended_super_res: Some(target),
                    recommended_hdr: None,
                    recommended_lut: Some(LutPreset::AnimeClear),
                    recommended_audio: None,
                });
            }
        }

        // 2. HDR display playing SDR movie on RTX GPU -> suggest RTX Video HDR.
        if profile.display_hdr_enabled
            && !specs.is_hdr()
            && current.hdr_mode == HdrColorMode::AutoPassthrough
            && caps.allow_rtx_video_hdr
        {
            let key = "hint:rtx_video_hdr";
            if !self.dismissed_or_shown.contains(key) {
                self.dismissed_or_shown.insert(key.into());
                return Some(EnhancementHint {
                    hint_key: key.into(),
                    title: "屏幕已开启 HDR · 可启用 RTX 臻彩画质增强".into(),
                    action_label: "一键开启".into(),
                    recommended_super_res: None,
                    recommended_hdr: Some(HdrColorMode::RtxVideoHdr),
                    recommended_lut: None,
                    recommended_audio: None,
                });
            }
        }

        // 3. Multi-channel surround sound (5.1/7.1) on native audio -> suggest Spatial HRTF.
        if specs.audio_channels.is_some_and(|ch| ch >= 6)
            && current.audio_dsp == AudioDspProfile::Native
        {
            let key = "hint:spatial_hrtf";
            if !self.dismissed_or_shown.contains(key) {
                self.dismissed_or_shown.insert(key.into());
                return Some(EnhancementHint {
                    hint_key: key.into(),
                    title: "检测到多声道环绕音轨 · 耳机可开启影院空间音频".into(),
                    action_label: "开启空间音效".into(),
                    recommended_super_res: None,
                    recommended_hdr: None,
                    recommended_lut: None,
                    recommended_audio: Some(AudioDspProfile::SpatialHrtf),
                });
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtx_3060_laptop_6gb() -> HardwareProfile {
        HardwareProfile {
            os: PlatformOs::Windows,
            gpu_name: "NVIDIA GeForce RTX 3060 Laptop GPU".into(),
            gpu_vendor: GpuVendor::Nvidia,
            is_discrete_gpu: true,
            vram_mb: 6144,
            system_ram_mb: 16384,
            supports_rtx_video: true,
            supports_d3d11: true,
            supports_vulkan: true,
            display_hdr_enabled: true,
            display_refresh_hz: 144,
            ..HardwareProfile::default()
        }
    }

    #[test]
    fn classifies_rtx_3060_6gb_with_vram_guard() {
        let profile = rtx_3060_laptop_6gb();
        let caps = compute_capabilities(&profile);
        assert_eq!(caps.tier, HardwareTier::DesktopTierA);
        assert!(caps.allow_rtx_vsr);
        assert!(caps.allow_rtx_video_hdr);
        assert!(caps.rife_vram_guard_scale_half);
        assert_eq!(caps.max_interp_1080p, InterpMode::RifeLiteHalfScale);
        assert_eq!(caps.max_interp_4k, InterpMode::TemporalSmooth);
    }

    #[test]
    fn mobile_thermal_pressure_clamps_and_degrades_gracefully() {
        let mut phone = HardwareProfile {
            os: PlatformOs::Android,
            gpu_vendor: GpuVendor::Qualcomm,
            system_ram_mb: 12288,
            thermal_state: ThermalState::Moderate,
            ..HardwareProfile::default()
        };
        let requested = EnhancementConfig {
            super_res: SuperResMode::Anime4kLarge,
            interp: InterpMode::RifeLiteFull,
            ..EnhancementConfig::default()
        };
        let clamped = clamp_enhancement_config(&requested, &phone, &MediaSpecs::default());
        assert_eq!(clamped.super_res, SuperResMode::CasLight);
        assert_eq!(clamped.interp, InterpMode::Off);

        // Runtime watchdog steps down RIFE on VRAM spike for desktop too.
        phone.os = PlatformOs::Windows;
        phone.thermal_state = ThermalState::Nominal;
        let mut wd = AdaptiveWatchdog::new();
        let res = wd.evaluate(
            &requested,
            &PlaybackTelemetry {
                vram_used_ratio: Some(0.92),
                ..PlaybackTelemetry::default()
            },
            &phone,
        );
        assert!(res.degraded);
        assert_eq!(res.updated_config.interp, InterpMode::RifeLiteHalfScale);
    }

    #[test]
    fn oneshot_hint_fires_once_and_never_nags() {
        let profile = rtx_3060_laptop_6gb();
        let mut advisor = OneShotHintAdvisor::new();
        let specs = MediaSpecs {
            height: Some(1080),
            ..MediaSpecs::default()
        };
        let cfg = EnhancementConfig::default();

        let first = advisor.suggest(&profile, MediaKind::Anime, &specs, &cfg);
        assert!(first.is_some());
        assert_eq!(first.unwrap().hint_key, "hint:anime_superres");

        // Second call for same anime scenario does NOT nag again (moves on or stops).
        let second = advisor.suggest(&profile, MediaKind::Anime, &specs, &cfg);
        assert_ne!(
            second.as_ref().map(|h| h.hint_key.as_str()),
            Some("hint:anime_superres")
        );
    }

    #[test]
    fn cellular_disables_next_episode_preload() {
        let mut p = rtx_3060_laptop_6gb();
        p.network_kind = NetworkKind::Cellular;
        let caps = compute_capabilities(&p);
        assert!(!caps.allow_next_episode_preload);
    }

    #[test]
    fn rtx_3060_6gb_prioritizes_watermark_and_superres_over_rife_and_never_disables_purify() {
        let profile = rtx_3060_laptop_6gb();
        let caps = compute_capabilities(&profile);
        assert!(caps.allow_roi_ai_inpaint);

        let mut req = EnhancementConfig {
            super_res: SuperResMode::RtxVsr,
            interp: InterpMode::RifeLiteFull,
            ..EnhancementConfig::default()
        };
        req.purify.watermark_mode = WatermarkPurifyMode::AutoAiInpaint;
        let clamped = clamp_enhancement_config(&req, &profile, &MediaSpecs::default());
        assert_eq!(clamped.purify.watermark_mode, WatermarkPurifyMode::AutoAiInpaint);
        assert_eq!(clamped.super_res, SuperResMode::RtxVsr);
        assert_eq!(clamped.interp, InterpMode::TemporalSmooth);

        // Under VRAM spike (0.90): step 1 drops RIFE, step 2 steps AutoAiInpaint -> AutoTemporal (never Off).
        let mut wd = AdaptiveWatchdog::new();
        let mut active = EnhancementConfig {
            super_res: SuperResMode::RtxVsr,
            interp: InterpMode::RifeLiteHalfScale,
            ..EnhancementConfig::default()
        };
        active.purify.watermark_mode = WatermarkPurifyMode::AutoAiInpaint;

        let d1 = wd.evaluate(
            &active,
            &PlaybackTelemetry {
                vram_used_ratio: Some(0.90),
                ..PlaybackTelemetry::default()
            },
            &profile,
        );
        assert!(d1.degraded);
        assert_eq!(d1.updated_config.interp, InterpMode::TemporalSmooth);
        assert_eq!(d1.updated_config.purify.watermark_mode, WatermarkPurifyMode::AutoAiInpaint);

        let d2 = wd.evaluate(
            &d1.updated_config,
            &PlaybackTelemetry {
                vram_used_ratio: Some(0.90),
                ..PlaybackTelemetry::default()
            },
            &profile,
        );
        assert!(d2.degraded);
        assert_eq!(d2.updated_config.purify.watermark_mode, WatermarkPurifyMode::AutoTemporal);
        assert_eq!(d2.updated_config.super_res, SuperResMode::RtxVsr);
    }

    #[test]
    fn l4_onnx_unlocks_on_6gb_dgpu_and_clamps_on_igpu_or_4gb_or_mobile() {
        let specs = MediaSpecs {
            height: Some(1080),
            ..MediaSpecs::default()
        };

        // 1. 6GB Windows dGPU unlocks both SpanOnnx and AnimeJanaiOnnx.
        let rtx3060 = rtx_3060_laptop_6gb();
        let span_req = EnhancementConfig {
            super_res: SuperResMode::SpanOnnx,
            ..EnhancementConfig::default()
        };
        let anime_req = EnhancementConfig {
            super_res: SuperResMode::AnimeJanaiOnnx,
            ..EnhancementConfig::default()
        };
        assert_eq!(
            clamp_enhancement_config(&span_req, &rtx3060, &specs).super_res,
            SuperResMode::SpanOnnx
        );
        assert_eq!(
            clamp_enhancement_config(&anime_req, &rtx3060, &specs).super_res,
            SuperResMode::AnimeJanaiOnnx
        );

        // 2. Windows iGPU clamps SpanOnnx -> ArtCnnC4F16 and AnimeJanaiOnnx -> Anime4kMedium.
        let igpu = HardwareProfile {
            os: PlatformOs::Windows,
            gpu_vendor: GpuVendor::Intel,
            is_discrete_gpu: false,
            vram_mb: 2048,
            ..HardwareProfile::default()
        };
        assert_eq!(
            clamp_enhancement_config(&span_req, &igpu, &specs).super_res,
            SuperResMode::ArtCnnC4F16
        );
        assert_eq!(
            clamp_enhancement_config(&anime_req, &igpu, &specs).super_res,
            SuperResMode::Anime4kMedium
        );

        // 3. 4GB dGPU (<6000 MB) also clamps smoothly.
        let dgpu_4gb = HardwareProfile {
            os: PlatformOs::Windows,
            gpu_vendor: GpuVendor::Nvidia,
            is_discrete_gpu: true,
            vram_mb: 4096,
            ..HardwareProfile::default()
        };
        assert_eq!(
            clamp_enhancement_config(&span_req, &dgpu_4gb, &specs).super_res,
            SuperResMode::ArtCnnC4F16
        );
        assert_eq!(
            clamp_enhancement_config(&anime_req, &dgpu_4gb, &specs).super_res,
            SuperResMode::Anime4kMedium
        );

        // 4. Mobile clamps SpanOnnx -> CasLight and AnimeJanaiOnnx -> Anime4kSmall.
        let phone = HardwareProfile {
            os: PlatformOs::Android,
            gpu_vendor: GpuVendor::Qualcomm,
            system_ram_mb: 12288,
            ..HardwareProfile::default()
        };
        assert_eq!(
            clamp_enhancement_config(&span_req, &phone, &specs).super_res,
            SuperResMode::CasLight
        );
        assert_eq!(
            clamp_enhancement_config(&anime_req, &phone, &specs).super_res,
            SuperResMode::Anime4kSmall
        );
    }

    #[test]
    fn l4_and_rife_mutually_exclusive_on_6gb_but_concurrent_on_12gb() {
        let specs = MediaSpecs {
            height: Some(1080),
            ..MediaSpecs::default()
        };
        let combo = EnhancementConfig {
            super_res: SuperResMode::SpanOnnx,
            interp: InterpMode::RifeLiteFull,
            ..EnhancementConfig::default()
        };

        // 6GB GPU: L4 stays unlocked, RIFE clamped to TemporalSmooth to prevent OOM.
        let rtx3060 = rtx_3060_laptop_6gb();
        let clamped_6gb = clamp_enhancement_config(&combo, &rtx3060, &specs);
        assert_eq!(clamped_6gb.super_res, SuperResMode::SpanOnnx);
        assert_eq!(clamped_6gb.interp, InterpMode::TemporalSmooth);

        // 8GB GPU (<10240 MB): still mutually exclusive with RIFE.
        let mut gpu_8gb = rtx_3060_laptop_6gb();
        gpu_8gb.vram_mb = 8192;
        let clamped_8gb = clamp_enhancement_config(&combo, &gpu_8gb, &specs);
        assert_eq!(clamped_8gb.super_res, SuperResMode::SpanOnnx);
        assert_eq!(clamped_8gb.interp, InterpMode::TemporalSmooth);

        // 12GB GPU (>=10240 MB): L4 + RIFE concurrent allowed!
        let mut gpu_12gb = rtx_3060_laptop_6gb();
        gpu_12gb.vram_mb = 12288;
        let clamped_12gb = clamp_enhancement_config(&combo, &gpu_12gb, &specs);
        assert_eq!(clamped_12gb.super_res, SuperResMode::SpanOnnx);
        assert_eq!(clamped_12gb.interp, InterpMode::RifeLiteFull);
    }

    #[test]
    fn live_probe_succeeds_without_panicking() {
        let live = probe_local_hardware();
        assert!(!live.gpu_name.is_empty());
        assert!(live.display_width >= 640);
    }

    #[test]
    fn compute_max_hw_tier_ranks_8k_down_to_sw() {
        let none = CodecTierSupport::default();
        assert_eq!(compute_max_hw_tier(none, none, none, none, none), "SW");

        let p1080 = CodecTierSupport {
            p1080: true,
            ..none
        };
        assert_eq!(compute_max_hw_tier(p1080, none, none, none, none), "1080P");

        let p2k = CodecTierSupport {
            p1080: true,
            p2k: true,
            ..none
        };
        assert_eq!(compute_max_hw_tier(p1080, p2k, none, none, none), "2K");

        let p4k = CodecTierSupport {
            p1080: true,
            p2k: true,
            p4k: true,
            p8k: false,
        };
        assert_eq!(compute_max_hw_tier(p4k, none, none, none, none), "4K");

        let p8k = CodecTierSupport {
            p1080: true,
            p2k: true,
            p4k: true,
            p8k: true,
        };
        assert_eq!(compute_max_hw_tier(p4k, none, p8k, none, none), "8K");
    }

    #[test]
    fn probe_hardware_decode_matrix_is_cached_and_valid() {
        let first = probe_hardware_decode_matrix();
        let second = probe_hardware_decode_matrix();
        assert_eq!(first, second);
        assert!(matches!(
            first.max_hw_tier.as_str(),
            "8K" | "4K" | "2K" | "1080P" | "SW"
        ));
    }
}
