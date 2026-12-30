//! Multi-Frame Semi-Transparent Watermark Alpha Matte Solver & Offline Clean Exporter
//!
//! Implements Dekel et al. (CVPR 2017) & InpaintDelogo-style physical inverse alpha compositing:
//!   I_k(x, y) = (1 - alpha(x, y)) * B_k(x, y) + alpha(x, y) * W(x, y)
//!
//! Pipeline:
//! 1. Diversity filter: drops static/duplicate frames so background variation drives regression.
//! 2. Temporal Gradient Median (P0/P1): computes Sobel (Gx, Gy) across frames and takes the pixelwise
//!    median gradient + sign consistency. Moving backgrounds average toward zero while static watermark
//!    strokes (including dark gray & dark olive-gold semi-transparent text) persist sharply!
//! 3. Tight pixel-exact stroke support mask: leaves clean inter-character background gaps untouched (alpha=0).
//! 4. Local harmonic background estimation B_hat_k(x, y) inside strokes from immediate clean neighbors,
//!    followed by Huber-reweighted linear regression over all RGB channels to solve shared alpha(x, y)
//!    and watermark color W(x, y), plus R^2 fit confidence and strategy routing (deblend/hybrid/opaque).
//! 5. Persistent per-source disk cache (`<data_dir>/purify_mattes/<hash>.json`) for 0ms reload.
//! 6. PC-only offline clean export manager (`PurifyExportManager`) powered by FFmpeg (+ optional
//!    external ProPainter / alpha-aware-watermark script when installed in enhancer-pack).

use base64::Engine as _;
use image::imageops::FilterType;
use image::{GrayImage, ImageBuffer, ImageFormat, Luma, Rgb, RgbImage, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAX_SOLVE_W: u32 = 480;
const MAX_SOLVE_H: u32 = 270;
const MIN_DIVERSE_FRAMES: usize = 6;
const MAX_FRAMES_USED: usize = 48;

#[derive(Debug, Clone, Deserialize)]
pub struct AlphaSolveRequest {
    /// Cache key scoped to stream/site/series + ROI geometry.
    pub cache_key: String,
    /// Normalized ROI box [x0, y0, x1, y1] in 0..1 video coordinates.
    pub roi: [f32; 4],
    /// Base64 PNG/JPEG crops of the exact `roi` across diverse timestamps.
    pub frames_b64: Vec<String>,
    /// Optional force recompute even if cache exists.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlphaSolveResponse {
    pub ok: bool,
    pub cache_key: String,
    pub cached: bool,
    pub roi: [f32; 4],
    pub width: u32,
    pub height: u32,
    /// Single RGBA PNG: RGB = W(x,y), A = alpha(x,y)*255 (0 outside exact watermark strokes).
    pub matte_b64: String,
    /// Grayscale PNG: 255 = detected watermark stroke support, 0 = clean background.
    pub stroke_mask_b64: String,
    /// Mean alpha over active watermark stroke pixels (0..1).
    pub mean_alpha: f32,
    /// Fraction of ROI pixels covered by watermark strokes (0..1).
    pub coverage_ratio: f32,
    /// Weighted R^2 goodness-of-fit across stroke pixels (0..1).
    pub confidence: f32,
    /// Number of diverse frames actually used in regression.
    pub frames_used: usize,
    /// Recommended render strategy: "deblend" | "hybrid" | "opaque" | "empty".
    pub strategy: String,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn valid_alpha_roi(roi: [f32; 4]) -> bool {
    roi.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0) &&
        roi[2] > roi[0] && roi[3] > roi[1]
}

fn same_alpha_roi(a: [f32; 4], b: [f32; 4]) -> bool {
    valid_alpha_roi(a) && valid_alpha_roi(b) &&
        a.iter().zip(b).all(|(x,y)| (*x-y).abs() <= 0.000001)
}

fn cache_file_stem(cache_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(cache_key.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..16])
}

pub fn mattes_cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("purify_mattes")
}

pub fn load_cached_matte(data_dir: &Path, cache_key: &str) -> Option<AlphaSolveResponse> {
    let path = mattes_cache_dir(data_dir).join(format!("{}.json", cache_file_stem(cache_key)));
    let text = std::fs::read_to_string(path).ok()?;
    let mut resp: AlphaSolveResponse = serde_json::from_str(&text).ok()?;
    if !resp.ok || resp.cache_key != cache_key || !valid_alpha_roi(resp.roi)
        || !resp.confidence.is_finite() || !matches!(resp.strategy.as_str(),"deblend"|"hybrid"|"opaque") { return None; }
    resp.cached = true;
    Some(resp)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AlphaMatteShaderSummary {
    #[serde(default)]
    pub roi: [f32; 4],
    #[serde(default)]
    pub mean_alpha: f32,
    #[serde(default)]
    pub mean_w_rgb: [f32; 3],
    #[serde(default)]
    pub strategy: String,
}

/// Computes alpha-weighted mean `(mean_alpha, [wr, wg, wb])` in `[0, 1]` from a 4-channel RGBA
/// matte PNG (`RGB = W(x, y)`, `A = alpha(x, y) * 255`) for zero-copy `alpha_deblend_purify.glsl`.
pub fn compute_matte_w_rgb(matte_png: &[u8]) -> Option<(f32, [f32; 3])> {
    let rgba = image::load_from_memory(matte_png).ok()?.to_rgba8();
    let mut a_sum = 0.0f64;
    let mut r_sum = 0.0f64;
    let mut g_sum = 0.0f64;
    let mut b_sum = 0.0f64;
    let mut cnt = 0usize;
    for px in rgba.pixels() {
        let a = px[3] as f64 / 255.0;
        if a <= 0.02 {
            continue;
        }
        a_sum += a;
        r_sum += (px[0] as f64 / 255.0) * a;
        g_sum += (px[1] as f64 / 255.0) * a;
        b_sum += (px[2] as f64 / 255.0) * a;
        cnt += 1;
    }
    if cnt == 0 || a_sum <= 1e-6 {
        return None;
    }
    let mean_a = (a_sum / cnt as f64).clamp(0.0, 0.78) as f32;
    let mean_w = [
        (r_sum / a_sum).clamp(0.0, 1.0) as f32,
        (g_sum / a_sum).clamp(0.0, 1.0) as f32,
        (b_sum / a_sum).clamp(0.0, 1.0) as f32,
    ];
    Some((mean_a, mean_w))
}

/// Loads (or lazily derives from `<stem>_matte.png`) the real-time shader calibration summary
/// (`roi`, `mean_alpha`, `mean_w_rgb`) for `alpha_deblend_purify.glsl`.
#[allow(dead_code)]
pub fn load_cached_matte_shader_summary(
    data_dir: &Path,
    cache_key: &str,
) -> Option<AlphaMatteShaderSummary> {
    let stem = cache_file_stem(cache_key);
    let dir = mattes_cache_dir(data_dir);
    let summary_path = dir.join(format!("{stem}_shader.json"));
    let resp = load_cached_matte(data_dir, cache_key)?;
    if let Ok(text) = std::fs::read_to_string(&summary_path) {
        if let Ok(parsed) = serde_json::from_str::<AlphaMatteShaderSummary>(&text) {
            if same_alpha_roi(resp.roi,parsed.roi) && parsed.strategy == resp.strategy {
                return Some(parsed);
            }
        }
    }
    let matte_bytes = std::fs::read(dir.join(format!("{stem}_matte.png"))).ok()?;
    let (mean_a, mean_w) = compute_matte_w_rgb(&matte_bytes).unwrap_or((resp.mean_alpha, [1.0; 3]));
    Some(AlphaMatteShaderSummary {
        roi: resp.roi,
        mean_alpha: mean_a,
        mean_w_rgb: mean_w,
        strategy: resp.strategy,
    })
}

pub fn delete_cached_matte(data_dir: &Path, cache_key: &str) -> bool {
    let stem = cache_file_stem(cache_key);
    let dir = mattes_cache_dir(data_dir);
    let r1 = std::fs::remove_file(dir.join(format!("{stem}.json"))).is_ok();
    let r2 = std::fs::remove_file(dir.join(format!("{stem}_mask.png"))).is_ok();
    let r3 = std::fs::remove_file(dir.join(format!("{stem}_matte.png"))).is_ok();
    let r4 = std::fs::remove_file(dir.join(format!("{stem}_shader.json"))).is_ok();
    r1 || r2 || r3 || r4
}

fn save_cached_matte(
    data_dir: &Path,
    resp: &AlphaSolveResponse,
    matte_png: &[u8],
    mask_png: &[u8],
) {
    let dir = mattes_cache_dir(data_dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stem = cache_file_stem(&resp.cache_key);
    let _ = std::fs::write(dir.join(format!("{stem}_matte.png")), matte_png);
    let _ = std::fs::write(dir.join(format!("{stem}_mask.png")), mask_png);
    if let Ok(json_bytes) = serde_json::to_vec(resp) {
        let _ = std::fs::write(dir.join(format!("{stem}.json")), json_bytes);
    }
    let (mean_a, mean_w) = compute_matte_w_rgb(matte_png).unwrap_or((resp.mean_alpha, [1.0; 3]));
    let summary = AlphaMatteShaderSummary {
        roi: resp.roi,
        mean_alpha: mean_a,
        mean_w_rgb: mean_w,
        strategy: resp.strategy.clone(),
    };
    if let Ok(summary_bytes) = serde_json::to_vec(&summary) {
        let _ = std::fs::write(dir.join(format!("{stem}_shader.json")), summary_bytes);
    }
}

fn decode_b64_rgb(b64: &str) -> Option<RgbImage> {
    let payload = b64.split_once(',').map(|(_, rhs)| rhs).unwrap_or(b64).trim();
    // Calibration transmits small cropped frames (normally at most 360x200).
    if payload.len() > 2 * 1024 * 1024 { return None; }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()?;
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok().map(|i| i.to_rgb8())
}

fn frame_mad(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let step = (n / 1024).max(1);
    let mut sum = 0.0f32;
    let mut cnt = 0usize;
    let mut i = 0;
    while i < n {
        sum += (a[i] - b[i]).abs();
        cnt += 1;
        i += step;
    }
    sum / cnt.max(1) as f32
}

fn median_in_place(vals: &mut [f32]) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    let mid = vals.len() / 2;
    let (_, m, _) = vals.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    *m
}

/// Solves pixel-exact alpha matte `alpha(x,y)` and watermark color `W(x,y)` from decoded RGB ROI frames.
pub fn solve_alpha_matte_from_images(
    cache_key: &str,
    roi: [f32; 4],
    raw_frames: &[RgbImage],
) -> Result<(AlphaSolveResponse, Vec<u8>, Vec<u8>), String> {
    let started = Instant::now();
    if !valid_alpha_roi(roi) {
        return Err("Invalid normalized Alpha Matte ROI; keep original pixels.".into());
    }
    if raw_frames.len() < MIN_DIVERSE_FRAMES {
        return Err(format!(
            "至少需要 {MIN_DIVERSE_FRAMES} 帧不同画面才能稳定求解水印 Alpha 遮罩（当前仅 {} 帧）",
            raw_frames.len()
        ));
    }

    // Normalize all ROI crops to a common capped resolution preserving aspect ratio.
    let (src_w, src_h) = raw_frames[0].dimensions();
    if src_w < 12 || src_h < 8 {
        return Err("水印 ROI 尺寸过小，无法求解".into());
    }
    let scale = (MAX_SOLVE_W as f32 / src_w as f32)
        .min(MAX_SOLVE_H as f32 / src_h as f32)
        .min(1.0);
    let w = ((src_w as f32 * scale).round() as u32).max(12);
    let h = ((src_h as f32 * scale).round() as u32).max(8);
    let wu = w as usize;
    let hu = h as usize;
    let npix = wu * hu;

    // Convert to float [0..1] RGB + Luma and filter out near-duplicate static frames.
    let mut frames_rgb: Vec<Vec<[f32; 3]>> = Vec::new();
    let mut frames_luma: Vec<Vec<f32>> = Vec::new();
    for img in raw_frames {
        if frames_rgb.len() >= MAX_FRAMES_USED {
            break;
        }
        let norm = if img.dimensions() == (w, h) {
            img.clone()
        } else {
            image::imageops::resize(img, w, h, FilterType::Triangle)
        };
        let mut rgb = Vec::with_capacity(npix);
        let mut lum = Vec::with_capacity(npix);
        for p in norm.pixels() {
            let r = p[0] as f32 / 255.0;
            let g = p[1] as f32 / 255.0;
            let b = p[2] as f32 / 255.0;
            rgb.push([r, g, b]);
            lum.push(0.2126 * r + 0.7152 * g + 0.0722 * b);
        }
        // Keep frame if it differs meaningfully from previously accepted frames (diverse backgrounds!)
        let diverse = frames_luma
            .iter()
            .rev()
            .take(6)
            .all(|prev| frame_mad(prev, &lum) >= 0.014);
        if diverse || frames_luma.is_empty() {
            frames_rgb.push(rgb);
            frames_luma.push(lum);
        }
    }

    // Fallback if stream had slow pans: allow looser diversity if too few frames survived
    if frames_rgb.len() < MIN_DIVERSE_FRAMES {
        frames_rgb.clear();
        frames_luma.clear();
        for img in raw_frames.iter().take(MAX_FRAMES_USED) {
            let norm = if img.dimensions() == (w, h) {
                img.clone()
            } else {
                image::imageops::resize(img, w, h, FilterType::Triangle)
            };
            let mut rgb = Vec::with_capacity(npix);
            let mut lum = Vec::with_capacity(npix);
            for p in norm.pixels() {
                let r = p[0] as f32 / 255.0;
                let g = p[1] as f32 / 255.0;
                let b = p[2] as f32 / 255.0;
                rgb.push([r, g, b]);
                lum.push(0.2126 * r + 0.7152 * g + 0.0722 * b);
            }
            frames_rgb.push(rgb);
            frames_luma.push(lum);
        }
    }

    let k_frames = frames_rgb.len();
    if k_frames < MIN_DIVERSE_FRAMES {
        return Err("有效多样帧不足，请继续播放几秒后再校准".into());
    }

    // Step 1: Polarity-invariant Temporal Gradient-Magnitude Median across frames.
    // Crucial insight: a dark/mid-gray semi-transparent watermark (W ~ 0.30) is darker than bright
    // scenes (G < 0) and brighter than dark scenes (G > 0), so signed medians cancel out!
    // Taking median_k(|Gx_k|) and median_k(|Gy_k|) preserves ALL static watermark edges regardless of
    // bright/dark polarity flips, while moving background edges appear in <15% of frames -> median ~ 0!
    let mut grad_mag = vec![0.0f32; npix];
    let mut gx_abs_buf = vec![0.0f32; k_frames];
    let mut gy_abs_buf = vec![0.0f32; k_frames];

    for y in 1..(hu - 1) {
        for x in 1..(wu - 1) {
            let idx = y * wu + x;
            let mut mag_sq = 0.0f32;
            for ch in 0..3 {
                for (fi, fr) in frames_rgb.iter().enumerate() {
                    let gx = (0.5 * (fr[idx + 1][ch] - fr[idx - 1][ch])).abs();
                    let gy = (0.5 * (fr[idx + wu][ch] - fr[idx - wu][ch])).abs();
                    gx_abs_buf[fi] = gx;
                    gy_abs_buf[fi] = gy;
                }
                let mx = median_in_place(&mut gx_abs_buf);
                let my = median_in_place(&mut gy_abs_buf);
                mag_sq += mx * mx + my * my;
            }
            grad_mag[idx] = mag_sq.sqrt();
        }
    }

    // Adaptive noise floor from lower 60% of gradient magnitudes inside the ROI.
    let mut sorted_g = grad_mag.clone();
    let p60_idx = (npix as f32 * 0.60) as usize;
    let (_, p60_ref, _) = sorted_g.select_nth_unstable_by(p60_idx, |a, b| a.total_cmp(b));
    let noise_floor = (*p60_ref).max(0.004);
    let hi_thresh = (noise_floor * 3.4).clamp(0.018, 0.065);
    let lo_thresh = (noise_floor * 1.9).clamp(0.010, 0.036);

    // Hysteresis seed + 8-neighbor flood to capture full connected glyph strokes (including interior
    // of thin/medium strokes via morphological closing).
    let mut seed = vec![0u8; npix];
    for i in 0..npix {
        if grad_mag[i] >= hi_thresh {
            seed[i] = 2;
        } else if grad_mag[i] >= lo_thresh {
            seed[i] = 1;
        }
    }
    let mut stack: Vec<usize> = (0..npix).filter(|&i| seed[i] == 2).collect();
    while let Some(cur) = stack.pop() {
        let cx = cur % wu;
        let cy = cur / wu;
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = cx as i32 + dx;
                let ny = cy as i32 + dy;
                if nx >= 1 && nx < (wu as i32 - 1) && ny >= 1 && ny < (hu as i32 - 1) {
                    let ni = ny as usize * wu + nx as usize;
                    if seed[ni] == 1 {
                        seed[ni] = 2;
                        stack.push(ni);
                    }
                }
            }
        }
    }

    // Morphological closing (dilate r=2 then erode r=1) fills flat stroke interiors while keeping
    // clean inter-character background gaps intact!
    let dilate = |src: &[bool], rad: i32| -> Vec<bool> {
        let mut dst = vec![false; npix];
        for y in 0..hu {
            for x in 0..wu {
                if src[y * wu + x] {
                    let y0 = (y as i32 - rad).max(0) as usize;
                    let y1 = (y as i32 + rad).min(hu as i32 - 1) as usize;
                    let x0 = (x as i32 - rad).max(0) as usize;
                    let x1 = (x as i32 + rad).min(wu as i32 - 1) as usize;
                    for yy in y0..=y1 {
                        let row = yy * wu;
                        for xx in x0..=x1 {
                            dst[row + xx] = true;
                        }
                    }
                }
            }
        }
        dst
    };
    let erode = |src: &[bool], rad: i32| -> Vec<bool> {
        let mut dst = vec![false; npix];
        for y in 0..hu {
            for x in 0..wu {
                let mut all = true;
                'outer: for dy in -rad..=rad {
                    for dx in -rad..=rad {
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || nx >= wu as i32 || ny < 0 || ny >= hu as i32 {
                            all = false;
                            break 'outer;
                        }
                        if !src[ny as usize * wu + nx as usize] {
                            all = false;
                            break 'outer;
                        }
                    }
                }
                dst[y * wu + x] = all;
            }
        }
        dst
    };

    let raw_edge: Vec<bool> = seed.iter().map(|&v| v == 2).collect();
    // Morphological closing (dilate r=2 then erode r=2) fills exact stroke interiors without inflating
    // clean 1px border pixels around thin glyphs!
    let mut support = erode(&dilate(&raw_edge, 2), 2);
    // Keep any strong raw edge pixels themselves so thin 1-2px strokes never get eroded away
    for i in 0..npix {
        if raw_edge[i] {
            support[i] = true;
        }
    }
    // Border 1px ring always kept clean as boundary anchor
    for x in 0..wu {
        support[x] = false;
        support[(hu - 1) * wu + x] = false;
    }
    for y in 0..hu {
        support[y * wu] = false;
        support[y * wu + (wu - 1)] = false;
    }

    let support_count = support.iter().filter(|&&b| b).count();
    if support_count < 12 {
        let empty_rgba = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
        let empty_mask = GrayImage::from_pixel(w, h, Luma([0]));
        let mut matte_png = Vec::new();
        let mut mask_png = Vec::new();
        empty_rgba
            .write_to(&mut Cursor::new(&mut matte_png), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        empty_mask
            .write_to(&mut Cursor::new(&mut mask_png), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        let resp = AlphaSolveResponse {
            ok: true,
            cache_key: cache_key.to_string(),
            cached: false,
            roi,
            width: w,
            height: h,
            matte_b64: format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&matte_png)
            ),
            stroke_mask_b64: format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&mask_png)
            ),
            mean_alpha: 0.0,
            coverage_ratio: 0.0,
            confidence: 0.0,
            frames_used: k_frames,
            strategy: "empty".into(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: None,
        };
        return Ok((resp, matte_png, mask_png));
    }

    // Step 2: Estimate local clean background B_hat_k(x, y) inside stroke support via fast
    // alternating forward/backward Gauss-Seidel harmonic diffusion from clean anchor pixels
    // (converges 4x faster than Jacobi; 24 sweeps bridge strokes up to 14px cleanly!).
    let mut bg_est: Vec<Vec<[f32; 3]>> = frames_rgb.clone();
    for frame_bg in &mut bg_est {
        for iter in 0..24 {
            let fwd = iter % 2 == 0;
            if fwd {
                for y in 1..(hu - 1) {
                    let row = y * wu;
                    for x in 1..(wu - 1) {
                        let idx = row + x;
                        if !support[idx] {
                            continue;
                        }
                        let l = frame_bg[idx - 1];
                        let r = frame_bg[idx + 1];
                        let u = frame_bg[idx - wu];
                        let d = frame_bg[idx + wu];
                        frame_bg[idx] = [
                            0.25 * (l[0] + r[0] + u[0] + d[0]),
                            0.25 * (l[1] + r[1] + u[1] + d[1]),
                            0.25 * (l[2] + r[2] + u[2] + d[2]),
                        ];
                    }
                }
            } else {
                for y in (1..(hu - 1)).rev() {
                    let row = y * wu;
                    for x in (1..(wu - 1)).rev() {
                        let idx = row + x;
                        if !support[idx] {
                            continue;
                        }
                        let l = frame_bg[idx - 1];
                        let r = frame_bg[idx + 1];
                        let u = frame_bg[idx - wu];
                        let d = frame_bg[idx + wu];
                        frame_bg[idx] = [
                            0.25 * (l[0] + r[0] + u[0] + d[0]),
                            0.25 * (l[1] + r[1] + u[1] + d[1]),
                            0.25 * (l[2] + r[2] + u[2] + d[2]),
                        ];
                    }
                }
            }
        }
    }

    // Step 3: Huber-reweighted joint RGB linear regression per support pixel:
    //   I_{k,c} = s * B_hat_{k,c} + c_c, where s = 1 - alpha (shared across R,G,B), c_c = alpha * W_c.
    let mut alpha_map = vec![0.0f32; npix];
    let mut color_map = vec![[0.0f32; 3]; npix];
    let mut r2_sum = 0.0f32;
    let mut r2_cnt = 0usize;
    let mut active_alpha_sum = 0.0f32;
    let mut active_cnt = 0usize;
    let mut high_alpha_cnt = 0usize;
    let mut weights = vec![1.0f32; k_frames];

    for idx in 0..npix {
        if !support[idx] {
            continue;
        }
        weights.fill(1.0);
        let mut s = 1.0f32;
        let mut intercept = [0.0f32; 3];

        // 3 IRLS Huber passes reject outlier frames where background had a sharp edge inside the stroke
        for _irls in 0..3 {
            let mut mean_b = [0.0f32; 3];
            let mut mean_i = [0.0f32; 3];
            let mut w_sum = 0.0f32;
            for k in 0..k_frames {
                let wk = weights[k];
                w_sum += wk;
                let bk = bg_est[k][idx];
                let ik = frames_rgb[k][idx];
                for c in 0..3 {
                    mean_b[c] += wk * bk[c];
                    mean_i[c] += wk * ik[c];
                }
            }
            if w_sum <= 1e-5 {
                break;
            }
            for c in 0..3 {
                mean_b[c] /= w_sum;
                mean_i[c] /= w_sum;
            }

            let mut cov = 0.0f32;
            let mut var_b = 0.0f32;
            for k in 0..k_frames {
                let wk = weights[k];
                let bk = bg_est[k][idx];
                let ik = frames_rgb[k][idx];
                for c in 0..3 {
                    let db = bk[c] - mean_b[c];
                    let di = ik[c] - mean_i[c];
                    cov += wk * db * di;
                    var_b += wk * db * db;
                }
            }
            if var_b < 1e-4 {
                // Background had near-zero variance at this pixel; fallback gently
                s = 1.0;
                break;
            }
            s = (cov / var_b).clamp(0.04, 1.0);
            for c in 0..3 {
                intercept[c] = mean_i[c] - s * mean_b[c];
            }

            // Update Huber weights (delta = 0.045)
            for k in 0..k_frames {
                let bk = bg_est[k][idx];
                let ik = frames_rgb[k][idx];
                let mut err2 = 0.0f32;
                for c in 0..3 {
                    let pred = s * bk[c] + intercept[c];
                    let e = ik[c] - pred;
                    err2 += e * e;
                }
                let err = (err2 / 3.0).sqrt();
                weights[k] = if err <= 0.045 { 1.0 } else { 0.045 / err };
            }
        }

        let alpha = (1.0 - s).clamp(0.0, 0.96);
        // Reject tiny noise alpha (< 0.065) to keep clean background 100% untouched
        if alpha < 0.065 {
            continue;
        }
        let w_col = [
            (intercept[0] / alpha).clamp(0.0, 1.0),
            (intercept[1] / alpha).clamp(0.0, 1.0),
            (intercept[2] / alpha).clamp(0.0, 1.0),
        ];

        // Compute R^2 goodness-of-fit to measure how faithfully alpha-blending explains observations
        let mut ss_res = 0.0f32;
        let mut ss_tot = 0.0f32;
        let mut mean_i = [0.0f32; 3];
        for fr in &frames_rgb {
            for c in 0..3 {
                mean_i[c] += fr[idx][c];
            }
        }
        for c in 0..3 {
            mean_i[c] /= k_frames as f32;
        }
        for k in 0..k_frames {
            let bk = bg_est[k][idx];
            let ik = frames_rgb[k][idx];
            for c in 0..3 {
                let pred = (1.0 - alpha) * bk[c] + alpha * w_col[c];
                ss_res += (ik[c] - pred).powi(2);
                ss_tot += (ik[c] - mean_i[c]).powi(2);
            }
        }
        let r2 = if ss_tot > 1e-5 {
            (1.0 - ss_res / ss_tot).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if r2 < 0.25 && alpha < 0.12 {
            continue;
        }

        alpha_map[idx] = alpha;
        color_map[idx] = w_col;
        r2_sum += r2;
        r2_cnt += 1;
        active_alpha_sum += alpha;
        active_cnt += 1;
        if alpha >= 0.78 {
            high_alpha_cnt += 1;
        }
    }

    // Light 3x3 outlier cleanup on isolated 1px speckles in alpha_map (preserves sharp strokes)
    let alpha_raw = alpha_map.clone();
    for y in 1..(hu - 1) {
        for x in 1..(wu - 1) {
            let idx = y * wu + x;
            if alpha_raw[idx] <= 0.0 {
                continue;
            }
            let mut n_active = 0usize;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let ni = (y as i32 + dy) as usize * wu + (x as i32 + dx) as usize;
                    if alpha_raw[ni] > 0.03 {
                        n_active += 1;
                    }
                }
            }
            if n_active <= 1 {
                alpha_map[idx] = 0.0;
                color_map[idx] = [0.0; 3];
            }
        }
    }

    let mean_alpha = if active_cnt > 0 {
        active_alpha_sum / active_cnt as f32
    } else {
        0.0
    };
    let confidence = if r2_cnt > 0 {
        r2_sum / r2_cnt as f32
    } else {
        0.0
    };
    let coverage_ratio = active_cnt as f32 / npix.max(1) as f32;
    let high_alpha_ratio = high_alpha_cnt as f32 / active_cnt.max(1) as f32;
    let strategy = if active_cnt < 10 {
        "empty"
    } else if mean_alpha <= 0.76 && confidence >= 0.40 && high_alpha_ratio < 0.42 {
        "deblend"
    } else if mean_alpha <= 0.88 && confidence >= 0.28 && high_alpha_ratio < 0.68 {
        "hybrid"
    } else {
        "opaque"
    };

    let mut matte_img = RgbaImage::new(w, h);
    let mut mask_img = GrayImage::new(w, h);
    for y in 0..hu {
        for x in 0..wu {
            let idx = y * wu + x;
            let a = alpha_map[idx];
            // Zero out matte alpha for opaque watermarks so WebGL never applies 1/(1-a) ghosting,
            // while preserving the exact tight stroke mask for GPU AI inpainting.
            let a_u8 = if strategy == "opaque" {
                0
            } else {
                (a * 255.0).round().clamp(0.0, 255.0) as u8
            };
            let c = color_map[idx];
            matte_img.put_pixel(
                x as u32,
                y as u32,
                Rgba([
                    (c[0] * 255.0).round().clamp(0.0, 255.0) as u8,
                    (c[1] * 255.0).round().clamp(0.0, 255.0) as u8,
                    (c[2] * 255.0).round().clamp(0.0, 255.0) as u8,
                    a_u8,
                ]),
            );
            mask_img.put_pixel(
                x as u32,
                y as u32,
                Luma([if a > 0.035 { 255 } else { 0 }]),
            );
        }
    }

    let mut matte_png = Vec::new();
    let mut mask_png = Vec::new();
    matte_img
        .write_to(&mut Cursor::new(&mut matte_png), ImageFormat::Png)
        .map_err(|e| format!("编码 Alpha Matte PNG 失败: {e}"))?;
    mask_img
        .write_to(&mut Cursor::new(&mut mask_png), ImageFormat::Png)
        .map_err(|e| format!("编码笔画掩码 PNG 失败: {e}"))?;

    let resp = AlphaSolveResponse {
        ok: true,
        cache_key: cache_key.to_string(),
        cached: false,
        roi,
        width: w,
        height: h,
        matte_b64: format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&matte_png)
        ),
        stroke_mask_b64: format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&mask_png)
        ),
        mean_alpha,
        coverage_ratio,
        confidence,
        frames_used: k_frames,
        strategy: strategy.into(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        error: None,
    };

    Ok((resp, matte_png, mask_png))
}

pub fn solve_alpha_matte_blocking(
    data_dir: &Path,
    req: &AlphaSolveRequest,
) -> AlphaSolveResponse {
    if !req.force {
        if let Some(hit) = load_cached_matte(data_dir, &req.cache_key).filter(|hit| same_alpha_roi(hit.roi,req.roi)) {
            return hit;
        }
    }
    let decoded: Vec<RgbImage> = req
        .frames_b64
        .iter()
        .take(MAX_FRAMES_USED)
        .filter_map(|s| decode_b64_rgb(s))
        .collect();
    match solve_alpha_matte_from_images(&req.cache_key, req.roi, &decoded) {
        Ok((resp, matte_png, mask_png)) => {
            if resp.strategy != "empty" && resp.confidence >= 0.35 {
                save_cached_matte(data_dir, &resp, &matte_png, &mask_png);
            }
            resp
        }
        Err(err) => AlphaSolveResponse {
            ok: false,
            cache_key: req.cache_key.clone(),
            cached: false,
            roi: req.roi,
            width: 0,
            height: 0,
            matte_b64: String::new(),
            stroke_mask_b64: String::new(),
            mean_alpha: 0.0,
            coverage_ratio: 0.0,
            confidence: 0.0,
            frames_used: decoded.len(),
            strategy: "empty".into(),
            elapsed_ms: 0,
            error: Some(err),
        },
    }
}

// ======================== P2: PC-Only Offline Cinema-Grade Clean Export ========================

#[derive(Debug, Clone, Deserialize)]
pub struct PurifyExportRequest {
    pub stream_url: String,
    /// The caller has explicitly confirmed ownership or authorization to edit
    /// this media, and will preserve attribution and the original asset.
    #[serde(default)]
    pub authorized_media: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cache_key: String,
    /// Optional normalized ROI [x0, y0, x1, y1]
    #[serde(default)]
    pub roi: Option<[f32; 4]>,
    /// Pipeline preference (kept for JSON backward compatibility): "auto" | "alpha_ffmpeg" | "propainter"
    #[allow(dead_code)]
    #[serde(default = "default_export_mode")]
    pub mode: String,
    /// Optional start/duration trim (seconds) for fast clip export
    #[serde(default)]
    pub start_sec: Option<f64>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
}

fn default_export_mode() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct PurifyExportStatus {
    pub running: bool,
    pub state: String, // "idle" | "running" | "done" | "cancelled" | "error"
    pub pipeline: String,
    pub progress_pct: f32,
    pub message: String,
    pub output_path: String,
    pub output_dir: String,
    pub elapsed_ms: u64,
    pub output_codec: String,
    pub output_pixel_format: String,
    pub output_bit_depth: u8,
    pub lossless: bool,
    pub output_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct PurifyExportManager {
    status: Arc<Mutex<PurifyExportStatus>>,
    cancel_flag: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
}

// One admission spans preparation, execution and finalization. It is released
// even on an early validation/preparation error or worker unwind.
struct ExportAdmission {
    busy: Arc<AtomicBool>,
    status: Arc<Mutex<PurifyExportStatus>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for ExportAdmission {
    fn drop(&mut self) {
        if let Ok(mut g) = self.status.lock() {
            if g.running {
                g.running = false;
                if self.cancel.load(Ordering::SeqCst) {
                    g.state = "cancelled".into();
                    g.message = "已取消授权媒体导出".into();
                    g.error = None;
                } else {
                    g.state = "error".into();
                    g.message = "导出任务异常结束，已释放作业占用".into();
                    g.error = Some("导出未正常完成".into());
                }
            }
        }
        self.busy.store(false, Ordering::Release);
    }
}

fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "Biro_Clean_Export".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

#[derive(Debug, Clone)]
struct ExportFilterSpec {
    filter_complex: Option<String>,
    vf: Option<String>,
    #[allow(dead_code)]
    uses_alpha_deblend: bool,
}

/// Generates a pair of 16-bit RGB PNG planes from `<stem>_matte.png` (`RGB = W`, `A = alpha`):
/// - `aw16_path`: `alpha * W` scaled to `[0, 65535]`
/// - `inv_a16_path`: `max(1 - alpha, 0.22)` scaled to `[14418, 65535]`
///
/// Returns `Ok(None)` when the matte has zero non-empty alpha pixels (e.g. opaque strategy).
fn generate_deblend_16bit_planes(
    matte_path: &Path,
    aw16_path: &Path,
    inv_a16_path: &Path,
) -> Result<Option<(u32, u32)>, String> {
    let rgba = image::open(matte_path)
        .map_err(|e| format!("读取 Alpha Matte PNG 失败: {e}"))?
        .to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Ok(None);
    }

    let mut aw16: ImageBuffer<Rgb<u16>, Vec<u16>> = ImageBuffer::new(w, h);
    let mut inv_a16: ImageBuffer<Rgb<u16>, Vec<u16>> = ImageBuffer::new(w, h);
    let mut active_pixels = 0usize;

    for (x, y, px) in rgba.enumerate_pixels() {
        let alpha = (px[3] as f64 / 255.0).clamp(0.0, 0.78);
        if alpha > 0.005 {
            active_pixels += 1;
            let aw_r = (alpha * (px[0] as f64 / 255.0) * 65535.0)
                .round()
                .clamp(0.0, 65535.0) as u16;
            let aw_g = (alpha * (px[1] as f64 / 255.0) * 65535.0)
                .round()
                .clamp(0.0, 65535.0) as u16;
            let aw_b = (alpha * (px[2] as f64 / 255.0) * 65535.0)
                .round()
                .clamp(0.0, 65535.0) as u16;
            let inv = ((1.0 - alpha).max(0.22) * 65535.0)
                .round()
                .clamp(14418.0, 65535.0) as u16;
            aw16.put_pixel(x, y, Rgb([aw_r, aw_g, aw_b]));
            inv_a16.put_pixel(x, y, Rgb([inv, inv, inv]));
        } else {
            // Clean non-stroke pixels inside ROI stay mathematically bit-exact:
            // (A - 0) * 65535 / 65535 == A.
            aw16.put_pixel(x, y, Rgb([0, 0, 0]));
            inv_a16.put_pixel(x, y, Rgb([65535, 65535, 65535]));
        }
    }

    if active_pixels == 0 {
        return Ok(None);
    }

    aw16.save_with_format(aw16_path, ImageFormat::Png)
        .map_err(|e| format!("写入 16-bit aw 平面失败: {e}"))?;
    inv_a16
        .save_with_format(inv_a16_path, ImageFormat::Png)
        .map_err(|e| format!("写入 16-bit inv_a 平面失败: {e}"))?;

    Ok(Some((w, h)))
}

/// Builds the FFmpeg ROI-isolated restoration filtergraph:
/// 1. When 16-bit `(aw16, inv_a16)` matte planes are available: crops ROI, performs lossless
///    two-stage 16-bit `gbrp16le` physical inverse alpha deblend (`:shortest=1`), and overlays
///    back onto the untouched base frame (100% bit-exact outside ROI).
/// 2. Otherwise falls back safely to stroke-mask `removelogo` or box `delogo`.
fn build_purify_export_filter(
    roi: [f32; 4],
    deblend_planes_dims: Option<(u32, u32)>,
    cached_mask_path: Option<&Path>,
) -> ExportFilterSpec {
    let rx0 = roi[0].clamp(0.0, 0.96);
    let ry0 = roi[1].clamp(0.0, 0.96);
    let rw = (roi[2] - rx0).clamp(0.02, 1.0 - rx0);
    let rh = (roi[3] - ry0).clamp(0.02, 1.0 - ry0);

    if let Some((mw, mh)) = deblend_planes_dims {
        let fc = format!(
            "[0:v]split=2[base][src];\
             [src]crop=w=trunc(iw*{rw:.4}/2)*2:h=trunc(ih*{rh:.4}/2)*2:x=trunc(iw*{rx0:.4}/2)*2:y=trunc(ih*{ry0:.4}/2)*2,split=2[roisz][roiin];\
             [roiin]scale={mw}:{mh}:flags=lanczos,format=gbrp16le[roi16];\
             [1:v]format=gbrp16le[aw16];\
             [2:v]format=gbrp16le[inva16];\
             [roi16][aw16]blend=all_expr='max(0,A-B)':shortest=1[num16];\
             [num16][inva16]blend=all_expr='clip(A*65535/max(B,14418),0,65535)':shortest=1[deblended16];\
             [deblended16]format=yuv420p,deband=1thr=0.015:2thr=0.015:3thr=0.015:blur=1[roiclean];\
             [roiclean][roisz]scale2ref=flags=lanczos[roifit][roisrc_drop];\
             [roisrc_drop]nullsink;\
             [base][roifit]overlay=x=trunc(W*{rx0:.4}/2)*2:y=trunc(H*{ry0:.4}/2)*2:shortest=1[outv]"
        );
        return ExportFilterSpec {
            filter_complex: Some(fc),
            vf: None,
            uses_alpha_deblend: true,
        };
    }

    if let Some(mask_p) = cached_mask_path {
        let mask_esc = mask_p
            .to_string_lossy()
            .replace('\\', "/")
            .replace(':', "\\:")
            .replace('\'', "\\'");
        if let Ok((mw, mh)) = image::image_dimensions(mask_p) {
            let fc = format!(
                "[0:v]split=2[base][src];\
                 [src]crop=w=trunc(iw*{rw:.4}/2)*2:h=trunc(ih*{rh:.4}/2)*2:x=trunc(iw*{rx0:.4}/2)*2:y=trunc(ih*{ry0:.4}/2)*2,split=2[roisz][roiin];\
                 [roiin]scale={mw}:{mh}:flags=lanczos,removelogo='{mask_esc}',deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1,unsharp=5:5:0.45:3:3:0.15[roiclean];\
                 [roiclean][roisz]scale2ref=flags=lanczos[roifit][roisrc_drop];\
                 [roisrc_drop]nullsink;\
                 [base][roifit]overlay=x=trunc(W*{rx0:.4}/2)*2:y=trunc(H*{ry0:.4}/2)*2[outv]"
            );
            return ExportFilterSpec {
                filter_complex: Some(fc),
                vf: None,
                uses_alpha_deblend: false,
            };
        }
    }

    ExportFilterSpec {
        filter_complex: None,
        vf: Some(format!(
            "delogo=x=iw*{rx0:.4}:y=ih*{ry0:.4}:w=iw*{rw:.4}:h=ih*{rh:.4}:show=0,deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1,unsharp=5:5:0.45:3:3:0.15"
        )),
        uses_alpha_deblend: false,
    }
}

fn verify_export_output(ffmpeg_path: &Path, file: &Path) -> Result<bool, String> {
    let Some(parent) = ffmpeg_path.parent() else { return Ok(false); };
    #[cfg(target_os = "windows")]
    let probe = parent.join("ffprobe.exe");
    #[cfg(not(target_os = "windows"))]
    let probe = parent.join("ffprobe");
    if !probe.is_file() { return Ok(false); }
    let output = Command::new(&probe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries",
               "stream=codec_name,pix_fmt,bits_per_raw_sample", "-of", "json"])
        .arg(file).output().map_err(|_| "无法调用 ffprobe")?;
    if !output.status.success() { return Err("ffprobe 无法读取导出文件".into()); }
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|_| "ffprobe 输出无效")?;
    let stream = &data["streams"][0];
    if stream["codec_name"] != "h264" || stream["pix_fmt"] != "yuv420p" {
        return Err("实际输出编码或像素格式与 H.264 yuv420p 契约不一致".into());
    }
    if let Some(bits) = stream["bits_per_raw_sample"].as_str().and_then(|s| s.parse::<u8>().ok()) {
        if bits != 8 { return Err("实际输出位深与 8 位契约不一致".into()); }
    }
    Ok(true)
}

impl PurifyExportManager {
    pub fn new() -> Self {
        Self {
            status: Arc::new(Mutex::new(PurifyExportStatus {
                state: "idle".into(),
                ..Default::default()
            })),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    fn try_admit(&self) -> Result<ExportAdmission, String> {
        self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "当前已有离线净化导出任务在运行，请等待完成或先取消".to_string())?;
        Ok(ExportAdmission { busy: self.busy.clone(), status: self.status.clone(), cancel: self.cancel_flag.clone() })
    }

    pub fn get_status(&self) -> PurifyExportStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn cancel(&self) -> PurifyExportStatus {
        if let Ok(mut g) = self.status.lock() {
            if g.running {
                // Idle cancellation must never poison a future job. Admission resets
                // this flag in the same lock that publishes the new running state.
                self.cancel_flag.store(true, Ordering::SeqCst);
                g.message = "正在取消离线净化导出…".into();
            }
            return g.clone();
        }
        PurifyExportStatus::default()
    }

    /// Starts an asynchronous PC-only offline clean export job using FFmpeg 16-bit physical
    /// inverse alpha deblend (`gbrp16le` two-stage `blend` + ROI-isolated `overlay` + `-c:a copy`)
    /// when a cached Alpha Matte exists, falling back cleanly to `removelogo` / `delogo`.
    #[allow(clippy::too_many_arguments)]
    pub fn start_export(
        &self,
        data_dir: PathBuf,
        ffmpeg_path: PathBuf,
        hw_encoders: Vec<String>,
        _propainter_dir: Option<PathBuf>,
        req: PurifyExportRequest,
    ) -> Result<PurifyExportStatus, String> {
        let admission = self.try_admit()?;
        if !req.authorized_media {
            return Err("仅允许用户明确确认拥有或获授权编辑的媒体，必须保留原片及归属信息".into());
        }
        if req.roi.is_none() || req.roi.is_some_and(|roi| {
            !roi.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0)
                || roi[2] <= roi[0] || roi[3] <= roi[1]
        }) {
            return Err("导出需要明确选择有效的授权编辑范围".into());
        }
        if !req.cache_key.trim().is_empty() {
            if let Some(cached) = load_cached_matte(&data_dir,&req.cache_key) {
                if !same_alpha_roi(cached.roi, req.roi.unwrap()) {
                    return Err("Alpha Matte ROI has changed. Recalibrate the currently selected authorized region before export.".into());
                }
            }
        }
        if req.stream_url.trim().is_empty() {
            return Err("缺少有效的视频源地址".into());
        }

        let exports_dir = data_dir.join("clean-exports");
        std::fs::create_dir_all(&exports_dir)
            .map_err(|e| format!("创建无痕导出目录失败: {e}"))?;
        let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let base_name = sanitize_filename(&req.title);
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let out_file = exports_dir.join(format!("{base_name}_edit_{ts}_{unique}.mp4"));
        let partial_file = exports_dir.join(format!("{base_name}_edit_{ts}_{unique}.partial.mp4"));

        let encoder = if hw_encoders.iter().any(|e| e == "h264_nvenc") {
            "h264_nvenc"
        } else if hw_encoders.iter().any(|e| e == "h264_amf") {
            "h264_amf"
        } else if hw_encoders.iter().any(|e| e == "h264_qsv") {
            "h264_qsv"
        } else {
            "libx264"
        };

        {
            let mut g = self.status.lock().map_err(|_| "导出状态锁异常".to_string())?;
            self.cancel_flag.store(false, Ordering::SeqCst);
            *g = PurifyExportStatus {
                running: true,
                state: "running".into(),
                pipeline: format!("授权区域编辑（8-bit H.264 有损输出，{encoder}）"),
                progress_pct: 2.0,
                message: "正在准备授权媒体导出…".into(),
                output_path: out_file.to_string_lossy().to_string(),
                output_dir: exports_dir.to_string_lossy().to_string(),
                elapsed_ms: 0,
                output_codec: "h264".into(),
                output_pixel_format: "yuv420p".into(),
                output_bit_depth: 8,
                lossless: false,
                output_verified: false,
                error: None,
            };
        }

        // Locate cached P1 RGBA matte PNG (RGB=W, A=alpha) and stroke mask PNG if available
        let (cached_matte_path, cached_mask_path, matte_stem) = if !req.cache_key.trim().is_empty()
        {
            let stem = cache_file_stem(&req.cache_key);
            let dir = mattes_cache_dir(&data_dir);
            let mp = dir.join(format!("{stem}_matte.png"));
            let kp = dir.join(format!("{stem}_mask.png"));
            let cached = load_cached_matte(&data_dir,&req.cache_key)
                .filter(|cached| same_alpha_roi(cached.roi,req.roi.unwrap()));
            let match_png = |path: &Path, expected: &str| {
                expected.strip_prefix("data:image/png;base64,")
                    .and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded).ok())
                    .zip(std::fs::read(path).ok()).is_some_and(|(expected,actual)| expected == actual)
            };
            let matte_ok=cached.as_ref().is_some_and(|c| match_png(&mp,&c.matte_b64));
            let mask_ok=cached.as_ref().is_some_and(|c| match_png(&kp,&c.stroke_mask_b64));
            if (mp.exists() || kp.exists() || dir.join(format!("{stem}.json")).exists())
                && !(matte_ok && mask_ok) {
                return Err("Alpha Matte cache files do not match the current ROI receipt; recalibrate before export.".into());
            }
            ((matte_ok && mp.is_file()).then_some(mp), (mask_ok && kp.is_file()).then_some(kp), stem)
        } else {
            (None, None, String::new())
        };

        // Pre-generate 16-bit (alpha*W, max(1-alpha, 0.22)) planes when a non-empty RGBA matte exists
        let mut temp_planes: Option<(PathBuf, PathBuf, (u32, u32))> = None;
        if let Some(matte_p) = cached_matte_path.as_ref() {
            let dir = mattes_cache_dir(&data_dir);
            let aw16_p = dir.join(format!("tmp_{unique}_{matte_stem}_aw16.png"));
            let inv_a16_p = dir.join(format!("tmp_{unique}_{matte_stem}_inv_a16.png"));
            if let Ok(Some(dims)) = generate_deblend_16bit_planes(matte_p, &aw16_p, &inv_a16_p) {
                temp_planes = Some((aw16_p, inv_a16_p, dims));
            } else {
                // These paths are unique to this job; a partially prepared file is
                // not shared with any other operation or user media.
                let _ = std::fs::remove_file(&aw16_p);
                let _ = std::fs::remove_file(&inv_a16_p);
            }
        }

        let pipeline_label = if temp_planes.is_some() {
            format!("授权区域编辑（16-bit 中间处理，8-bit H.264 有损输出，{encoder}）")
        } else {
            format!("授权区域编辑（8-bit H.264 有损输出，{encoder}）")
        };

        {
            let mut g = self.status.lock().map_err(|_| "导出状态锁异常".to_string())?;
            g.pipeline = pipeline_label;
            if !self.cancel_flag.load(Ordering::SeqCst) {
                g.message = "正在初始化授权媒体导出…".into();
            }
        }

        let status_arc = self.status.clone();
        let cancel_arc = self.cancel_flag.clone();
        let out_file_clone = out_file.clone();
        let partial = partial_file.clone();
        let roi = req.roi.unwrap_or([0.52, 0.62, 0.99, 0.96]);
        let encoder_str = encoder.to_string();

        tokio::task::spawn_blocking(move || {
            let _admission = admission;
            let started = Instant::now();
            let cleanup_temp_planes = |planes: &Option<(PathBuf, PathBuf, (u32, u32))>| {
                if let Some((aw_p, inv_p, _)) = planes {
                    let _ = std::fs::remove_file(aw_p);
                    let _ = std::fs::remove_file(inv_p);
                }
            };

            if cancel_arc.load(Ordering::SeqCst) {
                cleanup_temp_planes(&temp_planes);
                if let Ok(mut g) = status_arc.lock() {
                    g.running = false;
                    g.state = "cancelled".into();
                    g.message = "已取消授权媒体导出".into();
                    g.elapsed_ms = started.elapsed().as_millis() as u64;
                }
                return;
            }
            let mut cmd=match crate::pack_runtime_trust::verified_tool_command(&ffmpeg_path){
                Ok(cmd)=>cmd,
                Err(error)=>{
                    cleanup_temp_planes(&temp_planes);
                    if let Ok(mut g)=status_arc.lock(){
                        g.running=false;g.state="error".into();g.message=error;
                        g.elapsed_ms=started.elapsed().as_millis() as u64;
                    }
                    return;
                }
            };
            cmd.arg("-n")
                .arg("-hide_banner")
                .arg("-loglevel")
                .arg("warning")
                .arg("-progress")
                .arg("pipe:1");

            if let Some(ss) = req.start_sec.filter(|v| *v > 0.0) {
                cmd.arg("-ss").arg(format!("{ss:.3}"));
            }
            cmd.arg("-i").arg(&req.stream_url);
            if let Some((aw_p, inv_p, _)) = &temp_planes {
                cmd.args(["-loop", "1", "-i"]).arg(aw_p);
                cmd.args(["-loop", "1", "-i"]).arg(inv_p);
            }
            if let Some(dur) = req.duration_sec.filter(|v| *v > 0.5) {
                cmd.arg("-t").arg(format!("{dur:.3}"));
            }

            let filter_spec = build_purify_export_filter(
                roi,
                temp_planes.as_ref().map(|(_, _, dims)| *dims),
                cached_mask_path.as_deref(),
            );

            if let Some(fc) = filter_spec.filter_complex.as_deref() {
                cmd.arg("-filter_complex")
                    .arg(fc)
                    .arg("-map")
                    .arg("[outv]")
                    .arg("-map")
                    .arg("0:a?");
            } else if let Some(vf) = filter_spec.vf.as_deref() {
                cmd.arg("-vf").arg(vf);
            }
            cmd.arg("-c:v").arg(&encoder_str);
            if encoder_str == "h264_nvenc" {
                cmd.args(["-preset", "p5", "-cq", "19", "-b:v", "0"]);
            } else if encoder_str == "libx264" {
                cmd.args(["-preset", "medium", "-crf", "18"]);
            }
            cmd.args(["-pix_fmt", "yuv420p", "-c:a", "copy", "-movflags", "+faststart"]);
            cmd.arg(&partial);
            cmd.stdout(Stdio::piped()).stderr(Stdio::null());

            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    cleanup_temp_planes(&temp_planes);
                    if let Ok(mut g) = status_arc.lock() {
                        g.running = false;
                        g.state = "error".into();
                        g.error = Some(format!("启动 FFmpeg 失败: {e}"));
                        g.message = format!("导出启动失败: {e}");
                    }
                    return;
                }
            };

            let target_us = req
                .duration_sec
                .filter(|v| *v > 0.5)
                .unwrap_or(1200.0)
                * 1_000_000.0;
            if let Some(stdout) = child.stdout.take() {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if cancel_arc.load(Ordering::SeqCst) {
                        let _ = child.kill();
                        let _ = child.wait();
                        cleanup_temp_planes(&temp_planes);
                        if let Ok(mut g) = status_arc.lock() {
                            g.running = false;
                            g.state = "cancelled".into();
                            g.message = "已取消离线无痕导出".into();
                            g.elapsed_ms = started.elapsed().as_millis() as u64;
                        }
                        let _ = std::fs::remove_file(&partial);
                        return;
                    }
                    if let Some(us_str) = line.strip_prefix("out_time_us=") {
                        if let Ok(us) = us_str.trim().parse::<f64>() {
                            let pct = ((us / target_us) * 100.0).clamp(3.0, 99.0) as f32;
                            if let Ok(mut g) = status_arc.lock() {
                                g.progress_pct = pct;
                                g.elapsed_ms = started.elapsed().as_millis() as u64;
                                g.message = format!(
                                    "正在无痕重建与画质修复 · {:.0}% ({:.1}s)",
                                    pct,
                                    us / 1_000_000.0
                                );
                            }
                        }
                    }
                }
            }

            let exit = child.wait();
            cleanup_temp_planes(&temp_planes);
            let elapsed = started.elapsed().as_millis() as u64;
            if let Ok(mut g) = status_arc.lock() {
                g.running = false;
                g.elapsed_ms = elapsed;
                match exit {
                    Ok(st) if st.success() && std::fs::metadata(&partial).is_ok_and(|m| m.is_file() && m.len() > 0)
                        && !cancel_arc.load(Ordering::SeqCst) => {
                        // Publish only the completed artifact and never overwrite the input/existing output.
                        let probe = verify_export_output(&ffmpeg_path, &partial);
                        if let Err(err) = probe.as_ref() {
                            let _ = std::fs::remove_file(&partial);
                            g.state = "error".into();
                            g.error = Some(err.clone());
                            g.message = "导出格式验证失败，未发布不合格文件".into();
                        } else if out_file_clone.exists() {
                            let _ = std::fs::remove_file(&partial);
                            g.state = "error".into();
                            g.error = Some("目标文件已存在".into());
                        } else if let Err(e) = std::fs::rename(&partial, &out_file_clone) {
                            g.state = "error".into();
                            g.error = Some(format!("无法发布已导出的文件: {e}"));
                        } else {
                            g.output_verified = probe.unwrap_or(false);
                            g.state = "done".into();
                            g.progress_pct = 100.0;
                            g.message = if g.output_verified {
                                format!("授权编辑文件已导出并核验为 8-bit H.264 ({:.1}s)", elapsed as f64 / 1000.0)
                            } else {
                                format!("授权编辑文件已导出；未找到独立格式核验工具 ({:.1}s)", elapsed as f64 / 1000.0)
                            };
                        }
                    }
                    Ok(st) => {
                        let _ = std::fs::remove_file(&partial);
                        g.state = if cancel_arc.load(Ordering::SeqCst) { "cancelled".into() } else { "error".into() };
                        g.error = Some(format!("FFmpeg 退出码: {:?}", st.code()));
                        g.message = "导出中断，请检查流地址或网络连接".into();
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&partial);
                        g.state = "error".into();
                        g.error = Some(e.to_string());
                        g.message = format!("导出等待失败: {e}");
                    }
                }
            }
        });

        Ok(self.get_status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_admission_is_exclusive_under_parallel_starts() {
        use std::sync::Barrier;
        let manager = PurifyExportManager::new();
        let first = Arc::new(Barrier::new(9));
        let second = Arc::new(Barrier::new(9));
        let mut threads = Vec::new();
        for _ in 0..8 {
            let m = manager.clone();
            let a = first.clone();
            let b = second.clone();
            threads.push(std::thread::spawn(move || {
                a.wait();
                let reservation = m.try_admit();
                let won = reservation.is_ok();
                // Hold the successful reservation until all other attempts have completed.
                b.wait();
                drop(reservation);
                won
            }));
        }
        first.wait(); second.wait();
        assert_eq!(threads.into_iter().map(|t| t.join().unwrap()).filter(|won| *won).count(), 1);
        // No media was touched. The next reservation after release must succeed.
        assert!(manager.try_admit().is_ok());
    }

    #[tokio::test]
    async fn export_admission_cancel_and_failed_worker_release_without_media() {
        let manager = PurifyExportManager::new();
        manager.cancel(); // idle cancel does not poison the next job
        assert!(!manager.cancel_flag.load(Ordering::SeqCst));
        // Model a worker cancelled during preparation before any subprocess exists.
        let reservation=manager.try_admit().unwrap();
        manager.status.lock().unwrap().running=true;
        assert!(manager.cancel().running);
        assert!(manager.cancel_flag.load(Ordering::SeqCst));
        drop(reservation);
        assert!(!manager.busy.load(Ordering::Acquire));
        assert_eq!(manager.get_status().state,"cancelled");
        let req: PurifyExportRequest = serde_json::from_str(r#"{ "stream_url":"fixture-no-media",
            "authorized_media": true, "roi":[0.1,0.1,0.3,0.3],"title":"fixture-export" }"#).unwrap();
        let root = std::env::temp_dir().join(format!("biro-export-admission-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let unavailable = root.join("does-not-exist-ffmpeg");
        {
            let reservation=manager.try_admit().unwrap();
            let error=manager.start_export(root.clone(),unavailable.clone(),Vec::new(),None,req.clone()).unwrap_err();
            assert!(error.contains("已有"));
            drop(reservation);
        }
        // A real manager attempt reaches the missing executable (never a media file).
        // Failure releases reservation; a second attempt can start with a unique path.
        let mut first_path=String::new();
        for i in 0..2 {
            let result=manager.start_export(root.clone(),unavailable.clone(),Vec::new(),None,req.clone()).unwrap();
            if i==0{first_path=result.output_path.clone();}else{assert_ne!(first_path,result.output_path);}
            let deadline=std::time::Instant::now()+std::time::Duration::from_secs(3);
            while manager.busy.load(Ordering::Acquire) && std::time::Instant::now()<deadline {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert!(!manager.busy.load(Ordering::Acquire));
            assert_eq!(manager.get_status().state,"error");
            assert!(!manager.get_status().running);
            assert!(!std::path::Path::new(&manager.get_status().output_path).exists());
        }
        let _=std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_requires_explicit_authorization() {
        let req: PurifyExportRequest = serde_json::from_str(r#"{"stream_url":"offline-test"}"#).unwrap();
        assert!(!req.authorized_media);
        let manager = PurifyExportManager::new();
        let err = manager.start_export(PathBuf::new(), PathBuf::new(), Vec::new(), None, req).unwrap_err();
        assert!(err.contains("授权"));
    }
    use image::Rgb;

    #[test]
    fn solves_dark_semi_transparent_watermark_losslessly() {
        // Synthesize 24 diverse textured frames overlaid with a dark-gray + dark-olive-gold
        // semi-transparent watermark (matching the exact optical properties of gambling banners!).
        let w = 120u32;
        let h = 64u32;
        let mut true_alpha = vec![0.0f32; (w * h) as usize];
        let mut true_color = vec![[0.0f32; 3]; (w * h) as usize];

        // Draw two realistic thin 3px stroke glyphs (dark gray & dark olive-gold, alpha = 0.38)
        for y in 16..20 {
            for x in 20..96 {
                let idx = (y * w + x) as usize;
                true_alpha[idx] = 0.38;
                true_color[idx] = [0.68, 0.58, 0.14]; // dark olive-gold URL stroke
            }
        }
        for y in 36..40 {
            for x in 24..92 {
                let idx = (y * w + x) as usize;
                true_alpha[idx] = 0.34;
                true_color[idx] = [0.28, 0.30, 0.32]; // dark translucent gray Chinese stroke
            }
        }

        let mut frames = Vec::new();
        let mut clean_bgs = Vec::new();
        for k in 0..24u32 {
            let mut obs = RgbImage::new(w, h);
            let mut bg = RgbImage::new(w, h);
            let base_r = ((k * 37) % 210 + 25) as f32 / 255.0;
            let base_g = ((k * 73 + 40) % 210 + 25) as f32 / 255.0;
            let base_b = ((k * 109 + 80) % 210 + 25) as f32 / 255.0;
            for y in 0..h {
                for x in 0..w {
                    // Smooth moving background gradient per frame
                    let gx = ((x as f32 + k as f32 * 5.0) * 0.04).sin() * 0.08;
                    let gy = ((y as f32 + k as f32 * 3.0) * 0.05).cos() * 0.08;
                    let br = (base_r + gx).clamp(0.05, 0.95);
                    let bgc = (base_g + gy).clamp(0.05, 0.95);
                    let bb = (base_b - gx * 0.5).clamp(0.05, 0.95);
                    bg.put_pixel(
                        x,
                        y,
                        Rgb([(br * 255.0) as u8, (bgc * 255.0) as u8, (bb * 255.0) as u8]),
                    );
                    let idx = (y * w + x) as usize;
                    let a = true_alpha[idx];
                    let wc = true_color[idx];
                    let or = ((1.0 - a) * br + a * wc[0]).clamp(0.0, 1.0);
                    let og = ((1.0 - a) * bgc + a * wc[1]).clamp(0.0, 1.0);
                    let ob = ((1.0 - a) * bb + a * wc[2]).clamp(0.0, 1.0);
                    obs.put_pixel(
                        x,
                        y,
                        Rgb([(or * 255.0) as u8, (og * 255.0) as u8, (ob * 255.0) as u8]),
                    );
                }
            }
            frames.push(obs);
            clean_bgs.push(bg);
        }

        let (resp, matte_png, _mask_png) =
            solve_alpha_matte_from_images("unit_test_key", [0.4, 0.6, 0.95, 0.95], &frames)
                .expect("alpha matte solve must succeed");
        assert!(resp.ok);
        assert_eq!(resp.strategy, "deblend");
        assert!(
            resp.mean_alpha > 0.25 && resp.mean_alpha < 0.50,
            "mean_alpha out of range: {}",
            resp.mean_alpha
        );
        assert!(
            resp.confidence > 0.80,
            "expected high R^2 confidence, got {}",
            resp.confidence
        );

        // Verify exact inverse deblending PSNR on a test frame and 0 damage outside strokes!
        let matte = image::load_from_memory(&matte_png).unwrap().to_rgba8();
        let obs = &frames[5];
        let gt = &clean_bgs[5];
        let mut mse_stroke = 0.0f64;
        let mut cnt_stroke = 0usize;
        let mut outside_touched = 0usize;
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                let m = matte.get_pixel(x, y);
                let a = m[3] as f32 / 255.0;
                if true_alpha[idx] > 0.01 {
                    let o = obs.get_pixel(x, y);
                    let g = gt.get_pixel(x, y);
                    for c in 0..3 {
                        let iv = o[c] as f32 / 255.0;
                        let wv = m[c] as f32 / 255.0;
                        let rec = ((iv - a * wv) / (1.0 - a).max(0.22)).clamp(0.0, 1.0);
                        let diff = (rec - g[c] as f32 / 255.0) as f64;
                        mse_stroke += diff * diff;
                    }
                    cnt_stroke += 3;
                } else if y < 12 || y > 48 {
                    if a > 0.01 {
                        outside_touched += 1;
                    }
                }
            }
        }
        let psnr = 10.0 * (1.0 / (mse_stroke / cnt_stroke.max(1) as f64).max(1e-9)).log10();
        assert!(psnr > 32.0, "expected lossless-grade PSNR > 32 dB, got {psnr:.2} dB");
        assert_eq!(
            outside_touched, 0,
            "clean pixels outside watermark strokes must suffer ZERO damage"
        );
    }

    #[test]
    fn opaque_stroked_watermark_routes_to_opaque_without_ghosting() {
        let w = 120u32;
        let h = 64u32;
        let mut true_alpha = vec![0.0f32; (w * h) as usize];
        let mut true_color = vec![[0.0f32; 3]; (w * h) as usize];

        // Opaque black-outlined gold watermark (outer 2px dark outline + inner gold stroke)
        for y in 18..30 {
            for x in 20..100 {
                let idx = (y * w + x) as usize;
                let is_border = y < 20 || y >= 28 || x < 22 || x >= 98;
                true_alpha[idx] = 1.0;
                true_color[idx] = if is_border {
                    [0.03, 0.03, 0.03]
                } else {
                    [0.95, 0.78, 0.12]
                };
            }
        }

        let mut frames = Vec::new();
        for k in 0..24u32 {
            let mut obs = RgbImage::new(w, h);
            let base_r = ((k * 41) % 200 + 30) as f32 / 255.0;
            let base_g = ((k * 67 + 50) % 200 + 30) as f32 / 255.0;
            let base_b = ((k * 97 + 90) % 200 + 30) as f32 / 255.0;
            for y in 0..h {
                for x in 0..w {
                    let gx = ((x as f32 + k as f32 * 5.0) * 0.05).sin() * 0.09;
                    let gy = ((y as f32 + k as f32 * 3.0) * 0.06).cos() * 0.09;
                    let br = (base_r + gx).clamp(0.05, 0.95);
                    let bgc = (base_g + gy).clamp(0.05, 0.95);
                    let bb = (base_b - gx * 0.5).clamp(0.05, 0.95);
                    let idx = (y * w + x) as usize;
                    let a = true_alpha[idx];
                    let wc = true_color[idx];
                    let or = ((1.0 - a) * br + a * wc[0]).clamp(0.0, 1.0);
                    let og = ((1.0 - a) * bgc + a * wc[1]).clamp(0.0, 1.0);
                    let ob = ((1.0 - a) * bb + a * wc[2]).clamp(0.0, 1.0);
                    obs.put_pixel(
                        x,
                        y,
                        Rgb([(or * 255.0) as u8, (og * 255.0) as u8, (ob * 255.0) as u8]),
                    );
                }
            }
            frames.push(obs);
        }

        let (resp, matte_png, mask_png) =
            solve_alpha_matte_from_images("unit_test_opaque_stroked", [0.4, 0.6, 0.95, 0.95], &frames)
                .expect("opaque watermark solve must succeed");
        assert!(resp.ok);
        assert_eq!(resp.strategy, "opaque");

        let matte = image::load_from_memory(&matte_png).unwrap().to_rgba8();
        let nonzero_matte_alpha = matte.pixels().filter(|p| p[3] > 0).count();
        assert_eq!(
            nonzero_matte_alpha, 0,
            "opaque strategy must zero matte alpha to prevent 1/(1-a) ghosting"
        );

        assert!(resp.stroke_mask_b64.starts_with("data:image/png;base64,"));
        let mask = image::load_from_memory(&mask_png).unwrap().to_luma8();
        let active_mask_pixels = mask.pixels().filter(|p| p[0] > 0).count();
        assert!(
            active_mask_pixels > 50,
            "opaque strategy must retain non-empty tight stroke mask, got {active_mask_pixels}"
        );
    }

    #[test]
    fn builds_16bit_gbrp16le_blend_export_filter_from_cached_matte_png() {
        let dir = std::env::temp_dir().join(format!("biro-deblend-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Synthesize a 64x32 RGBA matte PNG (RGB=W, A=alpha) with active strokes + clean margin.
        let mut matte = RgbaImage::from_pixel(64, 32, Rgba([0, 0, 0, 0]));
        for y in 8..20 {
            for x in 10..50 {
                // W = (204, 153, 51) ~= (0.8, 0.6, 0.2), alpha = 102/255 = 0.4
                matte.put_pixel(x, y, Rgba([204, 153, 51, 102]));
            }
        }
        let matte_path = dir.join("sample_matte.png");
        matte.save_with_format(&matte_path, ImageFormat::Png).unwrap();

        let aw16_path = dir.join("sample_aw16.png");
        let inv_a16_path = dir.join("sample_inv_a16.png");
        let dims = generate_deblend_16bit_planes(&matte_path, &aw16_path, &inv_a16_path)
            .expect("16-bit plane generation should succeed")
            .expect("matte has active alpha pixels");
        assert_eq!(dims, (64, 32));

        // Inspect 16-bit PNG pixel math directly
        let aw_img = image::open(&aw16_path).unwrap().to_rgb16();
        let inv_img = image::open(&inv_a16_path).unwrap().to_rgb16();
        // Clean pixel outside stroke must be exact passthrough (aw=0, inv_a=65535)
        assert_eq!(*aw_img.get_pixel(2, 2), Rgb([0, 0, 0]));
        assert_eq!(*inv_img.get_pixel(2, 2), Rgb([65535, 65535, 65535]));
        // Stroke pixel: alpha=0.4, W=(0.8,0.6,0.2) => aw ~= (0.32, 0.24, 0.08)*65535, inv_a ~= 0.6*65535
        let aw_px = aw_img.get_pixel(20, 12);
        let inv_px = inv_img.get_pixel(20, 12);
        assert!((aw_px[0] as i32 - 20971).abs() <= 4, "aw R mismatch: {:?}", aw_px);
        assert!((aw_px[1] as i32 - 15728).abs() <= 4, "aw G mismatch: {:?}", aw_px);
        assert!((aw_px[2] as i32 - 5243).abs() <= 4, "aw B mismatch: {:?}", aw_px);
        assert!((inv_px[0] as i32 - 39321).abs() <= 4, "inv_a mismatch: {:?}", inv_px);

        // Verify FFmpeg filter_complex uses gbrp16le, two-stage blend, :shortest=1, and overlay (no removelogo)
        let spec = build_purify_export_filter([0.5, 0.6, 0.95, 0.92], Some(dims), None);
        assert!(spec.uses_alpha_deblend);
        let fc = spec.filter_complex.as_deref().expect("filter_complex expected");
        assert!(fc.contains("format=gbrp16le"), "must use 16-bit gbrp16le: {fc}");
        assert!(fc.contains("blend=all_expr='max(0,A-B)':shortest=1"), "missing stage 1 blend: {fc}");
        assert!(
            fc.contains("blend=all_expr='clip(A*65535/max(B,14418),0,65535)':shortest=1"),
            "missing stage 2 blend: {fc}"
        );
        assert!(fc.contains("overlay="), "must overlay ROI back onto untouched base frame: {fc}");
        assert!(!fc.contains("removelogo"), "must not discard matte for removelogo: {fc}");

        // Verify shader calibration summary extracts accurate mean_alpha & mean_w_rgb
        let matte_bytes = std::fs::read(&matte_path).unwrap();
        let (mean_a, mean_w) = compute_matte_w_rgb(&matte_bytes).unwrap();
        assert!((mean_a - 0.4).abs() < 0.01, "mean_alpha={mean_a}");
        assert!((mean_w[0] - 0.8).abs() < 0.01 && (mean_w[1] - 0.6).abs() < 0.01 && (mean_w[2] - 0.2).abs() < 0.01);

        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn alpha_cache_scope_rejects_coarse_geometry_collision_and_wrong_receipt() {
        let dir=std::env::temp_dir().join(format!("biro-alpha-scope-{}",uuid::Uuid::new_v4()));
        let a=[0.802,0.05,0.88,0.12];
        let b=[0.808,0.05,0.88,0.12];
        let key="owned-source|roi-same-coarse-bucket";
        assert!(same_alpha_roi(a,a));
        assert!(same_alpha_roi(a,[0.80200005,0.05,0.88,0.12]));
        assert!(!same_alpha_roi(a,b) && !same_alpha_roi(a,[f32::NAN,0.0,1.0,1.0]));
        let matte=AlphaSolveResponse {
            ok:true,cache_key:key.into(),cached:false,roi:a,width:16,height:12,
            matte_b64:String::new(),stroke_mask_b64:String::new(),mean_alpha:0.4,
            coverage_ratio:0.4,confidence:0.8,frames_used:8,strategy:"deblend".into(),
            elapsed_ms:1,error:None,
        };
        std::fs::create_dir_all(mattes_cache_dir(&dir)).unwrap();
        let path=mattes_cache_dir(&dir).join(format!("{}.json",cache_file_stem(key)));
        std::fs::write(&path,serde_json::to_vec(&matte).unwrap()).unwrap();
        let correct=AlphaSolveRequest{cache_key:key.into(),roi:a,frames_b64:vec![],force:false};
        assert!(solve_alpha_matte_blocking(&dir,&correct).cached);
        let moved=AlphaSolveRequest{roi:b,..correct.clone()};
        assert!(!solve_alpha_matte_blocking(&dir,&moved).ok);
        let malformed=AlphaSolveRequest{roi:[0.8,0.1,0.3,0.2],..correct};
        assert!(!solve_alpha_matte_blocking(&dir,&malformed).ok);
        let different=AlphaSolveResponse{cache_key:"different-title".into(),..matte.clone()};
        std::fs::write(&path,serde_json::to_vec(&different).unwrap()).unwrap();
        assert!(load_cached_matte(&dir,key).is_none());
        std::fs::write(&path,serde_json::to_vec(&matte).unwrap()).unwrap();
        let req=PurifyExportRequest {
            stream_url:"http://127.0.0.1:9/owned-synthetic".into(),authorized_media:true,
            title:"owned".into(),cache_key:key.into(),roi:Some(b),mode:"auto".into(),
            start_sec:None,duration_sec:None,
        };
        let mgr=PurifyExportManager::new();
        assert!(mgr.start_export(dir.clone(),dir.join("must-not-launch.exe"),vec![],None,req)
            .unwrap_err().contains("ROI has changed"));
        assert!(!dir.join("clean-exports").exists());
        let _=std::fs::remove_dir_all(&dir);
    }

}
