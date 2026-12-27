//! Player engine orchestration, libmpv/libplacebo shader/HDR/RIFE/Audio profile builder,
//! multi-source failover, auto-skip, and Windows enhancer pack verification.

pub mod hls_cleaner;
pub mod mpv_profile;
pub mod orchestrator;
pub mod roi_inpaint_vpy;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlayerError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Backend error: {0}")]
    Backend(String),
}

#[cfg(test)]
mod tests {
    use super::mpv_profile::{build_mpv_plan, MpvBackendStage, PlayerAssetPaths};
    use super::orchestrator::{
        check_auto_skip, should_preload_next_episode, verify_pack_sha256, FailoverSession,
    };
    use core_domain::{
        AudioDspProfile, AutomationPolicy, DynamicRange, EnhancementConfig, GpuVendor,
        HardwareProfile, HdrColorMode, InterpMode, LutPreset, MediaSpecs, NetworkKind, PlatformOs,
        SkipKind, SkipSegment, SourceKind, StreamCandidate, SuperResMode,
    };
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn rtx_profile() -> HardwareProfile {
        HardwareProfile {
            os: PlatformOs::Windows,
            gpu_name: "NVIDIA GeForce RTX 3060 Laptop GPU".into(),
            gpu_vendor: GpuVendor::Nvidia,
            is_discrete_gpu: true,
            vram_mb: 6144,
            supports_rtx_video: true,
            display_hdr_enabled: true,
            display_refresh_hz: 144,
            vrr_enabled: true,
            ..HardwareProfile::default()
        }
    }

    #[test]
    fn stage2_rtx_vsr_and_rtx_hdr_stay_mutually_exclusive_with_glsl_and_placebo_itm() {
        let profile = rtx_profile();
        let specs = MediaSpecs {
            height: Some(1080),
            dynamic_range: vec![DynamicRange::Sdr],
            ..MediaSpecs::default()
        };
        let cfg = EnhancementConfig {
            super_res: SuperResMode::RtxVsr,
            hdr_mode: HdrColorMode::RtxVideoHdr,
            lut: LutPreset::CinemaVivid,
            deband: true,
            interp: InterpMode::RifeLiteFull, // 6GB VRAM must auto-clamp to HalfScale!
            audio_dsp: AudioDspProfile::SpatialNightCombo,
            split_compare_ratio: Some(0.5),
            ..EnhancementConfig::default()
        };
        let assets = PlayerAssetPaths {
            shaders_dir: PathBuf::from(r"C:\Cinema\shaders"),
            luts_dir: PathBuf::from(r"C:\Cinema\luts"),
            sofa_file: Some(PathBuf::from(r"C:\Cinema\sofa\cinema.sofa")),
            windows_enhancer_pack_dir: Some(PathBuf::from(r"C:\Cinema\enhancer-pack")),
        };

        let plan = build_mpv_plan(
            MpvBackendStage::Stage2CustomLibplacebo,
            &cfg,
            &profile,
            &specs,
            &assets,
        );
        // Must NOT stack Anime4K/ArtCNN on top of RTX VSR (only default letterbox_purify + split_compare allowed).
        assert_eq!(plan.glsl_shaders.len(), 2);
        assert!(plan.glsl_shaders[0].ends_with("letterbox_purify.glsl"));
        assert!(plan.glsl_shaders[1].ends_with("split_compare.glsl"));
        assert!(plan.video_filters.iter().any(|vf| vf.contains("d3d11vpp=scaling-mode=nvidia:rtx-hdr=yes")));
        assert!(!plan.properties.contains_key("inverse-tone-mapping"));
        // 6GB VRAM clamped RIFE to half-scale and disabled VRR sync interval stutter.
        assert_eq!(plan.effective_config.interp, InterpMode::RifeLiteHalfScale);
        assert_eq!(plan.properties.get("d3d11-sync-interval").map(String::as_str), Some("0"));
        assert!(plan.vapoursynth_script.as_deref().unwrap().contains("scale=0.5"));
        // Audio DSP properly escaped Windows drive colon in lavfi sofalizer path.
        assert!(plan.audio_filters[0].contains(r"C\:/Cinema/sofa/cinema.sofa"));
    }

    #[test]
    fn purify_shaders_always_precede_superres_and_single_node_vpy_chains_roi_before_rife() {
        let profile = rtx_profile();
        let specs = MediaSpecs {
            height: Some(1080),
            ..MediaSpecs::default()
        };
        let mut cfg = EnhancementConfig {
            super_res: SuperResMode::ArtCnnC4F16,
            split_compare_ratio: Some(0.5),
            ..EnhancementConfig::default()
        };
        cfg.purify.watermark_mode = core_domain::WatermarkPurifyMode::AutoTemporal;
        let assets = PlayerAssetPaths {
            shaders_dir: PathBuf::from(r"C:\Cinema\shaders"),
            luts_dir: PathBuf::from(r"C:\Cinema\luts"),
            sofa_file: None,
            windows_enhancer_pack_dir: Some(PathBuf::from(r"C:\Cinema\enhancer-pack")),
        };

        let plan = build_mpv_plan(
            MpvBackendStage::Stage2CustomLibplacebo,
            &cfg,
            &profile,
            &specs,
            &assets,
        );
        assert_eq!(plan.glsl_shaders.len(), 4);
        assert!(plan.glsl_shaders[0].ends_with("letterbox_purify.glsl"));
        assert!(plan.glsl_shaders[1].ends_with("marquee_temporal_purify.glsl"));
        assert!(plan.glsl_shaders[2].ends_with("ArtCNN_C4F16.glsl"));
        assert!(plan.glsl_shaders[3].ends_with("split_compare.glsl"));

        // Verify unified single-node VapourSynth for AutoAiInpaint + RIFE on 12GB TierS GPU.
        let mut tier_s = profile;
        tier_s.vram_mb = 12288;
        cfg.purify.watermark_mode = core_domain::WatermarkPurifyMode::AutoAiInpaint;
        cfg.interp = InterpMode::RifeLiteFull;
        let ai_plan = build_mpv_plan(
            MpvBackendStage::Stage2CustomLibplacebo,
            &cfg,
            &tier_s,
            &specs,
            &assets,
        );
        let vpy_count = ai_plan.video_filters.iter().filter(|f| f.starts_with("vapoursynth=")).count();
        assert_eq!(vpy_count, 1);
        let script = ai_plan.vapoursynth_script.as_deref().unwrap();
        assert!(!script.contains("_apply_roi_inpaint"));
        assert!(!script.contains("core.std.Overlay"));
        assert!(!script.contains("scene_change=True"));
        assert!(!script.contains("AssumeFPS"));
        assert!(script.contains("SCDetect"));
        assert!(script.contains("RIFE("));
        assert!(script.contains("video_player=True"));
    }

    #[test]
    fn ranks_candidates_and_fails_over_preserving_millisecond_position() {
        let low = StreamCandidate {
            id: "s-low".into(),
            source_id: "addon".into(),
            source_kind: SourceKind::StremioAddon,
            label: "720p".into(),
            url: "https://a.test/720.mp4".into(),
            headers: BTreeMap::new(),
            specs: MediaSpecs {
                height: Some(720),
                ..MediaSpecs::default()
            },
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: Some(300),
        };
        let high = StreamCandidate {
            id: "s-4k".into(),
            source_id: "nas".into(),
            source_kind: SourceKind::Smb,
            label: "4K DV".into(),
            url: r"\\nas\4k.mkv".into(),
            headers: BTreeMap::new(),
            specs: MediaSpecs {
                height: Some(2160),
                dynamic_range: vec![DynamicRange::DolbyVision],
                ..MediaSpecs::default()
            },
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: Some(2),
        };

        let mut session = FailoverSession::new(vec![low, high]);
        assert_eq!(session.active().unwrap().id, "s-4k");

        let next = session
            .failover_to_next("m1", 123_456, EnhancementConfig::default())
            .unwrap();
        assert_eq!(next.candidate.id, "s-low");
        assert_eq!(next.start_position_ms, 123_456);
    }

    #[test]
    fn auto_skip_cellular_preload_and_sha256_verifier_work() {
        let policy = AutomationPolicy::default();
        let segs = vec![SkipSegment {
            kind: SkipKind::Intro,
            start_sec: 85.0,
            end_sec: 175.0,
            source: "addon".into(),
        }];
        assert_eq!(check_auto_skip(90.0, &segs, &policy), Some(175.0));
        assert_eq!(check_auto_skip(10.0, &segs, &policy), None);

        let mut p = rtx_profile();
        p.network_kind = NetworkKind::Wifi;
        assert!(should_preload_next_episode(60.0, &p, &policy));
        p.network_kind = NetworkKind::Cellular;
        assert!(!should_preload_next_episode(60.0, &p, &policy));

        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"rife-pack-bytes").unwrap();
        let expected = hex::encode(Sha256::digest(b"rife-pack-bytes"));
        assert!(verify_pack_sha256(tmp.path(), &expected).unwrap());
        assert!(!verify_pack_sha256(tmp.path(), "0000").unwrap());
    }

    #[test]
    fn art_cnn_c4_f32_and_rtx_vsr_serde_and_plan_work() {
        for (mode, wire) in [
            (SuperResMode::ArtCnnC4F32, "\"art_cnn_c4_f32\""),
            (SuperResMode::RtxVsr, "\"rtx_vsr\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), wire);
            assert_eq!(serde_json::from_str::<SuperResMode>(wire).unwrap(), mode);
        }

        let mut tier_s = rtx_profile();
        tier_s.vram_mb = 12288;
        let specs = MediaSpecs {
            height: Some(1080),
            ..MediaSpecs::default()
        };
        let assets = PlayerAssetPaths {
            shaders_dir: PathBuf::from(r"C:\Cinema\shaders"),
            luts_dir: PathBuf::from(r"C:\Cinema\luts"),
            sofa_file: None,
            windows_enhancer_pack_dir: None,
        };
        let f32_cfg = EnhancementConfig {
            super_res: SuperResMode::ArtCnnC4F32,
            ..EnhancementConfig::default()
        };
        let f32_plan = build_mpv_plan(
            MpvBackendStage::Stage2CustomLibplacebo,
            &f32_cfg,
            &tier_s,
            &specs,
            &assets,
        );
        assert_eq!(f32_plan.effective_config.super_res, SuperResMode::ArtCnnC4F32);
        assert!(f32_plan.glsl_shaders.iter().any(|s| s.ends_with("ArtCNN_C4F32.glsl")));

        let rtx_cfg = EnhancementConfig {
            super_res: SuperResMode::RtxVsr,
            ..EnhancementConfig::default()
        };
        let stage1_rtx = build_mpv_plan(
            MpvBackendStage::Stage1MediaKit,
            &rtx_cfg,
            &tier_s,
            &specs,
            &assets,
        );
        assert_eq!(stage1_rtx.effective_config.super_res, SuperResMode::ArtCnnC4F16);
        assert!(stage1_rtx.glsl_shaders.iter().any(|s| s.ends_with("ArtCNN_C4F16.glsl")));
        assert!(!stage1_rtx.warnings.is_empty());
    }
}
