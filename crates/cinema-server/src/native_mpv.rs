//! Real Native GPU-Next Cinema Engine Controller (`native_mpv.rs`):
//! Launches the downloaded `mpv.exe` (`--vo=gpu-next` / `libplacebo` / Vulkan / D3D11VPP RTX VSR)
//! with tiered L1–L4 super-resolution (CAS / Anime4K S-M-L / ArtCNN C4F16-F32 / RTX VSR /
//! L4 SPAN x2 & 2x-AnimeJaNai ONNX DirectML) and real VapourSynth + VS-ORT DirectML `RIFE v4.25 Lite`
//! 60fps script, with strict VRAM mutual exclusion and zero-error fallback to L3.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

const PIPE_PATH: &str = r"\\.\pipe\biro-mpv-ipc";

static GLOBAL_NATIVE_MPV: OnceLock<Mutex<Option<NativeMpvController>>> = OnceLock::new();

pub fn register_global_controller(ctrl: NativeMpvController) {
    let slot = GLOBAL_NATIVE_MPV.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(ctrl);
    }
}

pub fn stop_global_native_mpv() -> bool {
    let Some(slot) = GLOBAL_NATIVE_MPV.get() else {
        return false;
    };
    let ctrl = slot.lock().ok().and_then(|g| g.clone());
    ctrl.map(|c| c.stop()).unwrap_or(false)
}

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
    /// `"auto" | "hw" | "sw" | "d3d11" | "vulkan"` — adaptive hardware decode, forced hardware decode, or forced multi-threaded CPU software decode.
    #[serde(default = "default_hwdec_mode")]
    pub hwdec_mode: String,
    /// Optional Win32 HWND (`--wid`) for embedded zero-jump single-window compositing.
    #[serde(default)]
    pub wid: Option<i64>,
    /// Initial playback speed (0.25..4.0).
    #[serde(default)]
    pub speed: Option<f64>,
    /// Initial volume (0..100).
    #[serde(default)]
    pub volume: Option<f64>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub deband: bool,
    /// `"none" | "cinema_vivid" | "anime_clear" | "film_dark" | "night_warm"`
    #[serde(default)]
    pub lut: String,
    /// Clean wide letterbox black bars via bundled `letterbox_purify.glsl`.
    #[serde(default)]
    pub clean_letterbox: bool,
    /// Optional split-screen compare hairline position (`0.05..0.95`).
    #[serde(default)]
    pub split_compare: Option<f64>,
    /// `"native" | "spatial_hrtf" | "night_dialogue_boost" | "spatial_night_combo"`
    #[serde(default)]
    pub audio_dsp: String,
    /// `"auto" | "tensorrt" | "directml"` — preferred VapourSynth ML inference backend.
    #[serde(default)]
    pub vs_backend: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NativeHotUpdateReq {
    #[serde(default)]
    pub super_res: Option<String>,
    #[serde(default)]
    pub interp: Option<String>,
    #[serde(default)]
    pub rtx_hdr: Option<bool>,
    #[serde(default)]
    pub hwdec_mode: Option<String>,
    #[serde(default)]
    pub deband: Option<bool>,
    #[serde(default)]
    pub lut: Option<String>,
    #[serde(default)]
    pub clean_letterbox: Option<bool>,
    #[serde(default)]
    pub split_compare: Option<Option<f64>>,
    #[serde(default)]
    pub audio_dsp: Option<String>,
    #[serde(default)]
    pub vs_backend: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    pub volume: Option<f64>,
    #[serde(default)]
    pub muted: Option<bool>,
}

fn default_sr() -> String {
    "art_cnn_c4_f32".to_string()
}

fn default_hwdec_mode() -> String {
    "auto".to_string()
}

/// Maps Biro color LUT preset names to `(contrast, saturation, gamma, brightness)` mpv eq values.
pub fn audio_dsp_af_filter(mode: &str) -> Option<&'static str> {
    match mode {
        "spatial_hrtf" => Some(
            "lavfi=[extrastereo=m=1.85,aecho=0.8:0.78:28|44:0.24|0.16,bass=g=4:f=95]",
        ),
        "night_dialogue_boost" => Some(
            "lavfi=[highpass=f=110,equalizer=f=2400:t=q:w=1.0:g=7.5,equalizer=f=3800:t=q:w=1.4:g=4.0,acompressor=threshold=-22dB:ratio=6:attack=8:release=180,volume=3dB]",
        ),
        "spatial_night_combo" => Some(
            "lavfi=[highpass=f=85,extrastereo=m=1.5,equalizer=f=2400:t=q:w=1.1:g=5.5,acompressor=threshold=-22dB:ratio=5:attack=8:release=180,volume=2dB]",
        ),
        _ => None,
    }
}

fn lut_eq_params(lut: &str) -> (i32, i32, i32, i32) {
    match lut {
        "cinema_vivid" => (8, 14, 4, 2),
        "anime_clear" => (6, 18, 2, 2),
        "film_dark" => (10, -8, -4, -3),
        "night_warm" => (-4, -10, -2, -4),
        _ => (0, 0, 0, 0),
    }
}

fn format_vapoursynth_vf(vpy: &Path) -> String {
    let escaped = vpy
        .to_string_lossy()
        .replace('\\', "/")
        .replace('"', "\\\"");
    format!("vapoursynth=file=\"{escaped}\"")
}

#[derive(Debug, Clone)]
pub struct NativeLaunchEnv<'a> {
    pub shaders_dir: &'a Path,
    pub vapoursynth_dir: Option<&'a Path>,
    pub rife_vpy: Option<&'a Path>,
    pub l4_span_vpy: Option<&'a Path>,
    pub l4_realesrgan_vpy: Option<&'a Path>,
    pub l4_animejanai_vpy: Option<&'a Path>,
    pub tensorrt_ready: bool,
    pub vram_mb: u64,
    pub is_discrete_gpu: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedNativeLaunchPlan {
    pub tier: String,
    pub effective_super_res: String,
    pub effective_interp: String,
    pub effective_hwdec: String,
    pub gpu_api: String,
    pub uses_vapoursynth: bool,
    pub embedded: bool,
    pub active_shaders: Vec<String>,
    pub shader_paths: Vec<PathBuf>,
    pub vf_entries: Vec<String>,
    pub backend: String,
    pub warnings: Vec<String>,
    pub args: Vec<String>,
    pub vs_env_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativePlayerSessionInfo {
    pub running: bool,
    pub embedded: bool,
    pub wid: Option<i64>,
    pub title: String,
    pub tier: String,
    pub super_res: String,
    pub effective_super_res: String,
    pub interp: String,
    pub effective_interp: String,
    pub hwdec_mode: String,
    pub effective_hwdec: String,
    pub gpu_api: String,
    pub uses_vapoursynth: bool,
    pub rtx_hdr: bool,
    pub deband: bool,
    pub lut: String,
    pub audio_dsp: String,
    pub active_shaders: Vec<String>,
    pub backend: String,
    pub vs_backend: String,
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

    let hwdec_req = match req.hwdec_mode.as_str() {
        "sw" | "software" | "no" | "mpv_sw" => "sw",
        "d3d11" | "d3d11va" | "mpv_d3d11" => "d3d11",
        "vulkan" | "hw" | "hardware" | "mpv_vulkan" | "mpv_hw" => "vulkan",
        _ => "auto",
    };

    let (tier, mut effective_super_res) = match req.super_res.as_str() {
        "off" | "" => ("off".to_string(), "off".to_string()),
        "fsr_easu" | "cas_light" => ("FSR".to_string(), "fsr_easu".to_string()),
        "anime4k_small" => ("L2".to_string(), "anime4k_small".to_string()),
        "anime4k_medium" => ("L3".to_string(), "anime4k_medium".to_string()),
        "anime4k_large" => ("L3".to_string(), "anime4k_large".to_string()),
        "art_cnn_c4_f16" | "dlss_detail" => ("L3".to_string(), "art_cnn_c4_f16".to_string()),
        "art_cnn_c4_f32" | "ultra_4k" => ("L3".to_string(), "art_cnn_c4_f32".to_string()),
        "rtx_vsr" => ("L3".to_string(), "rtx_vsr".to_string()),
        "span_onnx" | "real_esrgan_onnx" | "animejanai_onnx" | "anime_janai_onnx" => {
            let is_span = req.super_res == "span_onnx";
            let is_esrgan = req.super_res == "real_esrgan_onnx";
            let l3_fallback = if is_span || is_esrgan {
                "art_cnn_c4_f32"
            } else {
                "anime4k_large"
            };
            // DXGI reports ~5994 MB on real 6GB discrete GPUs (RTX 3060 Laptop, etc.)
            if !(env.is_discrete_gpu && env.vram_mb >= 5600) {
                warnings.push(
                    "当前显卡不满足 AI 旗舰 ONNX 超分要求（需 >=6GB 独立显卡），已平滑回落至影院超分"
                        .into(),
                );
                ("L3".to_string(), l3_fallback.to_string())
            } else if let Some(vpy) = if is_esrgan {
                env.l4_realesrgan_vpy.or(env.l4_span_vpy)
            } else if is_span {
                env.l4_span_vpy
            } else {
                env.l4_animejanai_vpy
            } {
                active_l4_vpy = Some(vpy);
                let eff_key = if is_esrgan && env.l4_realesrgan_vpy.is_some() {
                    "real_esrgan_onnx"
                } else if is_span || is_esrgan {
                    "span_onnx"
                } else {
                    "animejanai_onnx"
                };
                ("L4".to_string(), eff_key.to_string())
            } else {
                warnings.push(
                    "未安装 AI 旗舰超分扩展包或 VapourSynth 运行时，已平滑回落至影院超分".into(),
                );
                ("L3".to_string(), l3_fallback.to_string())
            }
        }
        _ => ("off".to_string(), "off".to_string()),
    };

    // Forced CPU software decode cannot feed zero-copy D3D11VPP RTX VSR surfaces; smoothly switch to ArtCNN C4F32.
    if hwdec_req == "sw" && effective_super_res == "rtx_vsr" {
        warnings.push("强制 CPU 软解模式下无法直通 RTX VSR，已自动切换为 ArtCNN C4F32 着色器超分".into());
        effective_super_res = "art_cnn_c4_f32".to_string();
    }

    // Collect GLSL shaders when not using RTX VSR or L4 ONNX VapourSynth
    let mut active_shaders: Vec<String> = Vec::new();
    let mut shader_paths: Vec<PathBuf> = Vec::new();
    if req.clean_letterbox {
        let lb = env.shaders_dir.join("letterbox_purify.glsl");
        if lb.is_file() {
            active_shaders.push("letterbox_purify.glsl".to_string());
            shader_paths.push(lb);
        }
    }
    if effective_super_res != "rtx_vsr" && active_l4_vpy.is_none() {
        let list: &[&str] = match effective_super_res.as_str() {
            "fsr_easu" | "cas_light" => &["FSR.glsl"],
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
    if req.split_compare.is_some() {
        let sp = env.shaders_dir.join("split_compare.glsl");
        if sp.is_file() {
            active_shaders.push("split_compare.glsl".to_string());
            shader_paths.push(sp);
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

    let embedded = req.wid.map(|w| w > 0).unwrap_or(false);
    let mut args = vec![
        "--vo=gpu-next".to_string(),
        format!("--input-ipc-server={PIPE_PATH}"),
        "--keep-open=yes".to_string(),
        "--cache=yes".to_string(),
        "--demuxer-max-bytes=180MiB".to_string(),
        "--demuxer-readahead-secs=30".to_string(),
    ];

    if embedded {
        let wid = req.wid.unwrap_or_default();
        args.push(format!("--wid={wid}"));
        args.push("--no-osc".to_string());
        args.push("--no-osd-bar".to_string());
        args.push("--osd-level=0".to_string());
        args.push("--no-input-default-bindings".to_string());
        args.push("--input-vo-keyboard=no".to_string());
        args.push("--input-cursor=no".to_string());
        args.push("--no-border".to_string());
        args.push("--media-controls=no".to_string());
        args.push("--background-color=#000000".to_string());
        args.push("--idle=yes".to_string());
    } else {
        args.push("--force-window=immediate".to_string());
        args.push("--osc=yes".to_string());
        args.push(format!(
            "--title=Biro 原生 GPU · {}",
            if req.title.trim().is_empty() {
                "正在播放"
            } else {
                req.title.trim()
            }
        ));
    }

    if req.start_sec > 2.0 {
        args.push(format!("--start={:.1}", req.start_sec));
    }
    if let Some(spd) = req.speed.filter(|v| v.is_finite()) {
        let clamped = spd.clamp(0.25, 4.0);
        if (clamped - 1.0).abs() > 0.005 {
            args.push(format!("--speed={clamped:.2}"));
        }
    }
    if let Some(vol) = req.volume.filter(|v| v.is_finite()) {
        args.push(format!("--volume={:.0}", vol.clamp(0.0, 100.0)));
    }
    if req.muted {
        args.push("--mute=yes".to_string());
    }
    if req.deband {
        args.push("--deband=yes".to_string());
    }
    let (c, s, g, b) = lut_eq_params(req.lut.as_str());
    if c != 0 {
        args.push(format!("--contrast={c}"));
    }
    if s != 0 {
        args.push(format!("--saturation={s}"));
    }
    if g != 0 {
        args.push(format!("--gamma={g}"));
    }
    if b != 0 {
        args.push(format!("--brightness={b}"));
    }
    if let Some(sp) = req.split_compare.filter(|v| v.is_finite()) {
        args.push(format!("--glsl-shader-opts=split_pos={:.3}", sp.clamp(0.05, 0.95)));
    }
    if let Some(af) = audio_dsp_af_filter(req.audio_dsp.as_str()) {
        args.push(format!("--af={af}"));
    }

    let uses_vapoursynth = active_l4_vpy.is_some() || active_rife_vpy.is_some();

    // On Windows, native D3D11 + DXGI Flip-Model + d3d11va avoids hybrid-GPU Vulkan init latency
    // and CUDA->Vulkan stride corruption on non-mod16 streams while keeping full libplacebo/GLSL shader support.
    // When VapourSynth (RIFE 60fps / L4 ONNX) is active, use d3d11va-copy so mpv passes hardware-decoded
    // YUV frames directly into VapourSynth DirectML without zero-copy D3D11 surface rejection.
    let wants_vulkan = hwdec_req == "vulkan" && effective_super_res != "rtx_vsr" && !req.rtx_hdr;
    let gpu_api: String;
    let effective_hwdec: String;
    let mut vf_entries: Vec<String> = Vec::new();
    if hwdec_req == "sw" {
        gpu_api = "d3d11".to_string();
        args.push("--gpu-api=d3d11".to_string());
        args.push("--hwdec=no".to_string());
        args.push("--vd-lavc-threads=0".to_string());
        effective_hwdec = "no (多线程 CPU 软解)".to_string();
    } else if wants_vulkan {
        gpu_api = "vulkan".to_string();
        args.push("--gpu-api=vulkan".to_string());
        args.push("--hwdec=d3d11va-copy".to_string());
        effective_hwdec = "d3d11va-copy (Vulkan 通用硬解)".to_string();
    } else {
        gpu_api = "d3d11".to_string();
        args.push("--gpu-api=d3d11".to_string());
        args.push("--d3d11-flip=yes".to_string());
        if uses_vapoursynth {
            args.push("--hwdec=d3d11va-copy".to_string());
            effective_hwdec = "d3d11va-copy (D3D11 + VapourSynth DirectML)".to_string();
        } else {
            args.push("--hwdec=d3d11va".to_string());
            effective_hwdec = "d3d11va (D3D11 零拷贝硬解)".to_string();
            let mut opts = Vec::new();
            if effective_super_res == "rtx_vsr" {
                opts.push("scaling-mode=nvidia");
                opts.push("scale=2");
            }
            if req.rtx_hdr {
                opts.push("nvidia-true-hdr");
            }
            if !opts.is_empty() {
                let d3d_vf = format!("d3d11vpp={}", opts.join(":"));
                args.push(format!("--vf={d3d_vf}"));
                vf_entries.push(d3d_vf);
            }
        }
    }

    // Always pre-mount VapourSynth env when vapoursynth_dir exists so live IPC vf hot-swap needs zero restarts
    let mut vs_env_dir: Option<PathBuf> = env
        .vapoursynth_dir
        .filter(|p| p.is_dir())
        .map(|p| p.to_path_buf());

    let backend = if let Some(vpy) = active_l4_vpy {
        let vf = format_vapoursynth_vf(vpy);
        args.push(format!("--vf-append={vf}"));
        vf_entries.push(vf);
        if vs_env_dir.is_none() {
            vs_env_dir = vpy
                .parent()
                .and_then(|p| p.parent())
                .map(|p| p.join("vapoursynth"));
        }
        if !shader_paths.is_empty() {
            let joined = shader_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(";");
            args.push(format!("--glsl-shaders={joined}"));
        }
        if req.rtx_hdr {
            "mpv gpu-next (D3D11 + L4 ONNX DirectML + RTX HDR)".to_string()
        } else if gpu_api == "d3d11" {
            "mpv gpu-next (D3D11 + L4 ONNX DirectML)".to_string()
        } else {
            "mpv gpu-next (Vulkan + L4 ONNX DirectML)".to_string()
        }
    } else if effective_super_res == "rtx_vsr" {
        if !shader_paths.is_empty() {
            let joined = shader_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(";");
            args.push(format!("--glsl-shaders={joined}"));
        }
        "mpv gpu-next (D3D11 + RTX VSR 2x/HDR)".to_string()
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
        } else if gpu_api == "d3d11" {
            "mpv gpu-next (D3D11 libplacebo)".to_string()
        } else {
            "mpv gpu-next (Vulkan libplacebo)".to_string()
        }
    };

    if let Some(vpy) = active_rife_vpy {
        let vf = format_vapoursynth_vf(vpy);
        args.push(format!("--vf-append={vf}"));
        vf_entries.push(vf);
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
        effective_hwdec,
        gpu_api,
        uses_vapoursynth,
        embedded,
        active_shaders,
        shader_paths,
        vf_entries,
        backend,
        warnings,
        args,
        vs_env_dir,
    })
}

struct RunningMpv {
    child: Child,
    info: NativePlayerSessionInfo,
    vs_env_mounted: bool,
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
        let _ = send_mpv_ipc_json(&json!({ "command": ["quit"] }));
        if let Some(mut run) = guard.take() {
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

        // Always mount Portable VapourSynth + VS-ORT + optional NVIDIA TensorRT (vstrt) DLLs
        // so live IPC vf hot-swapping into RIFE / Real-ESRGAN / SPAN / AnimeJaNai works with zero restarts.
        let mut vs_env_mounted = false;
        let requested_vs_backend = match req.vs_backend.trim().to_ascii_lowercase().as_str() {
            "tensorrt" | "trt" => "tensorrt",
            "directml" | "dml" => "directml",
            _ => "auto",
        };
        let effective_vs_backend = if requested_vs_backend == "directml" {
            "directml".to_string()
        } else if env.tensorrt_ready {
            "tensorrt".to_string()
        } else {
            "directml".to_string()
        };
        if let Some(vs_dir) = &plan.vs_env_dir {
            if vs_dir.is_dir() {
                let plugins_dir = vs_dir.join("vs-plugins");
                let vsort_dir = plugins_dir.join("vsort");
                let vstrt_dir = plugins_dir.join("vstrt");
                let old_path = std::env::var("PATH").unwrap_or_default();
                cmd.env(
                    "PATH",
                    format!(
                        "{};{};{};{};{}",
                        vs_dir.to_string_lossy(),
                        plugins_dir.to_string_lossy(),
                        vstrt_dir.to_string_lossy(),
                        vsort_dir.to_string_lossy(),
                        old_path
                    ),
                );
                cmd.env("PYTHONHOME", vs_dir);
                cmd.env("BIRO_VS_BACKEND", &effective_vs_backend);
                vs_env_mounted = true;
            }
        }

        cmd.arg(&req.stream_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("启动原生 mpv GPU 引擎失败: {e}"))?;

        let info = NativePlayerSessionInfo {
            running: true,
            embedded: plan.embedded,
            wid: if plan.embedded { req.wid } else { None },
            title: req.title.clone(),
            tier: plan.tier,
            super_res: req.super_res.clone(),
            effective_super_res: plan.effective_super_res,
            interp: req.interp.clone(),
            effective_interp: plan.effective_interp,
            hwdec_mode: req.hwdec_mode.clone(),
            effective_hwdec: plan.effective_hwdec,
            gpu_api: plan.gpu_api,
            uses_vapoursynth: plan.uses_vapoursynth,
            rtx_hdr: req.rtx_hdr,
            deband: req.deband,
            lut: req.lut.clone(),
            audio_dsp: req.audio_dsp.clone(),
            active_shaders: plan.active_shaders,
            backend: plan.backend,
            vs_backend: effective_vs_backend,
            warnings: plan.warnings,
        };

        if let Ok(mut g) = self.inner.lock() {
            *g = Some(RunningMpv {
                child,
                info: info.clone(),
                vs_env_mounted,
            });
        }
        Ok(info)
    }

    pub fn send_command(&self, command: Value) -> Result<Value, String> {
        send_mpv_ipc_json(&json!({ "command": command }))
    }

    /// Hot-updates GLSL shaders, `vf` chains (RTX VSR 2x, RTX True HDR, VapourSynth RIFE / L4 ONNX),
    /// deband, LUT eq, split-compare, speed, volume, or mute over IPC without restarting mpv.
    /// Returns `needs_relaunch: true` only when `gpu_api` or `hwdec_mode` changes (or if VapourSynth
    /// was installed after mpv launched without `PYTHONHOME`/`PATH` pre-mounted).
    pub fn hot_update(
        &self,
        env: &NativeLaunchEnv<'_>,
        upd: &NativeHotUpdateReq,
    ) -> Result<Value, String> {
        let (cur, vs_env_mounted) = {
            let mut guard = self.inner.lock().map_err(|_| "锁不可用".to_string())?;
            let Some(run) = guard.as_mut() else {
                return Ok(json!({ "applied": false, "running": false, "needs_relaunch": false }));
            };
            if let Ok(Some(_)) = run.child.try_wait() {
                *guard = None;
                return Ok(json!({ "applied": false, "running": false, "needs_relaunch": false }));
            }
            (run.info.clone(), run.vs_env_mounted)
        };

        let next_sr = upd.super_res.clone().unwrap_or_else(|| cur.super_res.clone());
        let next_interp = upd.interp.clone().unwrap_or_else(|| cur.interp.clone());
        let next_rtx_hdr = upd.rtx_hdr.unwrap_or(cur.rtx_hdr);
        let next_hwdec = upd.hwdec_mode.clone().unwrap_or_else(|| cur.hwdec_mode.clone());
        let next_deband = upd.deband.unwrap_or(cur.deband);
        let next_lut = upd.lut.clone().unwrap_or_else(|| cur.lut.clone());
        let next_lb = upd.clean_letterbox.unwrap_or(false);
        let next_split = upd.split_compare.flatten();
        let next_audio_dsp = upd.audio_dsp.clone().unwrap_or_else(|| cur.audio_dsp.clone());
        let next_vs_backend = upd.vs_backend.clone().unwrap_or_else(|| cur.vs_backend.clone());

        let probe_req = NativeLaunchReq {
            stream_url: String::new(),
            title: cur.title.clone(),
            start_sec: 0.0,
            super_res: next_sr.clone(),
            interp: next_interp.clone(),
            rtx_hdr: next_rtx_hdr,
            hwdec_mode: next_hwdec.clone(),
            wid: cur.wid,
            speed: upd.speed,
            volume: upd.volume,
            muted: upd.muted.unwrap_or(false),
            deband: next_deband,
            lut: next_lut.clone(),
            clean_letterbox: next_lb,
            split_compare: next_split,
            audio_dsp: next_audio_dsp.clone(),
            vs_backend: next_vs_backend.clone(),
        };
        let plan = resolve_native_launch_plan(env, &probe_req)?;

        let desired_eff_backend = if next_vs_backend.eq_ignore_ascii_case("directml") {
            "directml"
        } else if env.tensorrt_ready {
            "tensorrt"
        } else {
            "directml"
        };
        // Zero-restart live IPC switching across Off / FSR / Anime4K / ArtCNN / RTX VSR 2x / RTX HDR /
        // VapourSynth RIFE 60fps / Real-ESRGAN / SPAN / AnimeJaNai!
        // Only relaunch when gpu_api, hwdec_mode, or BIRO_VS_BACKEND (TensorRT <-> DirectML) changes.
        let structural_change = plan.gpu_api != cur.gpu_api
            || next_hwdec != cur.hwdec_mode
            || (plan.uses_vapoursynth && !vs_env_mounted)
            || (plan.uses_vapoursynth && desired_eff_backend != cur.vs_backend);
        if structural_change {
            return Ok(json!({
                "applied": false,
                "running": true,
                "needs_relaunch": true,
                "warnings": plan.warnings,
            }));
        }

        // Apply live `hwdec` + `vf` filter chain (empty, d3d11vpp RTX VSR 2x/HDR, and/or vapoursynth=file="...")
        // without restarting mpv.exe. Switch hwdec between d3d11va-copy (for VapourSynth) and d3d11va (for d3d11vpp).
        if upd.super_res.is_some() || upd.rtx_hdr.is_some() || upd.interp.is_some() {
            if plan.gpu_api == "d3d11" && next_hwdec != "sw" {
                let target_hwdec = if plan.uses_vapoursynth {
                    "d3d11va-copy"
                } else {
                    "d3d11va"
                };
                if !plan.uses_vapoursynth {
                    let _ = self.send_command(json!(["set_property", "vf", ""]));
                    let _ = self.send_command(json!(["set_property", "hwdec", target_hwdec]));
                } else {
                    let _ = self.send_command(json!(["set_property", "hwdec", target_hwdec]));
                }
            }
            let vf_str = plan.vf_entries.join(",");
            let vf_res = self.send_command(json!(["set_property", "vf", vf_str]));
            let vf_failed = vf_res
                .as_ref()
                .map(|v| v.get("error").and_then(|e| e.as_str()) != Some("success"))
                .unwrap_or(true);
            if vf_failed && !plan.vf_entries.is_empty() {
                return Ok(json!({
                    "applied": false,
                    "running": true,
                    "needs_relaunch": true,
                    "warnings": plan.warnings,
                }));
            }
        }

        // Apply live GLSL shader chain update if SR / letterbox / split changed
        if upd.super_res.is_some() || upd.clean_letterbox.is_some() || upd.split_compare.is_some() {
            let shader_list: Vec<String> = plan
                .shader_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let _ = self.send_command(json!(["set_property", "glsl-shaders", shader_list]));
        }
        if upd.audio_dsp.is_some() {
            let af_val = audio_dsp_af_filter(next_audio_dsp.as_str()).unwrap_or("");
            let _ = self.send_command(json!(["set_property", "af", af_val]));
        }
        if let Some(Some(sp)) = upd.split_compare {
            let _ = self.send_command(json!([
                "set_property",
                "glsl-shader-opts",
                format!("split_pos={:.3}", sp.clamp(0.05, 0.95))
            ]));
        }
        if let Some(db) = upd.deband {
            let _ = self.send_command(json!(["set_property", "deband", db]));
        }
        if upd.lut.is_some() {
            let (c, s, g, b) = lut_eq_params(next_lut.as_str());
            let _ = self.send_command(json!(["set_property", "contrast", c]));
            let _ = self.send_command(json!(["set_property", "saturation", s]));
            let _ = self.send_command(json!(["set_property", "gamma", g]));
            let _ = self.send_command(json!(["set_property", "brightness", b]));
        }
        if upd.interp.is_some() || plan.effective_interp != cur.effective_interp {
            let (sync_mode, interp_flag) = match plan.effective_interp.as_str() {
                "rife_60fps" => ("display-resample", false),
                "display_resample" => ("display-resample", true),
                _ => ("audio", false),
            };
            let _ = self.send_command(json!(["set_property", "video-sync", sync_mode]));
            let _ = self.send_command(json!(["set_property", "interpolation", interp_flag]));
        }
        if let Some(spd) = upd.speed.filter(|v| v.is_finite()) {
            let _ = self.send_command(json!(["set_property", "speed", spd.clamp(0.25, 4.0)]));
        }
        if let Some(vol) = upd.volume.filter(|v| v.is_finite()) {
            let _ = self.send_command(json!(["set_property", "volume", vol.clamp(0.0, 100.0)]));
        }
        if let Some(m) = upd.muted {
            let _ = self.send_command(json!(["set_property", "mute", m]));
        }

        let updated = if let Ok(mut guard) = self.inner.lock() {
            if let Some(run) = guard.as_mut() {
                run.info.tier = plan.tier;
                run.info.super_res = next_sr;
                run.info.effective_super_res = plan.effective_super_res;
                run.info.interp = next_interp;
                run.info.effective_interp = plan.effective_interp;
                run.info.uses_vapoursynth = plan.uses_vapoursynth;
                run.info.rtx_hdr = next_rtx_hdr;
                run.info.deband = next_deband;
                run.info.lut = next_lut;
                run.info.audio_dsp = next_audio_dsp;
                run.info.active_shaders = plan.active_shaders;
                run.info.backend = plan.backend;
                run.info.warnings = plan.warnings;
                Some(run.info.clone())
            } else {
                None
            }
        } else {
            None
        };

        Ok(json!({
            "applied": true,
            "running": true,
            "needs_relaunch": false,
            "session": updated,
        }))
    }

    /// Best-effort live playback & track state snapshot from mpv IPC.
    /// Never panics if mpv is starting up or IPC is temporarily busy.
    pub fn live_state(&self) -> Value {
        let session_info = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return json!({ "running": false }),
            };
            let Some(run) = guard.as_mut() else {
                return json!({ "running": false });
            };
            if let Ok(Some(_)) = run.child.try_wait() {
                *guard = None;
                return json!({ "running": false });
            }
            run.info.clone()
        };

        let props = query_mpv_properties(&[
            "time-pos",
            "duration",
            "pause",
            "speed",
            "volume",
            "mute",
            "eof-reached",
            "core-idle",
            "video-params/w",
            "video-params/h",
            "video-out-params/w",
            "video-out-params/h",
            "estimated-vf-fps",
            "hwdec-current",
            "vf",
            "glsl-shaders",
            "aid",
            "sid",
            "track-list",
        ]);

        let tracks = props
            .get("track-list")
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));

        json!({
            "running": true,
            "session": session_info,
            "time_pos": props.get("time-pos").cloned().unwrap_or(Value::Null),
            "duration": props.get("duration").cloned().unwrap_or(Value::Null),
            "paused": props.get("pause").cloned().unwrap_or(Value::Null),
            "speed": props.get("speed").cloned().unwrap_or(Value::Null),
            "volume": props.get("volume").cloned().unwrap_or(Value::Null),
            "muted": props.get("mute").cloned().unwrap_or(Value::Null),
            "eof": props.get("eof-reached").cloned().unwrap_or(Value::Null),
            "core_idle": props.get("core-idle").cloned().unwrap_or(Value::Null),
            "video_w": props.get("video-params/w").cloned().unwrap_or(Value::Null),
            "video_h": props.get("video-params/h").cloned().unwrap_or(Value::Null),
            "video_out_w": props.get("video-out-params/w").cloned().unwrap_or(Value::Null),
            "video_out_h": props.get("video-out-params/h").cloned().unwrap_or(Value::Null),
            "fps": props.get("estimated-vf-fps").cloned().unwrap_or(Value::Null),
            "hwdec_current": props.get("hwdec-current").cloned().unwrap_or(Value::Null),
            "active_vf": props.get("vf").cloned().unwrap_or(Value::Null),
            "active_shaders": props.get("glsl-shaders").cloned().unwrap_or(Value::Null),
            "aid": props.get("aid").cloned().unwrap_or(Value::Null),
            "sid": props.get("sid").cloned().unwrap_or(Value::Null),
            "tracks": tracks,
        })
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_mpv_property_response(line: &str, expected_req_id: u64) -> Option<Option<Value>> {
    let val: Value = serde_json::from_str(line).ok()?;
    if val.get("request_id").and_then(|v| v.as_u64()) != Some(expected_req_id) {
        return None;
    }
    if val.get("error").and_then(|v| v.as_str()) == Some("success") {
        Some(Some(val.get("data").cloned().unwrap_or(Value::Null)))
    } else {
        Some(None)
    }
}

fn query_mpv_properties(props: &[&str]) -> std::collections::HashMap<String, Value> {
    let mut out = std::collections::HashMap::new();
    #[cfg(target_os = "windows")]
    {
        use std::fs::OpenOptions;
        use std::io::{BufRead, BufReader, Write};
        let Ok(mut pipe) = OpenOptions::new().read(true).write(true).open(PIPE_PATH) else {
            return out;
        };
        let mut req_ids: Vec<(u64, &str)> = Vec::with_capacity(props.len());
        for (idx, prop) in props.iter().enumerate() {
            let req_id = (idx as u64) + 101;
            let payload = json!({
                "command": ["get_property", prop],
                "request_id": req_id,
            });
            let line = format!("{payload}\n");
            if pipe.write_all(line.as_bytes()).is_err() {
                return out;
            }
            req_ids.push((req_id, *prop));
        }
        let _ = pipe.flush();

        let mut reader = BufReader::new(pipe);
        let mut remaining = req_ids.len();
        // Bound reads so noisy unsolicited mpv events can never stall this call
        for _ in 0..(req_ids.len() * 6 + 12) {
            if remaining == 0 {
                break;
            }
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    for (req_id, prop) in &req_ids {
                        if let Some(maybe_val) = parse_mpv_property_response(&line, *req_id) {
                            if let Some(v) = maybe_val {
                                out.insert((*prop).to_string(), v);
                            }
                            remaining = remaining.saturating_sub(1);
                            break;
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = props;
    }
    out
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
            hwdec_mode: "auto".into(),
            wid: None,
            speed: None,
            volume: None,
            muted: false,
            deband: false,
            lut: String::new(),
            clean_letterbox: false,
            split_compare: None,
            audio_dsp: String::new(),
            vs_backend: "auto".into(),
        }
    }

    #[test]
    fn resolves_embedded_wid_mode_with_osd_disabled_and_lut_deband() {
        let shaders = temp_shaders_dir();
        let env = NativeLaunchEnv {
            shaders_dir: &shaders,
            vapoursynth_dir: None,
            rife_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            l4_animejanai_vpy: None,
            tensorrt_ready: false,
            vram_mb: 8192,
            is_discrete_gpu: true,
        };
        let mut req = mk_req("art_cnn_c4_f32", "off", false);
        req.wid = Some(0x123456);
        req.speed = Some(1.5);
        req.volume = Some(72.0);
        req.deband = true;
        req.lut = "cinema_vivid".into();

        let plan = resolve_native_launch_plan(&env, &req).unwrap();
        assert!(plan.embedded);
        assert!(plan.args.iter().any(|a| a == "--wid=1193046"));
        assert!(plan.args.iter().any(|a| a == "--no-osc"));
        assert!(plan.args.iter().any(|a| a == "--osd-level=0"));
        assert!(plan.args.iter().any(|a| a == "--no-input-default-bindings"));
        assert!(!plan.args.iter().any(|a| a == "--osc=yes"));
        assert!(plan.args.iter().any(|a| a == "--speed=1.50"));
        assert!(plan.args.iter().any(|a| a == "--volume=72"));
        assert!(plan.args.iter().any(|a| a == "--deband=yes"));
        assert!(plan.args.iter().any(|a| a == "--contrast=8"));
        assert!(plan.args.iter().any(|a| a == "--saturation=14"));

        let _ = std::fs::remove_dir_all(&shaders);
    }

    #[test]
    fn resolves_hwdec_modes_auto_hw_and_sw() {
        let shaders = temp_shaders_dir();
        let env = NativeLaunchEnv {
            shaders_dir: &shaders,
            vapoursynth_dir: None,
            rife_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            l4_animejanai_vpy: None,
            tensorrt_ready: false,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };

        let mut sw_req = mk_req("rtx_vsr", "off", false);
        sw_req.hwdec_mode = "sw".into();
        let sw_plan = resolve_native_launch_plan(&env, &sw_req).unwrap();
        assert!(sw_plan.args.iter().any(|a| a == "--hwdec=no"));
        assert!(sw_plan.args.iter().any(|a| a == "--vd-lavc-threads=0"));
        assert_eq!(sw_plan.effective_super_res, "art_cnn_c4_f32");
        assert!(sw_plan.effective_hwdec.contains("软解"));

        let mut hw_req = mk_req("art_cnn_c4_f32", "off", false);
        hw_req.hwdec_mode = "vulkan".into();
        let hw_plan = resolve_native_launch_plan(&env, &hw_req).unwrap();
        assert!(hw_plan.args.iter().any(|a| a == "--hwdec=d3d11va-copy"));
        assert!(hw_plan.args.iter().any(|a| a == "--gpu-api=vulkan"));
        assert!(hw_plan.effective_hwdec.contains("Vulkan"));

        let mut d3d_req = mk_req("art_cnn_c4_f32", "off", false);
        d3d_req.hwdec_mode = "d3d11".into();
        let d3d_plan = resolve_native_launch_plan(&env, &d3d_req).unwrap();
        assert!(d3d_plan.args.iter().any(|a| a == "--hwdec=d3d11va"));
        assert!(d3d_plan.args.iter().any(|a| a == "--gpu-api=d3d11"));
        assert!(d3d_plan.effective_hwdec.contains("D3D11"));

        let _ = std::fs::remove_dir_all(&shaders);
    }

    fn temp_shaders_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("biro-mpv-plan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "FSR.glsl",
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
            vapoursynth_dir: Some(&shaders),
            rife_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            l4_animejanai_vpy: None,
            tensorrt_ready: false,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };

        let vsr_only = resolve_native_launch_plan(&env, &mk_req("rtx_vsr", "off", false)).unwrap();
        assert_eq!(vsr_only.tier, "L3");
        assert!(vsr_only.args.iter().any(|a| a == "--vf=d3d11vpp=scaling-mode=nvidia:scale=2"));
        assert_eq!(vsr_only.vf_entries, vec!["d3d11vpp=scaling-mode=nvidia:scale=2"]);
        // Pre-mounts vapoursynth_dir even when VapourSynth filter is inactive
        assert_eq!(vsr_only.vs_env_dir.as_deref(), Some(shaders.as_path()));

        let vsr = resolve_native_launch_plan(&env, &mk_req("rtx_vsr", "off", true)).unwrap();
        assert_eq!(vsr.tier, "L3");
        assert_eq!(vsr.effective_super_res, "rtx_vsr");
        assert!(vsr.args.iter().any(|a| a == "--vf=d3d11vpp=scaling-mode=nvidia:scale=2:nvidia-true-hdr"));
        assert_eq!(
            vsr.vf_entries,
            vec!["d3d11vpp=scaling-mode=nvidia:scale=2:nvidia-true-hdr"]
        );
        assert!(vsr.active_shaders.is_empty());

        let fsr = resolve_native_launch_plan(&env, &mk_req("fsr_easu", "off", false)).unwrap();
        assert_eq!(fsr.tier, "FSR");
        assert_eq!(fsr.active_shaders, vec!["FSR.glsl"]);
        assert!(fsr.vf_entries.is_empty());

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
            vapoursynth_dir: None,
            rife_vpy: Some(&rife_vpy),
            l4_span_vpy: Some(&span_vpy),
            l4_realesrgan_vpy: None,
            l4_animejanai_vpy: None,
            tensorrt_ready: false,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };
        let plan_6gb = resolve_native_launch_plan(&env_6gb, &mk_req("span_onnx", "rife_60fps", false)).unwrap();
        assert_eq!(plan_6gb.tier, "L4");
        assert_eq!(plan_6gb.effective_super_res, "span_onnx");
        assert_eq!(plan_6gb.effective_interp, "display_resample");
        assert!(plan_6gb.args.iter().any(|a| a == r#"--vf-append=vapoursynth=file="C:/Biro/enhancer-pack/scripts/sr_l4_span.vpy""#));
        assert_eq!(
            plan_6gb.vf_entries,
            vec![r#"vapoursynth=file="C:/Biro/enhancer-pack/scripts/sr_l4_span.vpy""#]
        );
        assert!(!plan_6gb.args.iter().any(|a| a.contains("rife_60fps.vpy")));
        assert!(plan_6gb.warnings.iter().any(|w| w.contains("互斥")));

        // 12GB dGPU (>=10240 MB): L4 SPAN + RIFE allowed concurrently with escaped file="..." paths
        let env_12gb = NativeLaunchEnv {
            vram_mb: 12288,
            ..env_6gb
        };
        let plan_12gb = resolve_native_launch_plan(&env_12gb, &mk_req("span_onnx", "rife_60fps", false)).unwrap();
        assert_eq!(plan_12gb.tier, "L4");
        assert_eq!(plan_12gb.effective_super_res, "span_onnx");
        assert_eq!(plan_12gb.effective_interp, "rife_60fps");
        assert!(plan_12gb.args.iter().any(|a| a == r#"--vf-append=vapoursynth=file="C:/Biro/enhancer-pack/scripts/sr_l4_span.vpy""#));
        assert!(plan_12gb.args.iter().any(|a| a == r#"--vf-append=vapoursynth=file="C:/Biro/enhancer-pack/scripts/rife_60fps.vpy""#));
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
            vapoursynth_dir: None,
            rife_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            l4_animejanai_vpy: None,
            tensorrt_ready: false,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };
        let fb_span = resolve_native_launch_plan(&env_missing, &mk_req("span_onnx", "off", false)).unwrap();
        assert_eq!(fb_span.tier, "L3");
        assert_eq!(fb_span.effective_super_res, "art_cnn_c4_f32");
        assert_eq!(fb_span.active_shaders, vec!["ArtCNN_C4F32.glsl"]);
        assert!(fb_span.warnings.iter().any(|w| w.contains("未安装 AI 旗舰超分扩展包")));

        let fb_anime = resolve_native_launch_plan(&env_missing, &mk_req("animejanai_onnx", "off", false)).unwrap();
        assert_eq!(fb_anime.tier, "L3");
        assert_eq!(fb_anime.effective_super_res, "anime4k_large");
        assert_eq!(fb_anime.active_shaders.len(), 3);

        // <6GB GPU even with L4 script present -> blocked & downgraded to L3
        let env_4gb = NativeLaunchEnv {
            shaders_dir: &shaders,
            vapoursynth_dir: None,
            rife_vpy: None,
            l4_span_vpy: Some(&span_vpy),
            l4_realesrgan_vpy: None,
            l4_animejanai_vpy: None,
            tensorrt_ready: false,
            vram_mb: 4096,
            is_discrete_gpu: true,
        };
        let blocked = resolve_native_launch_plan(&env_4gb, &mk_req("span_onnx", "off", false)).unwrap();
        assert_eq!(blocked.tier, "L3");
        assert_eq!(blocked.effective_super_res, "art_cnn_c4_f32");
        assert!(blocked.warnings.iter().any(|w| w.contains(">=6GB")));

        let _ = std::fs::remove_dir_all(&shaders);
    }

    #[test]
    fn live_state_reports_not_running_and_parses_ipc_responses() {
        let ctrl = NativeMpvController::new();
        let st = ctrl.live_state();
        assert_eq!(st.get("running"), Some(&json!(false)));

        // Event lines with no matching request_id are ignored
        assert_eq!(
            parse_mpv_property_response(r#"{"event":"property-change","name":"pause"}"#, 101),
            None
        );
        // Successful property response returns Some(Some(data))
        assert_eq!(
            parse_mpv_property_response(
                r#"{"data":42.5,"request_id":101,"error":"success"}"#,
                101
            ),
            Some(Some(json!(42.5)))
        );
        // Unavailable property returns Some(None) so loop advances cleanly
        assert_eq!(
            parse_mpv_property_response(
                r#"{"request_id":102,"error":"property unavailable"}"#,
                102
            ),
            Some(None)
        );
    }
}
