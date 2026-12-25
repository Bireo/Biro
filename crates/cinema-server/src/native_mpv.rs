//! Real Native GPU-Next Cinema Engine Controller (`native_mpv.rs`):
//! Launches the downloaded `mpv.exe` (`--vo=gpu-next` / `libplacebo` / Vulkan / D3D11VPP RTX VSR)
//! with tiered L1–L4 super-resolution (CAS / Anime4K S-M-L / ArtCNN C4F16-F32 / RTX VSR /
//! L4 SPAN x2 & 2x-AnimeJaNai ONNX DirectML) and real VapourSynth + VS-ORT DirectML `RIFE v4.25 Lite`
//! 60fps script, with strict VRAM mutual exclusion and zero-error fallback to L3.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

const PIPE_PATH: &str = r"\\.\pipe\biro-mpv-ipc";

#[derive(Debug, Clone, Deserialize)]
pub struct NativeLaunchReq {
    pub stream_url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub start_sec: f64,
    /// `"off" | "cas_light" | "anime4k_small" | "anime4k_medium" | "anime4k_large" | "art_cnn_c4_f16" | "art_cnn_c4_f32" | "rtx_vsr" | "span_onnx" | "animejanai_onnx"`
    #[serde(default = "default_sr")]
    pub super_res: String,
    /// `"off" | "display_resample" | "temporal_smooth" | "rife_60fps" | "rife_lite_half_scale"`
    #[serde(default)]
    pub interp: String,
    #[serde(default)]
    pub rtx_hdr: bool,
}

fn default_sr() -> String {
    "art_cnn_c4_f32".to_string()
}

#[derive(Debug, Clone)]
pub struct NativeLaunchEnv<'a> {
    pub shaders_dir: &'a Path,
    pub rife_vpy: Option<&'a Path>,
    pub l4_span_vpy: Option<&'a Path>,
    pub l4_animejanai_vpy: Option<&'a Path>,
    pub vram_mb: u64,
    pub is_discrete_gpu: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedNativeLaunchPlan {
    pub tier: String,
    pub effective_super_res: String,
    pub effective_interp: String,
    pub active_shaders: Vec<String>,
    pub backend: String,
    pub warnings: Vec<String>,
    pub args: Vec<String>,
    pub vs_env_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativePlayerSessionInfo {
    pub running: bool,
    pub title: String,
    pub tier: String,
    pub super_res: String,
    pub effective_super_res: String,
    pub interp: String,
    pub effective_interp: String,
    pub rtx_hdr: bool,
    pub active_shaders: Vec<String>,
    pub backend: String,
    pub warnings: Vec<String>,
}

/// Pure launch-plan resolver for tiered L1–L4 super-resolution, VRAM guards, L4+RIFE mutual
/// exclusion (<10240 MB VRAM), and zero-error graceful fallback to L3 shaders.
pub fn resolve_native_launch_plan(
    env: &NativeLaunchEnv<'_>,
    req: &NativeLaunchReq,
) -> Result<ResolvedNativeLaunchPlan, String> {
    let mut warnings: Vec<String> = Vec::new();
    let mut active_l4_vpy: Option<&Path> = None;

    let (tier, effective_super_res) = match req.super_res.as_str() {
        "off" | "" => ("off".to_string(), "off".to_string()),
        "cas_light" => ("L1".to_string(), "cas_light".to_string()),
        "anime4k_small" => ("L2".to_string(), "anime4k_small".to_string()),
        "anime4k_medium" => ("L3".to_string(), "anime4k_medium".to_string()),
        "anime4k_large" => ("L3".to_string(), "anime4k_large".to_string()),
        "art_cnn_c4_f16" | "dlss_detail" => ("L3".to_string(), "art_cnn_c4_f16".to_string()),
        "art_cnn_c4_f32" | "ultra_4k" => ("L3".to_string(), "art_cnn_c4_f32".to_string()),
        "rtx_vsr" => ("L3".to_string(), "rtx_vsr".to_string()),
        "span_onnx" | "animejanai_onnx" | "anime_janai_onnx" => {
            let is_span = req.super_res == "span_onnx";
            let l3_fallback = if is_span {
                "art_cnn_c4_f32"
            } else {
                "anime4k_large"
            };
            if !(env.is_discrete_gpu && env.vram_mb >= 6000) {
                warnings.push(
                    "当前显卡不满足 L4 ONNX 超分硬性要求（需 >=6GB 独立显卡），已平滑回落至 L3 着色器超分"
                        .into(),
                );
                ("L3".to_string(), l3_fallback.to_string())
            } else if let Some(vpy) = if is_span {
                env.l4_span_vpy
            } else {
                env.l4_animejanai_vpy
            } {
                active_l4_vpy = Some(vpy);
                (
                    "L4".to_string(),
                    if is_span {
                        "span_onnx".to_string()
                    } else {
                        "animejanai_onnx".to_string()
                    },
                )
            } else {
                warnings.push(
                    "未安装 L4 超分扩展包或 VapourSynth 运行时，已平滑回落至 L3 着色器超分".into(),
                );
                ("L3".to_string(), l3_fallback.to_string())
            }
        }
        _ => ("off".to_string(), "off".to_string()),
    };

    // Collect GLSL shaders when not using RTX VSR or L4 ONNX VapourSynth
    let mut active_shaders: Vec<String> = Vec::new();
    let mut shader_paths: Vec<PathBuf> = Vec::new();
    if effective_super_res != "rtx_vsr" && active_l4_vpy.is_none() {
        let list: &[&str] = match effective_super_res.as_str() {
            "cas_light" => &["cas.glsl"],
            "anime4k_small" => &[
                "Anime4K_Clamp_Highlights.glsl",
                "Anime4K_Restore_CNN_S.glsl",
                "Anime4K_Upscale_CNN_x2_S.glsl",
            ],
            "anime4k_medium" => &[
                "Anime4K_Clamp_Highlights.glsl",
                "Anime4K_Restore_CNN_M.glsl",
                "Anime4K_Upscale_CNN_x2_M.glsl",
            ],
            "anime4k_large" => &[
                "Anime4K_Clamp_Highlights.glsl",
                "Anime4K_Restore_CNN_L.glsl",
                "Anime4K_Upscale_CNN_x2_L.glsl",
            ],
            "art_cnn_c4_f16" => &["ArtCNN_C4F16.glsl"],
            "art_cnn_c4_f32" => &["ArtCNN_C4F32.glsl"],
            _ => &[],
        };
        for f in list {
            let p = env.shaders_dir.join(f);
            if p.is_file() {
                active_shaders.push((*f).to_string());
                shader_paths.push(p);
            }
        }
    }

    // Resolve frame interpolation + L4/RIFE VRAM mutual exclusion (<10240 MB)
    let wants_rife = matches!(
        req.interp.as_str(),
        "rife_60fps" | "rife_lite_half_scale" | "rife_lite_full" | "rife_high_full"
    );
    let mut active_rife_vpy: Option<&Path> = None;
    let effective_interp = if wants_rife {
        if tier == "L4" && env.vram_mb < 10_240 {
            warnings.push(
                "6–8GB 显存下 L4 ONNX 超分与 RIFE 补帧互斥，已自动切换为影院平滑防爆卡".into(),
            );
            "display_resample".to_string()
        } else if let Some(vpy) = env.rife_vpy {
            active_rife_vpy = Some(vpy);
            "rife_60fps".to_string()
        } else {
            return Err(
                "尚未安装「真 AI 补帧引擎包 (RIFE v4.25 + VapourSynth)」，请先下载安装".into(),
            );
        }
    } else if matches!(req.interp.as_str(), "display_resample" | "temporal_smooth") {
        "display_resample".to_string()
    } else {
        "off".to_string()
    };

    let mut args = vec![
        "--vo=gpu-next".to_string(),
        format!("--input-ipc-server={PIPE_PATH}"),
        "--force-window=immediate".to_string(),
        "--keep-open=yes".to_string(),
        "--osc=yes".to_string(),
        "--cache=yes".to_string(),
        "--demuxer-max-bytes=180MiB".to_string(),
        "--demuxer-readahead-secs=30".to_string(),
        format!(
            "--title=Biro 原生 GPU · {}",
            if req.title.trim().is_empty() {
                "正在播放"
            } else {
                req.title.trim()
            }
        ),
    ];

    if req.start_sec > 2.0 {
        args.push(format!("--start={:.1}", req.start_sec));
    }

    let wants_d3d11 = effective_super_res == "rtx_vsr" || req.rtx_hdr;
    if wants_d3d11 {
        args.push("--gpu-api=d3d11".to_string());
        args.push("--hwdec=d3d11va".to_string());
        let mut opts = Vec::new();
        if effective_super_res == "rtx_vsr" {
            opts.push("scaling-mode=nvidia");
        }
        if req.rtx_hdr {
            opts.push("nvidia-true-hdr");
        }
        if !opts.is_empty() {
            args.push(format!("--vf=d3d11vpp={}", opts.join(":")));
        }
    } else {
        args.push("--gpu-api=vulkan".to_string());
        args.push("--hwdec=auto-safe".to_string());
    }

    let mut vs_env_dir: Option<PathBuf> = None;
    let backend = if let Some(vpy) = active_l4_vpy {
        args.push(format!("--vf-append=vapoursynth={}", vpy.to_string_lossy()));
        vs_env_dir = vpy
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("vapoursynth"));
        if req.rtx_hdr {
            "mpv gpu-next (D3D11 + L4 ONNX DirectML + RTX HDR)".to_string()
        } else {
            "mpv gpu-next (Vulkan + L4 ONNX DirectML)".to_string()
        }
    } else if effective_super_res == "rtx_vsr" {
        "mpv gpu-next (D3D11 + RTX VSR/HDR)".to_string()
    } else {
        if !shader_paths.is_empty() {
            let joined = shader_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(";");
            args.push(format!("--glsl-shaders={joined}"));
        }
        if req.rtx_hdr {
            "mpv gpu-next (D3D11 + libplacebo + RTX HDR)".to_string()
        } else {
            "mpv gpu-next (Vulkan libplacebo)".to_string()
        }
    };

    if let Some(vpy) = active_rife_vpy {
        args.push(format!("--vf-append=vapoursynth={}", vpy.to_string_lossy()));
        args.push("--video-sync=display-resample".to_string());
        if vs_env_dir.is_none() {
            vs_env_dir = vpy
                .parent()
                .and_then(|p| p.parent())
                .map(|p| p.join("vapoursynth"));
        }
    } else if effective_interp == "display_resample" {
        args.push("--video-sync=display-resample".to_string());
        args.push("--interpolation=yes".to_string());
        args.push("--tscale=oversample".to_string());
    }

    Ok(ResolvedNativeLaunchPlan {
        tier,
        effective_super_res,
        effective_interp,
        active_shaders,
        backend,
        warnings,
        args,
        vs_env_dir,
    })
}

struct RunningMpv {
    child: Child,
    info: NativePlayerSessionInfo,
}

#[derive(Clone, Default)]
pub struct NativeMpvController {
    inner: Arc<Mutex<Option<RunningMpv>>>,
}

impl NativeMpvController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> Value {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return json!({ "running": false }),
        };
        if let Some(run) = guard.as_mut() {
            if let Ok(Some(_)) = run.child.try_wait() {
                *guard = None;
                return json!({ "running": false });
            }
            return json!({
                "running": true,
                "session": run.info,
            });
        }
        json!({ "running": false })
    }

    pub fn stop(&self) -> bool {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return false,
        };
        if let Some(mut run) = guard.take() {
            let _ = send_mpv_ipc_json(&json!({ "command": ["quit"] }));
            let _ = run.child.kill();
            let _ = run.child.wait();
            return true;
        }
        false
    }

    pub fn launch(
        &self,
        mpv_exe: &Path,
        env: &NativeLaunchEnv<'_>,
        req: &NativeLaunchReq,
    ) -> Result<NativePlayerSessionInfo, String> {
        if !mpv_exe.is_file() {
            return Err("尚未安装「原生 GPU-Next 影院内核 (mpv)」，请先在扩展包中一键下载".into());
        }
        self.stop();

        let plan = resolve_native_launch_plan(env, req)?;

        let mut cmd = Command::new(mpv_exe);
        cmd.args(&plan.args);

        // Ensure Portable VapourSynth DLLs are visible to mpv when L4 ONNX or RIFE is active
        if let Some(vs_dir) = &plan.vs_env_dir {
            if vs_dir.is_dir() {
                let old_path = std::env::var("PATH").unwrap_or_default();
                cmd.env("PATH", format!("{};{}", vs_dir.to_string_lossy(), old_path));
                cmd.env("PYTHONHOME", vs_dir);
            }
        }

        cmd.arg(&req.stream_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let child = cmd
            .spawn()
            .map_err(|e| format!("启动原生 mpv GPU 引擎失败: {e}"))?;

        let info = NativePlayerSessionInfo {
            running: true,
            title: req.title.clone(),
            tier: plan.tier,
            super_res: req.super_res.clone(),
            effective_super_res: plan.effective_super_res,
            interp: req.interp.clone(),
            effective_interp: plan.effective_interp,
            rtx_hdr: req.rtx_hdr,
            active_shaders: plan.active_shaders,
            backend: plan.backend,
            warnings: plan.warnings,
        };

        if let Ok(mut g) = self.inner.lock() {
            *g = Some(RunningMpv {
                child,
                info: info.clone(),
            });
        }
        Ok(info)
    }

    pub fn send_command(&self, command: Value) -> Result<Value, String> {
        send_mpv_ipc_json(&json!({ "command": command }))
    }
}

fn send_mpv_ipc_json(payload: &Value) -> Result<Value, String> {
    #[cfg(target_os = "windows")]
    {
        use std::fs::OpenOptions;
        use std::io::{BufRead, BufReader, Write};
        let mut pipe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(PIPE_PATH)
            .map_err(|e| format!("连接 mpv IPC 通道失败: {e}"))?;
        let line = format!("{}\n", payload);
        pipe.write_all(line.as_bytes())
            .map_err(|e| format!("写入 mpv IPC 失败: {e}"))?;
        let mut reader = BufReader::new(pipe);
        let mut resp = String::new();
        let _ = reader.read_line(&mut resp);
        serde_json::from_str(&resp).or_else(|_| Ok(json!({ "raw": resp.trim() })))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = payload;
        Err("原生 mpv IPC 仅在 Windows 桌面端启用".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_req(sr: &str, interp: &str, rtx_hdr: bool) -> NativeLaunchReq {
        NativeLaunchReq {
            stream_url: "http://127.0.0.1:8789/test.m3u8".into(),
            title: "Test".into(),
            start_sec: 0.0,
            super_res: sr.into(),
            interp: interp.into(),
            rtx_hdr,
        }
    }

    fn temp_shaders_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("biro-mpv-plan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "cas.glsl",
            "ArtCNN_C4F16.glsl",
            "ArtCNN_C4F32.glsl",
            "Anime4K_Clamp_Highlights.glsl",
            "Anime4K_Restore_CNN_S.glsl",
            "Anime4K_Upscale_CNN_x2_S.glsl",
            "Anime4K_Restore_CNN_L.glsl",
            "Anime4K_Upscale_CNN_x2_L.glsl",
        ] {
            std::fs::write(dir.join(f), b"// shader").unwrap();
        }
        dir
    }

    #[test]
    fn resolves_l3_rtx_vsr_and_artcnn() {
        let shaders = temp_shaders_dir();
        let env = NativeLaunchEnv {
            shaders_dir: &shaders,
            rife_vpy: None,
            l4_span_vpy: None,
            l4_animejanai_vpy: None,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };

        let vsr = resolve_native_launch_plan(&env, &mk_req("rtx_vsr", "off", true)).unwrap();
        assert_eq!(vsr.tier, "L3");
        assert_eq!(vsr.effective_super_res, "rtx_vsr");
        assert!(vsr.args.iter().any(|a| a == "--vf=d3d11vpp=scaling-mode=nvidia:nvidia-true-hdr"));
        assert!(vsr.active_shaders.is_empty());

        let art = resolve_native_launch_plan(&env, &mk_req("art_cnn_c4_f32", "display_resample", false)).unwrap();
        assert_eq!(art.tier, "L3");
        assert_eq!(art.effective_super_res, "art_cnn_c4_f32");
        assert_eq!(art.active_shaders, vec!["ArtCNN_C4F32.glsl"]);
        assert!(art.args.iter().any(|a| a.starts_with("--glsl-shaders=")));
        assert_eq!(art.effective_interp, "display_resample");

        let _ = std::fs::remove_dir_all(&shaders);
    }

    #[test]
    fn resolves_l4_span_and_enforces_rife_vram_mutual_exclusion() {
        let shaders = temp_shaders_dir();
        let span_vpy = PathBuf::from(r"C:\Biro\enhancer-pack\scripts\sr_l4_span.vpy");
        let rife_vpy = PathBuf::from(r"C:\Biro\enhancer-pack\scripts\rife_60fps.vpy");

        // 6GB dGPU with L4 pack installed: L4 SPAN works, L4 + RIFE downgrades RIFE to display_resample
        let env_6gb = NativeLaunchEnv {
            shaders_dir: &shaders,
            rife_vpy: Some(&rife_vpy),
            l4_span_vpy: Some(&span_vpy),
            l4_animejanai_vpy: None,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };
        let plan_6gb = resolve_native_launch_plan(&env_6gb, &mk_req("span_onnx", "rife_60fps", false)).unwrap();
        assert_eq!(plan_6gb.tier, "L4");
        assert_eq!(plan_6gb.effective_super_res, "span_onnx");
        assert_eq!(plan_6gb.effective_interp, "display_resample");
        assert!(plan_6gb.args.iter().any(|a| a.contains("sr_l4_span.vpy")));
        assert!(!plan_6gb.args.iter().any(|a| a.contains("rife_60fps.vpy")));
        assert!(plan_6gb.warnings.iter().any(|w| w.contains("互斥")));

        // 12GB dGPU (>=10240 MB): L4 SPAN + RIFE allowed concurrently
        let env_12gb = NativeLaunchEnv {
            vram_mb: 12288,
            ..env_6gb
        };
        let plan_12gb = resolve_native_launch_plan(&env_12gb, &mk_req("span_onnx", "rife_60fps", false)).unwrap();
        assert_eq!(plan_12gb.tier, "L4");
        assert_eq!(plan_12gb.effective_super_res, "span_onnx");
        assert_eq!(plan_12gb.effective_interp, "rife_60fps");
        assert!(plan_12gb.args.iter().any(|a| a.contains("sr_l4_span.vpy")));
        assert!(plan_12gb.args.iter().any(|a| a.contains("rife_60fps.vpy")));
        assert!(plan_12gb.warnings.is_empty());

        let _ = std::fs::remove_dir_all(&shaders);
    }

    #[test]
    fn l4_gracefully_falls_back_to_l3_when_pack_missing_or_vram_too_low() {
        let shaders = temp_shaders_dir();
        let span_vpy = PathBuf::from(r"C:\Biro\enhancer-pack\scripts\sr_l4_span.vpy");

        // Pack missing on 6GB+ GPU -> smooth fallback to L3 ArtCNN / Anime4K L (zero error)
        let env_missing = NativeLaunchEnv {
            shaders_dir: &shaders,
            rife_vpy: None,
            l4_span_vpy: None,
            l4_animejanai_vpy: None,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };
        let fb_span = resolve_native_launch_plan(&env_missing, &mk_req("span_onnx", "off", false)).unwrap();
        assert_eq!(fb_span.tier, "L3");
        assert_eq!(fb_span.effective_super_res, "art_cnn_c4_f32");
        assert_eq!(fb_span.active_shaders, vec!["ArtCNN_C4F32.glsl"]);
        assert!(fb_span.warnings.iter().any(|w| w.contains("未安装 L4 超分扩展包")));

        let fb_anime = resolve_native_launch_plan(&env_missing, &mk_req("animejanai_onnx", "off", false)).unwrap();
        assert_eq!(fb_anime.tier, "L3");
        assert_eq!(fb_anime.effective_super_res, "anime4k_large");
        assert_eq!(fb_anime.active_shaders.len(), 3);

        // <6GB GPU even with L4 script present -> blocked & downgraded to L3
        let env_4gb = NativeLaunchEnv {
            shaders_dir: &shaders,
            rife_vpy: None,
            l4_span_vpy: Some(&span_vpy),
            l4_animejanai_vpy: None,
            vram_mb: 4096,
            is_discrete_gpu: true,
        };
        let blocked = resolve_native_launch_plan(&env_4gb, &mk_req("span_onnx", "off", false)).unwrap();
        assert_eq!(blocked.tier, "L3");
        assert_eq!(blocked.effective_super_res, "art_cnn_c4_f32");
        assert!(blocked.warnings.iter().any(|w| w.contains(">=6GB")));

        let _ = std::fs::remove_dir_all(&shaders);
    }
}
