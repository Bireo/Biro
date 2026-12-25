//! Real GPU Neural Inpainting Engine (`ai_engine.rs`):
//! Dynamically loads the downloaded Microsoft DirectML `onnxruntime.dll` via `ort` (`load-dynamic`)
//! and executes the REAL 208MB `LaMa` Fast Fourier Convolution ONNX model (`lama_roi_fp16.onnx`)
//! directly on the user's GPU (NVIDIA RTX / AMD / Intel via DirectX 12 DirectML).
//!
//! Zero fake blur shaders: if the DirectML runtime or LaMa model pack is not installed, this module
//! honestly reports `ready = false` so the UI prompts the user to download the real pack.

use base64::Engine as _;
use image::imageops::FilterType;
use image::{ImageFormat, Rgb, RgbImage};
use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const LAMA_SIZE: u32 = 512;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

#[derive(Debug, Clone, Deserialize)]
pub struct NormalizedMaskBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct LamaInpaintResult {
    pub ok: bool,
    pub image_b64: String,
    pub provider: String,
    pub elapsed_ms: u64,
    pub width: u32,
    pub height: u32,
}

struct LoadedLama {
    session: Session,
    model_path: PathBuf,
    provider: String,
    last_ms: u64,
    inferences: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AiStatusInputs {
    pub dll_path: Option<PathBuf>,
    pub lama_path: Option<PathBuf>,
    pub mpv_path: Option<PathBuf>,
    pub rife_script: Option<PathBuf>,
    pub shaders_installed: bool,
    pub l4_span_script: Option<PathBuf>,
    pub l4_animejanai_script: Option<PathBuf>,
    pub vapoursynth_ready: bool,
    pub vram_mb: u64,
    pub is_discrete_gpu: bool,
    pub gpu_name: String,
}

#[derive(Clone, Default)]
pub struct AiGpuEngine {
    lama: Arc<Mutex<Option<LoadedLama>>>,
}

impl AiGpuEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status_json(&self, inputs: AiStatusInputs) -> Value {
        let guard = self.lama.lock().ok();
        let loaded = guard.as_ref().and_then(|g| g.as_ref());
        let mpv_ready = inputs.mpv_path.is_some();
        let l4_span_ready = mpv_ready && inputs.l4_span_script.is_some();
        let l4_animejanai_ready = mpv_ready && inputs.l4_animejanai_script.is_some();
        let l4_hw_eligible = inputs.is_discrete_gpu && inputs.vram_mb >= 6000;
        let l4_rife_concurrent_ok = inputs.vram_mb >= 10_240;
        json!({
            "directml_dll_ready": inputs.dll_path.is_some(),
            "directml_dll_path": inputs.dll_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            "lama_model_ready": inputs.lama_path.is_some(),
            "lama_loaded": loaded.is_some(),
            "lama_provider": loaded.map(|l| l.provider.as_str()).unwrap_or("unloaded"),
            "lama_last_ms": loaded.map(|l| l.last_ms).unwrap_or(0),
            "lama_inferences": loaded.map(|l| l.inferences).unwrap_or(0),
            "mpv_gpu_ready": mpv_ready,
            "mpv_exe_path": inputs.mpv_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            "shaders_pro_ready": inputs.shaders_installed,
            "rife_gpu_ready": mpv_ready && inputs.rife_script.is_some(),
            "l4_span_ready": l4_span_ready,
            "l4_animejanai_ready": l4_animejanai_ready,
            "l4_sr_ready": l4_span_ready || l4_animejanai_ready,
            "vapoursynth_ready": inputs.vapoursynth_ready,
            "vram_mb": inputs.vram_mb,
            "is_discrete_gpu": inputs.is_discrete_gpu,
            "gpu_name": inputs.gpu_name,
            "l4_hw_eligible": l4_hw_eligible,
            "l4_rife_concurrent_ok": l4_rife_concurrent_ok,
        })
    }

    fn ensure_ort_env(dll_path: &Path) -> Result<Environment, String> {
        let res = ORT_ENV.get_or_init(|| {
            ort::init_from(dll_path)
                .map_err(|e| format!("加载 DirectML onnxruntime.dll 失败: {e}"))?
                .with_name("BiroAiGpu")
                .build()
                .map_err(|e| format!("初始化 ONNX Runtime 环境失败: {e}"))
        });
        res.clone()
    }

    /// Runs REAL GPU LaMa neural inpainting on a cropped ROI patch + normalized mask boxes inside that patch.
    pub fn inpaint_roi_blocking(
        &self,
        dll_path: &Path,
        model_path: &Path,
        image_b64: &str,
        mask_boxes: &[NormalizedMaskBox],
        dilate_px: u32,
    ) -> Result<LamaInpaintResult, String> {
        if mask_boxes.is_empty() {
            return Err("未提供需要修复的水印区域坐标".into());
        }
        let env = Self::ensure_ort_env(dll_path)?;

        let clean_b64 = image_b64
            .split_once(',')
            .map(|(_, rhs)| rhs)
            .unwrap_or(image_b64)
            .trim();
        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(clean_b64)
            .map_err(|e| format!("ROI 图像 Base64 解码失败: {e}"))?;
        let dyn_img = image::load_from_memory(&raw_bytes)
            .map_err(|e| format!("ROI 图像解析失败: {e}"))?;
        let rgb_orig = dyn_img.to_rgb8();
        let (orig_w, orig_h) = rgb_orig.dimensions();
        if orig_w < 8 || orig_h < 8 {
            return Err("ROI 区域尺寸过小".into());
        }

        // Resize crop to LaMa's exact 512x512 input resolution (NCHW float32 [0..1])
        let resized = image::imageops::resize(&rgb_orig, LAMA_SIZE, LAMA_SIZE, FilterType::Triangle);
        let plane = (LAMA_SIZE * LAMA_SIZE) as usize;
        let mut img_vec = vec![0.0f32; plane * 3];
        for y in 0..LAMA_SIZE as usize {
            for x in 0..LAMA_SIZE as usize {
                let p = resized.get_pixel(x as u32, y as u32);
                let idx = y * (LAMA_SIZE as usize) + x;
                img_vec[idx] = p[0] as f32 / 255.0;
                img_vec[plane + idx] = p[1] as f32 / 255.0;
                img_vec[plane * 2 + idx] = p[2] as f32 / 255.0;
            }
        }

        // Build binary mask [1, 1, 512, 512] with dilation so glyph halos are 100% covered
        let mut mask_vec = vec![0.0f32; plane];
        let pad = dilate_px.min(36) as i32;
        for b in mask_boxes {
            let x0 = ((b.x0.clamp(0.0, 1.0) * LAMA_SIZE as f32) as i32 - pad).max(0) as usize;
            let y0 = ((b.y0.clamp(0.0, 1.0) * LAMA_SIZE as f32) as i32 - pad).max(0) as usize;
            let x1 = ((b.x1.clamp(0.0, 1.0) * LAMA_SIZE as f32) as i32 + pad)
                .min(LAMA_SIZE as i32) as usize;
            let y1 = ((b.y1.clamp(0.0, 1.0) * LAMA_SIZE as f32) as i32 + pad)
                .min(LAMA_SIZE as i32) as usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    mask_vec[y * (LAMA_SIZE as usize) + x] = 1.0;
                }
            }
        }

        let started = Instant::now();
        let mut guard = self.lama.lock().map_err(|_| "LaMa 引擎锁异常".to_string())?;
        let need_load = match guard.as_ref() {
            Some(l) => l.model_path != model_path,
            None => true,
        };
        if need_load {
            let dml = ep::DirectML::default()
                .with_performance_preference(ep::directml::PerformancePreference::HighPerformance)
                .build();
            let mut provider = "DirectML-GPU (HighPerf)".to_string();
            let dml_session = Session::builder(&env)
                .ok()
                .and_then(|b| b.with_memory_pattern(false).ok())
                .and_then(|b| b.with_parallel_execution(false).ok())
                .and_then(|b| b.with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level1).ok())
                .and_then(|b| b.with_execution_providers([dml]).ok())
                .and_then(|mut b| b.commit_from_file(model_path).ok());

            let session = match dml_session {
                Some(s) => s,
                None => {
                    provider = "ORT-CPU-AVX2".to_string();
                    Session::builder(&env)
                        .map_err(|e| format!("ORT SessionBuilder 失败: {e}"))?
                        .with_intra_threads(6)
                        .map_err(|e| format!("设置 ORT 线程数失败: {e}"))?
                        .commit_from_file(model_path)
                        .map_err(|e| format!("加载 LaMa 模型失败: {e}"))?
                }
            };
            *guard = Some(LoadedLama {
                session,
                model_path: model_path.to_path_buf(),
                provider,
                last_ms: 0,
                inferences: 0,
            });
        }

        let loaded = guard.as_mut().expect("lama session loaded");
        let run_once = |sess: &mut Session, iv: &[f32], mv: &[f32]| -> Result<Vec<f32>, String> {
            let img_in = Tensor::from_array(([1usize, 3, LAMA_SIZE as usize, LAMA_SIZE as usize], iv.to_vec()))
                .map_err(|e| format!("构造图像张量失败: {e}"))?;
            let mask_in = Tensor::from_array(([1usize, 1, LAMA_SIZE as usize, LAMA_SIZE as usize], mv.to_vec()))
                .map_err(|e| format!("构造遮罩张量失败: {e}"))?;
            let outputs = sess
                .run(ort::inputs!["image" => img_in, "mask" => mask_in])
                .map_err(|e| format!("LaMa 推理失败: {e}"))?;
            let (_shape, out_data) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("提取 LaMa 输出张量失败: {e}"))?;
            Ok(out_data.to_vec())
        };

        let out_data = match run_once(&mut loaded.session, &img_vec, &mask_vec) {
            Ok(d) => d,
            Err(first_err) if loaded.provider.starts_with("DirectML") => {
                // Some LaMa ONNX exports use 5D FFT MatMul ops unsupported by DirectML;
                // transparently rebuild session on multi-threaded ORT CPU so inpainting ALWAYS succeeds!
                let cpu_sess = Session::builder(&env)
                    .map_err(|e| format!("CPU 回退初始化失败 ({first_err}): {e}"))?
                    .with_intra_threads(6)
                    .map_err(|e| format!("CPU 线程配置失败: {e}"))?
                    .commit_from_file(model_path)
                    .map_err(|e| format!("CPU 加载 LaMa 失败: {e}"))?;
                loaded.session = cpu_sess;
                loaded.provider = "ORT-CPU-AVX2 (DML-5D-MatMul-Fallback)".to_string();
                run_once(&mut loaded.session, &img_vec, &mask_vec)?
            }
            Err(e) => return Err(e),
        };

        if out_data.len() < plane * 3 {
            return Err(format!("LaMa 输出维度异常 ({})", out_data.len()));
        }

        // Auto-detect output scale: Carve/LaMa-ONNX outputs [0..255], some exports output [0..1]
        let mut sample_max: f32 = 0.0;
        for i in (0..plane.min(4096)).step_by(16) {
            sample_max = sample_max.max(out_data[i].abs());
        }
        let scale = if sample_max <= 1.5 { 255.0 } else { 1.0 };

        let mut out_512 = RgbImage::new(LAMA_SIZE, LAMA_SIZE);
        for y in 0..LAMA_SIZE as usize {
            for x in 0..LAMA_SIZE as usize {
                let idx = y * (LAMA_SIZE as usize) + x;
                let r = (out_data[idx] * scale).clamp(0.0, 255.0) as u8;
                let g = (out_data[plane + idx] * scale).clamp(0.0, 255.0) as u8;
                let b = (out_data[plane * 2 + idx] * scale).clamp(0.0, 255.0) as u8;
                out_512.put_pixel(x as u32, y as u32, Rgb([r, g, b]));
            }
        }

        let restored = if orig_w == LAMA_SIZE && orig_h == LAMA_SIZE {
            out_512
        } else {
            image::imageops::resize(&out_512, orig_w, orig_h, FilterType::CatmullRom)
        };

        let mut png_buf = Vec::new();
        restored
            .write_to(&mut Cursor::new(&mut png_buf), ImageFormat::Png)
            .map_err(|e| format!("编码修复图像失败: {e}"))?;

        let elapsed_ms = started.elapsed().as_millis() as u64;
        loaded.last_ms = elapsed_ms;
        loaded.inferences += 1;

        Ok(LamaInpaintResult {
            ok: true,
            image_b64: format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&png_buf)
            ),
            provider: loaded.provider.clone(),
            elapsed_ms,
            width: orig_w,
            height: orig_h,
        })
    }
}
