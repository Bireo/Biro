//! Translates HardwareProfile + EnhancementConfig into concrete, safe libmpv/libplacebo
//! rendering properties, shader chains, 3D LUTs, audio DSP filters, and VapourSynth RIFE scripts.

use crate::roi_inpaint_vpy::{generate_unified_vpy, VapourSynthPipelineSpec};
use core_domain::{
    AudioDspProfile, EnhancementConfig, GpuVendor, HardwareProfile, HdrColorMode, InterpMode,
    LutPreset, MediaSpecs, PlatformOs, SuperResMode, WatermarkPurifyMode,
};
use core_hw::clamp_enhancement_config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Stage 1 uses media_kit's bundled libmpv; Stage 2 upgrades to custom libmpv 0.42+ & libplacebo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MpvBackendStage {
    Stage1MediaKit,
    Stage2CustomLibplacebo,
}

/// Asset directories for bundled tiny shaders/LUTs/SOFA and optional Windows AI pack.
#[derive(Debug, Clone, Default)]
pub struct PlayerAssetPaths {
    pub shaders_dir: PathBuf,
    pub luts_dir: PathBuf,
    pub sofa_file: Option<PathBuf>,
    pub windows_enhancer_pack_dir: Option<PathBuf>,
}

/// Resolved, conflict-free mpv runtime properties ready to apply to libmpv/media_kit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedMpvPlan {
    pub effective_config: EnhancementConfig,
    pub properties: BTreeMap<String, String>,
    pub glsl_shaders: Vec<String>,
    pub video_filters: Vec<String>,
    pub audio_filters: Vec<String>,
    pub vapoursynth_script: Option<String>,
    pub warnings: Vec<String>,
}

/// Compiles safe, hardware-clamped, conflict-free libmpv options for any platform & GPU.
pub fn build_mpv_plan(
    stage: MpvBackendStage,
    requested: &EnhancementConfig,
    profile: &HardwareProfile,
    specs: &MediaSpecs,
    assets: &PlayerAssetPaths,
) -> ResolvedMpvPlan {
    let mut cfg = clamp_enhancement_config(requested, profile, specs);
    let mut props = BTreeMap::new();
    let mut glsl_shaders = Vec::new();
    let mut video_filters = Vec::new();
    let mut audio_filters = Vec::new();
    let mut warnings = Vec::new();
    let mut vapoursynth_script = None;

    // 1. Hardware decoding & zero-copy GPU rendering backend
    let wants_rtx_d3d11vpp = stage == MpvBackendStage::Stage2CustomLibplacebo
        && profile.os == PlatformOs::Windows
        && (cfg.super_res == SuperResMode::RtxVsr || cfg.hdr_mode == HdrColorMode::RtxVideoHdr);

    if stage == MpvBackendStage::Stage1MediaKit {
        if cfg.super_res == SuperResMode::RtxVsr {
            warnings.push("Stage 1 基础内核暂未启用 D3D11VPP，已自动切换为 ArtCNN 神经网络着色器超分".into());
            cfg.super_res = SuperResMode::ArtCnnC4F16;
        } else if matches!(cfg.super_res, SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx) {
            warnings.push("Stage 1 基础内核暂未启用 L4 ONNX 超分，已平滑回退至 L3 ArtCNN C4F32 着色器超分".into());
            cfg.super_res = SuperResMode::ArtCnnC4F32;
        } else if cfg.super_res == SuperResMode::AnimeJanaiOnnx {
            warnings.push("Stage 1 基础内核暂未启用 L4 ONNX 超分，已平滑回退至 L3 Anime4K v4 L 动漫超分".into());
            cfg.super_res = SuperResMode::Anime4kLarge;
        }
        if cfg.hdr_mode == HdrColorMode::RtxVideoHdr {
            warnings.push("Stage 1 基础内核暂未启用 RTX Video HDR，已回退为 libplacebo 动态色调映射".into());
            cfg.hdr_mode = HdrColorMode::PlaceboToneMap;
        }
    }

    match profile.os {
        PlatformOs::Windows => {
            props.insert("hwdec".into(), if wants_rtx_d3d11vpp { "d3d11va" } else { "auto-safe" }.into());
            if stage == MpvBackendStage::Stage2CustomLibplacebo {
                props.insert("vo".into(), "gpu-next".into());
                props.insert(
                    "gpu-api".into(),
                    if wants_rtx_d3d11vpp { "d3d11" } else { "vulkan" }.into(),
                );
            }
        }
        PlatformOs::Ios | PlatformOs::MacOs => {
            props.insert("hwdec".into(), "videotoolbox".into());
            if stage == MpvBackendStage::Stage2CustomLibplacebo {
                props.insert("vo".into(), "gpu-next".into());
                props.insert("gpu-context".into(), "moltenvk".into());
            }
        }
        PlatformOs::Android => {
            props.insert("hwdec".into(), "mediacodec-copy".into());
            if stage == MpvBackendStage::Stage2CustomLibplacebo {
                props.insert("vo".into(), "gpu-next".into());
                props.insert("gpu-api".into(), "vulkan".into());
            }
        }
        PlatformOs::Linux => {
            props.insert("hwdec".into(), "auto-safe".into());
            if stage == MpvBackendStage::Stage2CustomLibplacebo {
                props.insert("vo".into(), "gpu-next".into());
                props.insert("gpu-api".into(), "vulkan".into());
            }
        }
    }

    // 1.5 Pre-upscale Lossless Purification Shaders (ALWAYS before Super-Res / MEMC!)
    if cfg.purify.clean_letterbox_ads {
        push_shader(&mut glsl_shaders, &assets.shaders_dir, "letterbox_purify.glsl");
    }
    let wants_roi_ai_vpy = cfg.purify.watermark_mode == WatermarkPurifyMode::AutoAiInpaint
        && assets.windows_enhancer_pack_dir.is_some();
    if cfg.purify.watermark_mode == WatermarkPurifyMode::AutoAiInpaint && !wants_roi_ai_vpy {
        warnings.push("未安装 Windows AI 增强包，已将画面去水印无感切至零显存时域真背景搬运".into());
        cfg.purify.watermark_mode = WatermarkPurifyMode::AutoTemporal;
    }
    if cfg.purify.watermark_mode == WatermarkPurifyMode::AutoTemporal {
        push_shader(&mut glsl_shaders, &assets.shaders_dir, "marquee_temporal_purify.glsl");
    } else if cfg.purify.watermark_mode == WatermarkPurifyMode::AlphaDeblend {
        // This plan lacks a verified/authorized explicit matte payload; selecting the mode
        // is not permission to run a transformation. The native execution adapter handles
        // the actual opt-in parameters and reports their status.
        warnings.push("物理逆混合等待已授权的显式遮罩参数；未自动启用旧时域滤镜".into());
        cfg.purify.watermark_mode = WatermarkPurifyMode::Off;
    }

    // 2. Super-Resolution & RTX VSR (strictly mutually exclusive with GLSL upscalers)
    if wants_rtx_d3d11vpp && cfg.super_res == SuperResMode::RtxVsr {
        // Handled by D3D11VPP below; do NOT stack GLSL upscalers on top of RTX VSR.
    } else {
        match cfg.super_res {
            SuperResMode::Off => {}
            SuperResMode::CasLight => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "cas.glsl");
            }
            SuperResMode::FsrEasu => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "FSR.glsl");
            }
            SuperResMode::Anime4kSmall => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Clamp_Highlights.glsl");
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Restore_CNN_S.glsl");
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Upscale_CNN_x2_S.glsl");
            }
            SuperResMode::Anime4kMedium => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Clamp_Highlights.glsl");
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Restore_CNN_M.glsl");
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Upscale_CNN_x2_M.glsl");
            }
            SuperResMode::Anime4kLarge => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Clamp_Highlights.glsl");
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Restore_CNN_L.glsl");
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Upscale_CNN_x2_L.glsl");
            }
            SuperResMode::ArtCnnC4F16 => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "ArtCNN_C4F16.glsl");
            }
            SuperResMode::ArtCnnC4F32 => {
                push_shader(&mut glsl_shaders, &assets.shaders_dir, "ArtCNN_C4F32.glsl");
            }
            SuperResMode::RtxVsr => {}
            SuperResMode::SpanOnnx | SuperResMode::RealEsrganOnnx => {
                if let Some(pack_dir) = &assets.windows_enhancer_pack_dir {
                    let script_file = if cfg.super_res == SuperResMode::RealEsrganOnnx { "sr_l4_realesrgan.vpy" } else { "sr_l4_span.vpy" };
                    let script_path = pack_dir.join("scripts").join(script_file);
                    video_filters.push(format!(
                        "vapoursynth=file={}:buffered-frames=4:concurrent-frames=2",
                        escape_lavfi_path(&script_path)
                    ));
                } else {
                    warnings.push("未安装 L4 超分扩展包，已平滑回落至 L3 ArtCNN C4F32 着色器超分".into());
                    cfg.super_res = SuperResMode::ArtCnnC4F32;
                    push_shader(&mut glsl_shaders, &assets.shaders_dir, "ArtCNN_C4F32.glsl");
                }
            }
            SuperResMode::AnimeJanaiOnnx => {
                if let Some(pack_dir) = &assets.windows_enhancer_pack_dir {
                    let script_path = pack_dir.join("scripts").join("sr_l4_animejanai.vpy");
                    video_filters.push(format!(
                        "vapoursynth=file={}:buffered-frames=4:concurrent-frames=2",
                        escape_lavfi_path(&script_path)
                    ));
                } else {
                    warnings.push("未安装 L4 超分扩展包，已平滑回落至 L3 Anime4K v4 L 动漫超分".into());
                    cfg.super_res = SuperResMode::Anime4kLarge;
                    push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Clamp_Highlights.glsl");
                    push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Restore_CNN_L.glsl");
                    push_shader(&mut glsl_shaders, &assets.shaders_dir, "Anime4K_Upscale_CNN_x2_L.glsl");
                }
            }
        }
    }

    // 3. HDR & "Zhencai" Color Pipeline (prevents double SDR-to-HDR expansion)
    if wants_rtx_d3d11vpp {
        let mut d3d_opts = Vec::new();
        if cfg.super_res == SuperResMode::RtxVsr {
            d3d_opts.push("scaling-mode=nvidia");
        }
        if cfg.hdr_mode == HdrColorMode::RtxVideoHdr && !specs.is_hdr() {
            d3d_opts.push("rtx-hdr=yes");
            props.insert("target-colorspace-hint".into(), "yes".into());
        }
        if !d3d_opts.is_empty() {
            video_filters.push(format!("d3d11vpp={}", d3d_opts.join(":")));
        }
    } else {
        match cfg.hdr_mode {
            HdrColorMode::AutoPassthrough => {
                if profile.display_hdr_enabled {
                    props.insert("target-colorspace-hint".into(), "yes".into());
                }
                props.insert("tone-mapping".into(), "bt.2446a".into());
                props.insert("hdr-compute-peak".into(), "yes".into());
            }
            HdrColorMode::PlaceboToneMap => {
                props.insert("tone-mapping".into(), "spline".into());
                props.insert("hdr-compute-peak".into(), "yes".into());
                props.insert("hdr-peak-percentile".into(), "99.9".into());
            }
            HdrColorMode::PlaceboInverseHdr => {
                props.insert("target-colorspace-hint".into(), "yes".into());
                props.insert("inverse-tone-mapping".into(), "yes".into());
                props.insert("gamut-expansion".into(), "yes".into());
                props.insert("tone-mapping".into(), "spline".into());
                let peak = profile.display_max_luminance_nits.clamp(400.0, 1600.0) as u32;
                props.insert("target-peak".into(), peak.to_string());
            }
            HdrColorMode::RtxVideoHdr => {}
        }
    }

    // Debanding & 3D LUT presets
    if cfg.deband {
        props.insert("deband".into(), "yes".into());
        props.insert("deband-iterations".into(), "2".into());
        props.insert("deband-threshold".into(), "35".into());
    }
    if let Some(lut_file) = lut_filename(cfg.lut) {
        let p = assets.luts_dir.join(lut_file);
        props.insert("lut".into(), p.to_string_lossy().to_string());
    }

    // Real-time split compare slider (original vs enhanced)
    if let Some(ratio) = cfg.split_compare_ratio {
        push_shader(&mut glsl_shaders, &assets.shaders_dir, "split_compare.glsl");
        props.insert("glsl-shader-opts".into(), format!("split_pos={ratio:.3}"));
    }

    // 4. Unified Single-Node VapourSynth (Local ROI TensorRT Inpaint -> RIFE) & Frame Interpolation
    let mut wants_rife_vpy = false;
    match cfg.interp {
        InterpMode::Off => {
            props.insert("interpolation".into(), "no".into());
        }
        InterpMode::TemporalSmooth => {
            props.insert("video-sync".into(), "display-resample".into());
            props.insert("interpolation".into(), "yes".into());
            props.insert("tscale".into(), "oversample".into());
        }
        InterpMode::RifeLiteHalfScale | InterpMode::RifeLiteFull | InterpMode::RifeHighFull => {
            if assets.windows_enhancer_pack_dir.is_some() {
                wants_rife_vpy = true;
            } else {
                warnings.push("未安装 Windows AI 补帧扩展包，已安全回退为轻量防抖平滑模式".into());
                cfg.interp = InterpMode::TemporalSmooth;
                props.insert("video-sync".into(), "display-resample".into());
                props.insert("interpolation".into(), "yes".into());
                props.insert("tscale".into(), "oversample".into());
            }
        }
    }

    if (wants_roi_ai_vpy || wants_rife_vpy) && assets.windows_enhancer_pack_dir.is_some() {
        let pack_dir = assets.windows_enhancer_pack_dir.as_ref().unwrap();
        let script_path = pack_dir.join("scripts").join("cinema_pipeline.vpy");
        let scale = if cfg.interp == InterpMode::RifeLiteHalfScale {
            0.5
        } else {
            1.0
        };
        let model = if cfg.interp == InterpMode::RifeHighFull {
            "rife_v4.26_heavy"
        } else {
            "rife_v4.25_lite"
        };
        let backend = if profile.gpu_vendor == GpuVendor::Nvidia {
            "trt_fp16"
        } else {
            "directml_fp16"
        };
        let target_fps = profile.display_refresh_hz.clamp(48, 120);
        // Single VapourSynth filter node chains ROI_Inpaint -> RIFE with zero extra CPU/GPU roundtrip.
        video_filters.insert(
            0,
            format!(
                "vapoursynth=file={}:buffered-frames=4:concurrent-frames=2",
                escape_lavfi_path(&script_path)
            ),
        );
        if profile.vrr_enabled {
            props.insert("d3d11-sync-interval".into(), "0".into());
        }
        vapoursynth_script = Some(generate_unified_vpy(&VapourSynthPipelineSpec {
            enable_roi_inpaint: wants_roi_ai_vpy,
            purify: &cfg.purify,
            enable_rife: wants_rife_vpy,
            rife_model: model,
            rife_scale: scale,
            target_fps,
            backend,
        }));
    }

    // 5. Audio DSP ("Zhencai" Spatial HRTF / Night Dialogue Boost / Bitstream Passthrough)
    match cfg.audio_dsp {
        AudioDspProfile::Native => {}
        AudioDspProfile::SpatialHrtf => {
            if let Some(sofa) = &assets.sofa_file {
                audio_filters.push(format!(
                    "lavfi=[sofalizer=sofa={}:gain=-3,loudnorm=I=-16:TP=-1.5:LRA=11]",
                    escape_lavfi_path(sofa)
                ));
            } else {
                warnings.push("缺少 HRTF .sofa 声学文件，已切换为标准响度均衡".into());
                audio_filters.push("lavfi=[loudnorm=I=-16:TP=-1.5:LRA=11]".into());
            }
        }
        AudioDspProfile::NightDialogueBoost => {
            audio_filters.push("lavfi=[dynaudnorm=f=150:g=15:p=0.95,loudnorm=I=-18:TP=-2.0:LRA=11]".into());
        }
        AudioDspProfile::SpatialNightCombo => {
            if let Some(sofa) = &assets.sofa_file {
                audio_filters.push(format!(
                    "lavfi=[sofalizer=sofa={}:gain=-3,dynaudnorm=f=150:g=15:p=0.95,loudnorm=I=-18:TP=-2.0:LRA=11]",
                    escape_lavfi_path(sofa)
                ));
            } else {
                audio_filters.push("lavfi=[dynaudnorm=f=150:g=15:p=0.95,loudnorm=I=-18:TP=-2.0:LRA=11]".into());
            }
        }
        AudioDspProfile::BitstreamPassthrough => {
            props.insert("audio-spdif".into(), "ac3,eac3,dts-hd,truehd".into());
        }
    }

    if !glsl_shaders.is_empty() {
        let sep = if profile.os == PlatformOs::Windows { ";" } else { ":" };
        props.insert("glsl-shaders".into(), glsl_shaders.join(sep));
    }
    if !video_filters.is_empty() {
        props.insert("vf".into(), video_filters.join(","));
    }
    if !audio_filters.is_empty() {
        props.insert("af".into(), audio_filters.join(","));
    }

    ResolvedMpvPlan {
        effective_config: cfg,
        properties: props,
        glsl_shaders,
        video_filters,
        audio_filters,
        vapoursynth_script,
        warnings,
    }
}

fn push_shader(list: &mut Vec<String>, dir: &Path, filename: &str) {
    list.push(dir.join(filename).to_string_lossy().to_string());
}

fn lut_filename(preset: LutPreset) -> Option<&'static str> {
    match preset {
        LutPreset::None => None,
        LutPreset::CinemaVivid => Some("cinema_vivid.cube"),
        LutPreset::AnimeClear => Some("anime_clear.cube"),
        LutPreset::FilmDark => Some("film_dark.cube"),
        LutPreset::NightWarm => Some("night_warm.cube"),
    }
}

/// Escapes paths cleanly for FFmpeg lavfi/mpv filter syntax on Windows & POSIX.
pub fn escape_lavfi_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    normalized.replace(':', r"\:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win_6gb_gpu() -> HardwareProfile {
        HardwareProfile {
            os: PlatformOs::Windows,
            gpu_vendor: GpuVendor::Nvidia,
            is_discrete_gpu: true,
            vram_mb: 6144,
            supports_rtx_video: true,
            ..HardwareProfile::default()
        }
    }

    #[test]
    fn l4_onnx_modes_serde_and_mpv_plan_work_with_fallback() {
        assert_eq!(serde_json::to_string(&SuperResMode::SpanOnnx).unwrap(), "\"span_onnx\"");
        assert_eq!(serde_json::to_string(&SuperResMode::RealEsrganOnnx).unwrap(), "\"real_esrgan_onnx\"");
        assert_eq!(serde_json::from_str::<SuperResMode>("\"apisr_onnx\"").unwrap(), SuperResMode::RealEsrganOnnx);
        assert_eq!(
            serde_json::from_str::<SuperResMode>("\"span_onnx\"").unwrap(),
            SuperResMode::SpanOnnx
        );
        assert_eq!(
            serde_json::to_string(&SuperResMode::AnimeJanaiOnnx).unwrap(),
            "\"animejanai_onnx\""
        );
        assert_eq!(
            serde_json::from_str::<SuperResMode>("\"animejanai_onnx\"").unwrap(),
            SuperResMode::AnimeJanaiOnnx
        );

        let profile = win_6gb_gpu();
        let specs = MediaSpecs {
            height: Some(1080),
            ..MediaSpecs::default()
        };
        let with_pack = PlayerAssetPaths {
            shaders_dir: PathBuf::from(r"C:\Cinema\shaders"),
            luts_dir: PathBuf::from(r"C:\Cinema\luts"),
            sofa_file: None,
            windows_enhancer_pack_dir: Some(PathBuf::from(r"C:\Cinema\enhancer-pack")),
        };
        let without_pack = PlayerAssetPaths {
            windows_enhancer_pack_dir: None,
            ..with_pack.clone()
        };

        let span_cfg = EnhancementConfig {
            super_res: SuperResMode::SpanOnnx,
            ..EnhancementConfig::default()
        };
        let plan_ok = build_mpv_plan(
            MpvBackendStage::Stage2CustomLibplacebo,
            &span_cfg,
            &profile,
            &specs,
            &with_pack,
        );
        assert_eq!(plan_ok.effective_config.super_res, SuperResMode::SpanOnnx);
        assert!(plan_ok.video_filters.iter().any(|f| f.contains("sr_l4_span.vpy")));
        assert!(plan_ok.warnings.is_empty());

        let plan_no_pack = build_mpv_plan(
            MpvBackendStage::Stage2CustomLibplacebo,
            &span_cfg,
            &profile,
            &specs,
            &without_pack,
        );
        assert_eq!(plan_no_pack.effective_config.super_res, SuperResMode::ArtCnnC4F32);
        assert!(plan_no_pack.glsl_shaders.iter().any(|s| s.ends_with("ArtCNN_C4F32.glsl")));
        assert!(!plan_no_pack.warnings.is_empty());

        let anime_cfg = EnhancementConfig {
            super_res: SuperResMode::AnimeJanaiOnnx,
            ..EnhancementConfig::default()
        };
        let plan_stage1 = build_mpv_plan(
            MpvBackendStage::Stage1MediaKit,
            &anime_cfg,
            &profile,
            &specs,
            &with_pack,
        );
        assert_eq!(plan_stage1.effective_config.super_res, SuperResMode::Anime4kLarge);
        assert!(plan_stage1.glsl_shaders.iter().any(|s| s.ends_with("Anime4K_Upscale_CNN_x2_L.glsl")));
        assert!(!plan_stage1.warnings.is_empty());
    }
}
